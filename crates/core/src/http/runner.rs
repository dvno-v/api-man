//! The full send pipeline: pre-request scripts → build → network →
//! post-response scripts and assertions. And the collection runner on top.
//!
//! Scripts run at every level, outermost first, as in Postman: the
//! collection's, then each enclosing folder's, then the request's own.
//! Variables a pre-request script sets are visible to the build step, so a
//! script that fetches a token can put it straight into `{{token}}`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::http::build::{build_request, BuildOptions};
use crate::http::engine::Engine;
use crate::model::{
    Collection, ConsoleLine, ExecResult, LogLevel, RequestNode, RequestSettings, SentRequest, VariableScopes,
};
use crate::scripting::{self, HeaderOp, NextRequest, ScriptInfo, ScriptOutcome};
use crate::template::interpolate;
use crate::redact::Redactor;
use crate::credentials;

/// What a single run produced, plus any flow control a script asked for.
#[derive(Clone, Debug, Default)]
pub struct RequestOutcome {
    pub result: ExecResult,
    pub next: Option<NextRequest>,
}

struct Stage {
    label: String,
    code: String,
}

/// The scripts that apply to `request`, outermost first.
fn stages(request: &RequestNode, collection: &Collection, pre: bool) -> Vec<Stage> {
    let pick = |s: &crate::model::Scripts| if pre { s.pre.clone() } else { s.post.clone() };
    let mut out = vec![Stage { label: "Collection".into(), code: pick(&collection.scripts) }];
    for folder in collection.ancestors(&request.id) {
        out.push(Stage { label: format!("Folder \u{201c}{}\u{201d}", folder.name), code: pick(&folder.scripts) });
    }
    out.push(Stage { label: String::new(), code: pick(&request.scripts) });
    out.retain(|s| !s.code.trim().is_empty());
    out
}

fn failure_message(label: &str, kind: &str, error: &str) -> String {
    if label.is_empty() {
        format!("{kind} script failed: {error}")
    } else {
        format!("{label} {} script failed: {error}", kind.to_lowercase())
    }
}

/// Folds variables a script set or unset into the session. An unset hides
/// the name from the other scopes too, as it did inside the script.
fn absorb(scopes: &mut VariableScopes, outcome: &ScriptOutcome) {
    for (name, value) in &outcome.runtime_vars {
        scopes.apply_change(name, value.as_deref());
    }
}

/// Sets its flag when dropped: when the task running a script is aborted,
/// the script (on another thread) learns of it and stops.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn until_set(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// Runs a script on a thread of its own with a `pm.sendRequest` hook wired
/// to the real engine. Aborting the caller stops the script, a send it has
/// in flight, and any it would start.
///
/// Its own thread, not tokio's blocking pool, because a script stuck inside
/// a built-in can't be stopped: it is left behind (see
/// [`scripting::STUCK_AFTER`]), and the pool would wait for it at exit.
async fn run_script<F>(engine: &Engine, settings: &RequestSettings, call: F) -> ScriptOutcome
where
    F: FnOnce(scripting::SendHook<'_>) -> ScriptOutcome + Send + 'static,
{
    let engine = engine.clone();
    let mut settings = settings.clone();
    settings.cookie_jar &= settings.access.script_secrets;
    let handle = tokio::runtime::Handle::current();
    let cancel = Arc::new(AtomicBool::new(false));
    let _guard = CancelOnDrop(Arc::clone(&cancel));
    let heartbeat = scripting::Heartbeat::default();
    let beat = heartbeat.clone();
    let (done, mut outcome) = tokio::sync::oneshot::channel();
    let thread = std::thread::Builder::new().name("api-man script".into()).stack_size(2 << 20).spawn(move || {
        let watch = Arc::clone(&cancel);
        let hook = move |mut sent: SentRequest| -> Result<crate::model::HttpResponse, String> {
            if !settings.access.script_network {
                return Err("Script network access is disabled in Security.".into());
            }
            if watch.load(Ordering::Relaxed) {
                return Err("Request cancelled".into());
            }
            handle.block_on(async {
                tokio::select! {
                    result = engine.execute(&mut sent, &settings) => result.map(|mut response| {
                        if !settings.access.script_secrets {
                            Redactor::default().script_response(&mut response);
                        }
                        response
                    }).map_err(|e| e.0),
                    () = until_set(&watch) => Err("Request cancelled".into()),
                }
            })
        };
        let _ = done.send(scripting::with_cancel(cancel, || scripting::with_heartbeat(beat, || call(&hook))));
    });
    if let Err(err) = thread {
        return ScriptOutcome { error: Some(format!("Could not start the script: {err}")), ..ScriptOutcome::default() };
    }
    loop {
        tokio::select! {
            result = &mut outcome => {
                return result.unwrap_or_else(|_| ScriptOutcome { error: Some("The script engine crashed".into()), ..ScriptOutcome::default() });
            }
            () = tokio::time::sleep(std::time::Duration::from_millis(200)) => {
                if heartbeat.silent_for() > scripting::STUCK_AFTER {
                    return ScriptOutcome {
                        error: Some(format!(
                            "Script stopped responding for over {} s, stuck inside a built-in function that can't be interrupted (join or indexOf on a huge array-like, say), so it was abandoned. It may keep a CPU core busy until api-man is restarted.",
                            scripting::STUCK_AFTER.as_secs()
                        )),
                        ..ScriptOutcome::default()
                    };
                }
            }
        }
    }
}

fn apply_header_ops(sent: &mut SentRequest, ops: &[HeaderOp], scopes: &VariableScopes) {
    let vars = scopes.flatten();
    for op in ops {
        match op {
            HeaderOp::Upsert { name, value } => sent.set_header(name, &interpolate(value, &vars)),
            HeaderOp::Remove { name } => sent.remove_header(name),
        }
    }
}

fn script_scopes(scopes: &VariableScopes, settings: &RequestSettings) -> VariableScopes {
    let mut snapshot = scopes.clone();
    if !settings.access.script_secrets {
        for map in [&mut snapshot.collection, &mut snapshot.environment, &mut snapshot.runtime] {
            map.retain(|name, _| !scopes.secrets.contains(name) && !credentials::sensitive(name));
        }
    }
    snapshot
}

pub fn has_scripts(request: &RequestNode, collection: &Collection) -> bool {
    !request.scripts.is_empty() || !request.asserts.is_empty() || !collection.scripts.is_empty()
        || collection.ancestors(&request.id).iter().any(|f| !f.scripts.is_empty())
}

/// Runs one request end to end, mutating `scopes.runtime` with anything the
/// scripts set.
pub async fn run_request(
    engine: &Engine,
    request: &RequestNode,
    collection: &Collection,
    scopes: &mut VariableScopes,
    settings: &RequestSettings,
    info: ScriptInfo,
) -> RequestOutcome {
    if !settings.access.scripts && has_scripts(request, collection) {
        return RequestOutcome {
            result: ExecResult {
                request_id: request.id.clone(), request_name: request.name.clone(),
                error: Some("Restricted mode blocked this request. Review scripts and assertions, then approve them in Security.".into()),
                ..Default::default()
            },
            next: None,
        };
    }
    scopes.secrets.extend(collection.variables.iter().filter(|v| v.secret).map(|v| v.name.clone()));
    credentials::request_names(request, &mut scopes.secrets);
    let mut redactor = Redactor::default();
    redactor.scopes(scopes);
    let mut extracted = Vec::new();
    credentials::protect_request(&mut request.clone(), &mut extracted);
    redactor.rows(&extracted);
    let mut outcome = execute_request(engine, request, collection, scopes, settings, info).await;
    redactor.scopes(scopes);
    redactor.result(&mut outcome.result);
    // A login script may put a response token in an arbitrary session
    // variable. Keep its privacy if script permission is later withdrawn.
    for (name, value) in &scopes.runtime {
        if credentials::sensitive(name) || redactor.text(value) != *value {
            scopes.secrets.insert(name.clone());
        }
    }
    outcome
}

async fn execute_request(
    engine: &Engine,
    request: &RequestNode,
    collection: &Collection,
    scopes: &mut VariableScopes,
    settings: &RequestSettings,
    info: ScriptInfo,
) -> RequestOutcome {
    let mut result = ExecResult {
        request_id: request.id.clone(),
        request_name: request.name.clone(),
        ..ExecResult::default()
    };
    let mut next = None;
    let mut header_ops = Vec::new();
    // The request as pre-request scripts left it (pm.request.url = ...).
    let mut edited: Option<RequestNode> = None;

    for stage in stages(request, collection, true) {
        let mut req = edited.clone().unwrap_or_else(|| request.clone());
        if !settings.access.script_secrets {
            credentials::protect_request(&mut req, &mut Vec::new());
        }
        let (code, snapshot, info) = (stage.code.clone(), script_scopes(scopes, settings), info.clone());
        let outcome = run_script(engine, settings, move |hook| {
            scripting::run_pre_request(&code, &snapshot, &req, &info, Some(hook))
        })
        .await;
        absorb(scopes, &outcome);
        result.tests.extend(outcome.tests.iter().cloned());
        result.console.extend(outcome.console.iter().cloned());
        header_ops.extend(outcome.header_ops.iter().cloned());
        if outcome.next_request.is_some() {
            next = outcome.next_request.clone();
        }
        if let Some(error) = &outcome.error {
            result.error = Some(failure_message(&stage.label, "Pre-request", error));
            return RequestOutcome { result, next };
        }
        if !outcome.request_edits.is_empty()
            && let Some(complaint) = outcome.request_edits.apply(edited.get_or_insert_with(|| request.clone()))
        {
            result.error = Some(failure_message(&stage.label, "Pre-request", &complaint));
            return RequestOutcome { result, next };
        }
        if outcome.skip_request {
            result.skipped = true;
            return RequestOutcome { result, next };
        }
    }

    let request = edited.as_ref().unwrap_or(request);
    let options = BuildOptions { allowed_files: settings.allowed_files.clone(), ..BuildOptions::random() };
    let mut sent = match build_request(request, collection, &scopes.flatten(), &options) {
        Ok(sent) => sent,
        Err(err) => {
            result.error = Some(err.0);
            return RequestOutcome { result, next };
        }
    };
    apply_header_ops(&mut sent, &header_ops, scopes);

    let response = engine.execute(&mut sent, settings).await;
    result.sent = Some(sent.clone());
    let response = match response {
        Ok(response) => response,
        Err(err) => {
            result.error = Some(err.0);
            return RequestOutcome { result, next };
        }
    };
    result.response = Some(response.clone());

    let mut post = stages(request, collection, false);
    if post.is_empty() && !request.asserts.is_empty() {
        post.push(Stage { label: String::new(), code: String::new() });
    }
    let last = post.len().saturating_sub(1);
    for (index, stage) in post.into_iter().enumerate() {
        // Declarative asserts run once, after the request's own script.
        let asserts = if index == last { request.asserts.clone() } else { Vec::new() };
        let (code, snapshot, mut sent, mut response, info) =
            (stage.code.clone(), script_scopes(scopes, settings), sent.clone(), response.clone(), info.clone());
        if !settings.access.script_secrets {
            let mut redactor = Redactor::default();
            redactor.scopes(scopes);
            redactor.learn_sent(&sent);
            redactor.sent(&mut sent);
            redactor.script_response(&mut response);
        }
        let outcome = run_script(engine, settings, move |hook| {
            scripting::run_post_response(&code, &asserts, &snapshot, &sent, &response, &info, Some(hook))
        })
        .await;
        absorb(scopes, &outcome);
        result.tests.extend(outcome.tests.iter().cloned());
        result.console.extend(outcome.console.iter().cloned());
        if outcome.next_request.is_some() {
            next = outcome.next_request.clone();
        }
        if let Some(error) = &outcome.error {
            result.error = Some(failure_message(&stage.label, "Post-response", error));
            return RequestOutcome { result, next };
        }
    }

    RequestOutcome { result, next }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunOptions {
    /// How many times to run the whole sequence. At least 1.
    pub iterations: usize,
    /// Pause between requests.
    pub delay_ms: u64,
    /// Stop at the first request that errors or fails a test.
    pub stop_on_failure: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions { iterations: 1, delay_ms: 0, stop_on_failure: false }
    }
}

/// Progress from a collection run.
#[derive(Clone, Debug)]
pub enum RunEvent {
    /// About to run `name` (position `index` in the list) in `iteration`.
    Started { index: usize, iteration: usize, request_id: String, name: String },
    Finished { index: usize, iteration: usize, result: Box<ExecResult> },
}

#[derive(Clone, Debug, Default)]
pub struct RunSummary {
    /// Every execution, without bodies (see [`ExecResult::without_bodies`]):
    /// a run can make 10,000. [`RunEvent::Finished`] carries each in full.
    pub results: Vec<ExecResult>,
    pub passed: usize,
    pub failed: usize,
    pub errored: usize,
    pub skipped: usize,
    pub duration_ms: f64,
}

/// A runaway `setNextRequest` loop is cut off here.
const MAX_EXECUTIONS: usize = 10_000;

/// Runs requests in order, sharing one runtime scope so a login request can
/// hand a token to everything after it. `setNextRequest` can jump or stop.
pub async fn run_sequence(
    engine: &Engine,
    requests: &[RequestNode],
    collection: &Collection,
    scopes: &mut VariableScopes,
    settings: &RequestSettings,
    options: &RunOptions,
    mut on_event: impl FnMut(RunEvent),
) -> RunSummary {
    let started = Instant::now();
    let mut summary = RunSummary::default();
    let iterations = options.iterations.max(1);
    let mut executions = 0;

    'iterations: for iteration in 0..iterations {
        let mut index = 0;
        while index < requests.len() {
            if executions >= MAX_EXECUTIONS {
                break 'iterations;
            }
            executions += 1;
            if executions > 1 && options.delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(options.delay_ms)).await;
            }

            let request = &requests[index];
            on_event(RunEvent::Started { index, iteration, request_id: request.id.clone(), name: request.name.clone() });
            let info = ScriptInfo {
                request_name: request.name.clone(),
                request_id: request.id.clone(),
                iteration,
                iteration_count: iterations,
            };
            let mut outcome = run_request(engine, request, collection, scopes, settings, info).await;

            let mut jump = None;
            match &outcome.next {
                Some(NextRequest::Stop) => jump = Some(None),
                Some(NextRequest::Named(name)) => match requests.iter().position(|r| &r.name == name) {
                    Some(at) => jump = Some(Some(at)),
                    None => outcome.result.console.push(ConsoleLine {
                        level: LogLevel::Warn,
                        text: format!("setNextRequest: no request named \u{201c}{name}\u{201d} in this run; continuing in order"),
                    }),
                },
                None => {}
            }

            let result = outcome.result;
            if result.skipped {
                summary.skipped += 1;
            } else if result.error.is_some() {
                summary.errored += 1;
            }
            summary.passed += result.passed();
            summary.failed += result.failed();
            let bad = result.error.is_some() || result.failed() > 0;
            on_event(RunEvent::Finished { index, iteration, result: Box::new(result.clone()) });
            summary.results.push(result.without_bodies());

            if bad && options.stop_on_failure {
                break 'iterations;
            }
            match jump {
                Some(None) => continue 'iterations,
                Some(Some(at)) => index = at,
                None => index += 1,
            }
        }
    }

    summary.duration_ms = started.elapsed().as_secs_f64() * 1000.0;
    summary
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::http::testserver::TestServer;
    use crate::model::{Auth, FolderNode, KeyValue, Scripts, TreeNode};

    fn request(name: &str, url: &str) -> RequestNode {
        let mut r = RequestNode::new(name, PathBuf::from(format!("/c/{name}.yaml")));
        r.url = url.into();
        r.auth = Auth::inherit();
        r
    }

    fn collection_of(requests: &[RequestNode]) -> Collection {
        let mut c = Collection::new("c", PathBuf::from("/c"));
        c.children = requests.iter().cloned().map(TreeNode::Request).collect();
        c
    }

    fn trusted_settings() -> RequestSettings {
        RequestSettings {
            access: crate::security::Access { scripts: true, script_secrets: true, script_network: true },
            ..RequestSettings::default()
        }
    }

    fn info() -> ScriptInfo {
        ScriptInfo::default()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn runs_the_pipeline_and_reports_tests() {
        let server = TestServer::start();
        let mut r = request("get", &server.url("/json"));
        r.asserts = vec!["res.code === 200".into(), "res.json().token === 'nope'".into()];
        r.scripts.post = "pm.test('is ok', () => pm.response.to.be.ok)".into();
        let c = collection_of(&[r.clone()]);
        let mut scopes = VariableScopes::default();
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &trusted_settings(), info()).await;
        assert!(out.result.error.is_none(), "{:?}", out.result.error);
        assert_eq!(out.result.response.as_ref().unwrap().status, 200);
        let names: Vec<(&str, bool)> = out.result.tests.iter().map(|t| (t.name.as_str(), t.passed)).collect();
        assert_eq!(names, vec![("is ok", true), ("res.code === 200", true), ("res.json().token === 'nope'", false)]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pre_request_script_supplies_the_url_variable() {
        let server = TestServer::start();
        let mut r = request("get", "{{base}}/json");
        r.scripts.pre = format!("pm.environment.set('base', '{}')", server.base);
        let c = collection_of(&[r.clone()]);
        let mut scopes = VariableScopes::default();
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &trusted_settings(), info()).await;
        assert!(out.result.error.is_none(), "{:?}", out.result.error);
        assert_eq!(scopes.runtime.get("base"), Some(&server.base));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn carries_a_variable_to_the_next_request_in_a_run() {
        let server = TestServer::start();
        let mut login = request("login", &server.url("/json"));
        login.scripts.post = "pm.environment.set('token', pm.response.json().token)".into();
        let mut me = request("me", &server.url("/echo"));
        me.headers = vec![KeyValue::new("Authorization", "Bearer {{token}}")];
        let c = collection_of(&[login.clone(), me.clone()]);
        let mut scopes = VariableScopes::default();
        let mut events = 0;
        let mut finished = Vec::new();
        let summary = run_sequence(
            &Engine::new(),
            &[login, me],
            &c,
            &mut scopes,
            &trusted_settings(),
            &RunOptions::default(),
            |event| {
                events += 1;
                if let RunEvent::Finished { result, .. } = event {
                    finished.push(*result);
                }
            },
        )
        .await;
        assert_eq!(events, 4);
        assert_eq!(summary.results.len(), 2);
        let echo: serde_json::Value = serde_json::from_slice(&finished[1].response.as_ref().unwrap().body).unwrap();
        assert_eq!(echo["headers"]["authorization"], "Bearer tok-123");
        assert_eq!(finished[1].sent.as_ref().unwrap().header("authorization"), Some(credentials::MASK));
        // The summary keeps every execution, so not their bodies.
        assert!(summary.results.iter().all(|r| r.response.as_ref().unwrap().body.is_empty()));
        assert_eq!(summary.results[1].response.as_ref().unwrap().status, 200);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn build_failures_send_nothing() {
        let r = request("x", "{{missing}}/path");
        let c = collection_of(std::slice::from_ref(&r));
        let out = run_request(&Engine::new(), &r, &c, &mut VariableScopes::default(), &trusted_settings(), info()).await;
        assert_eq!(out.result.error.as_deref(), Some("URL has unresolved variable: {{missing}}"));
        assert!(out.result.sent.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_throwing_pre_request_script_stops_the_send() {
        let server = TestServer::start();
        let mut r = request("x", &server.url("/json"));
        r.scripts.pre = "throw new Error('nope')".into();
        let c = collection_of(&[r.clone()]);
        let out = run_request(&Engine::new(), &r, &c, &mut VariableScopes::default(), &trusted_settings(), info()).await;
        assert_eq!(out.result.error.as_deref(), Some("Pre-request script failed: nope"));
        assert!(out.result.sent.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn scripts_run_at_every_level_outermost_first() {
        let server = TestServer::start();
        let mut inner = request("inner", &server.url("/echo"));
        inner.set_path(PathBuf::from("/c/f/inner.yaml"));
        inner.scripts = Scripts { pre: "console.log('request')".into(), post: "console.log('request post')".into() };
        let mut folder = FolderNode::new("f", PathBuf::from("/c/f"));
        folder.scripts.pre = "console.log('folder')".into();
        folder.children = vec![TreeNode::Request(inner.clone())];
        let mut c = Collection::new("c", PathBuf::from("/c"));
        c.scripts = Scripts { pre: "console.log('collection')".into(), post: "console.log('collection post')".into() };
        c.children = vec![TreeNode::Folder(folder)];

        let out = run_request(&Engine::new(), &inner, &c, &mut VariableScopes::default(), &trusted_settings(), info()).await;
        let lines: Vec<&str> = out.result.console.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(lines, ["collection", "folder", "request", "collection post", "request post"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn header_edits_from_pre_request_scripts_are_sent() {
        let server = TestServer::start();
        let mut r = request("x", &server.url("/echo"));
        r.headers = vec![KeyValue::new("X-Remove", "1")];
        r.scripts.pre = "pm.request.headers.add({key: 'X-Sig', value: '{{sig}}'}); pm.request.headers.remove('X-Remove'); pm.variables.set('sig', 'abc')".into();
        let c = collection_of(&[r.clone()]);
        let out = run_request(&Engine::new(), &r, &c, &mut VariableScopes::default(), &trusted_settings(), info()).await;
        let echo: serde_json::Value = serde_json::from_slice(&out.result.response.unwrap().body).unwrap();
        assert_eq!(echo["headers"]["x-sig"], "abc");
        assert!(echo["headers"].get("x-remove").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn set_next_request_jumps_and_stops() {
        let server = TestServer::start();
        let mut a = request("a", &server.url("/json"));
        a.scripts.post = "pm.execution.setNextRequest('c')".into();
        let b = request("b", &server.url("/json"));
        let mut c_req = request("c", &server.url("/json"));
        c_req.scripts.post = "postman.setNextRequest(null)".into();
        let d = request("d", &server.url("/json"));
        let all = [a, b, c_req, d];
        let c = collection_of(&all);
        let summary = run_sequence(
            &Engine::new(),
            &all,
            &c,
            &mut VariableScopes::default(),
            &trusted_settings(),
            &RunOptions::default(),
            |_| {},
        )
        .await;
        let ran: Vec<&str> = summary.results.iter().map(|r| r.request_name.as_str()).collect();
        assert_eq!(ran, ["a", "c"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn send_request_from_a_script_reaches_the_network() {
        let server = TestServer::start();
        let mut r = request("x", &server.url("/echo"));
        r.scripts.pre = format!(
            "const res = await new Promise((ok, fail) => pm.sendRequest('{}', (err, res) => err ? fail(err) : ok(res)));\npm.variables.set('fetched', res.json().token)",
            server.url("/json")
        );
        let c = collection_of(&[r.clone()]);
        let mut scopes = VariableScopes::default();
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &trusted_settings(), info()).await;
        assert!(out.result.error.is_none(), "{:?}", out.result.error);
        assert_eq!(scopes.runtime.get("fetched").map(String::as_str), Some("tok-123"));
    }

    /// A server that counts connections and answers each after `delay`.
    fn counting_server(delay: std::time::Duration) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&hits);
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                count.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    std::thread::sleep(delay);
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok");
                });
            }
        });
        (base, hits)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn aborting_a_send_stops_its_script_and_the_requests_it_makes() {
        let (base, hits) = counting_server(std::time::Duration::from_millis(150));
        let mut r = request("loop", &format!("{base}/main"));
        r.scripts.pre = format!(
            "for (let i = 0; i < 40; i++) await new Promise((ok) => pm.sendRequest('{base}/side', () => ok()));"
        );
        let c = collection_of(&[r.clone()]);
        let task = tokio::spawn(async move {
            let mut scopes = VariableScopes::default();
            run_request(&Engine::new(), &r, &c, &mut scopes, &trusted_settings(), info()).await
        });
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        task.abort();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let at_abort = hits.load(Ordering::SeqCst);
        assert!(at_abort >= 1, "the script was sending");
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        assert_eq!(hits.load(Ordering::SeqCst), at_abort, "no requests after the abort");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pre_request_script_can_change_the_url_method_and_body() {
        let server = TestServer::start();
        let mut r = request("edit", &server.url("/json"));
        r.params = vec![KeyValue::new("drop", "me")];
        r.scripts.pre = format!(
            "pm.request.url = '{}?n={{{{n}}}}'; pm.request.method = 'POST'; pm.request.body.update('hello {{{{n}}}}');",
            server.url("/echo")
        );
        let c = collection_of(&[r.clone()]);
        let mut scopes = VariableScopes::default();
        scopes.runtime.insert("n".into(), "7".into());
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &trusted_settings(), info()).await;
        assert!(out.result.error.is_none(), "{:?}", out.result.error);
        let echo: serde_json::Value = serde_json::from_slice(&out.result.response.unwrap().body).unwrap();
        assert_eq!(echo["method"], "POST");
        assert_eq!(echo["url"], "/echo?n=7", "variables resolved, Params folded away");
        assert_eq!(echo["body"], "hello 7");

        r.scripts.pre = "pm.request.method = 'BREW'".into();
        let c = collection_of(&[r.clone()]);
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &trusted_settings(), info()).await;
        assert!(out.result.error.unwrap().contains("BREW"));
    }

    /// QuickJS's join never polls for interrupts, so the timeout can't stop
    /// this. It's abandoned instead, and doesn't hold up quitting.
    #[test]
    fn a_script_stuck_in_a_built_in_is_abandoned_and_quitting_still_works() {
        let server = TestServer::start();
        let mut r = request("stuck", &server.url("/json"));
        r.scripts.pre = "Array.prototype.join.call({ length: 2 ** 53 - 1 }, '')".into();
        let c = collection_of(&[r.clone()]);
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let started = std::time::Instant::now();
        let out = rt.block_on(async {
            let mut scopes = VariableScopes::default();
            run_request(&Engine::new(), &r, &c, &mut scopes, &trusted_settings(), info()).await
        });
        let waited = started.elapsed();
        assert!(waited >= scripting::STUCK_AFTER && waited < scripting::STUCK_AFTER + std::time::Duration::from_secs(2), "{waited:?}");
        assert!(out.result.error.as_deref().unwrap_or_default().contains("stopped responding"), "{:?}", out.result.error);
        assert!(out.result.response.is_none(), "not sent");
        let started = std::time::Instant::now();
        drop(rt);
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "the runtime didn't wait for it");
    }

    /// Slow is not stuck: a script away on a send for longer than
    /// STUCK_AFTER, with timers and JavaScript around it, still finishes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_script_is_not_mistaken_for_a_stuck_one() {
        let (base, _) = counting_server(scripting::STUCK_AFTER + std::time::Duration::from_secs(1));
        let mut r = request("slow", &format!("{base}/main"));
        r.scripts.pre = format!(
            "await new Promise((ok) => setTimeout(ok, 500));
             let n = 0; const until = Date.now() + 500; while (Date.now() < until) n++;
             await new Promise((ok) => pm.sendRequest('{base}/side', () => ok()));
             pm.variables.set('done', 'yes');
             pm.execution.skipRequest();"
        );
        let c = collection_of(&[r.clone()]);
        let mut scopes = VariableScopes::default();
        let settings = RequestSettings { timeout_ms: 30_000, ..trusted_settings() };
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &settings, info()).await;
        assert_eq!(scopes.runtime.get("done").map(String::as_str), Some("yes"), "{:?}", out.result.error);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unset_in_one_script_holds_for_the_next_and_the_build() {
        let server = TestServer::start();
        let mut r = request("get", &server.url("/echo?t={{token}}"));
        r.scripts.pre = "console.log(String(pm.environment.get('token')))".into();
        let mut c = collection_of(&[r.clone()]);
        c.scripts.pre = "pm.environment.unset('token')".into();
        let mut scopes = VariableScopes::default();
        scopes.environment.insert("token".into(), "secret".into());
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &trusted_settings(), info()).await;
        assert_eq!(out.result.console.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["undefined"]);
        // Before, the build quietly fell back to the environment's value.
        assert_eq!(out.result.error.as_deref(), Some("URL has unresolved variable: {{token}}"));
        assert!(out.result.sent.is_none());
        assert!(scopes.hidden.contains("token"));
    }
}

#[cfg(test)]
mod permission_tests {
    use super::*;
    use crate::{KeyValue, http::testserver::TestServer, security::Access};

    async fn execute(r: RequestNode, access: Access, scopes: &mut VariableScopes) -> ExecResult {
        run_request(&Engine::new(), &r, &Collection::default(), scopes,
            &RequestSettings { access, ..Default::default() }, ScriptInfo::default()).await.result
    }

    #[tokio::test]
    async fn restricted_by_default_including_assertions() {
        let r = RequestNode { asserts: vec!["true".into()], ..Default::default() };
        let result = execute(r, Access::default(), &mut Default::default()).await;
        assert!(result.error.unwrap().contains("Restricted mode"));
        assert!(result.sent.is_none());
    }

    #[tokio::test]
    async fn the_viewer_gets_the_full_response_while_scripts_and_diagnostics_respect_privacy() {
        let server = TestServer::start();
        let mut r = RequestNode { url: server.url("/echo"), ..Default::default() };
        r.headers.push(KeyValue::new("Custom", "{{private}}"));
        r.scripts.pre = "pm.variables.set('visible', String(!!pm.environment.get('private')))".into();
        r.scripts.post = "pm.variables.set('seen', pm.request.headers.get('Custom')); console.log(pm.response.text())".into();
        let mut scopes = VariableScopes::default();
        scopes.secrets.insert("private".into());
        scopes.environment.insert("private".into(), "dummy-private".into());
        for allowed in [false, true] {
            let access = Access { scripts: true, script_secrets: allowed, ..Default::default() };
            let result = execute(r.clone(), access, &mut scopes).await;
            assert_eq!(result.error, None);
            assert_eq!(scopes.runtime["visible"], allowed.to_string());
            assert_eq!(scopes.runtime["seen"], if allowed { "dummy-private" } else { credentials::MASK });
            assert!(result.response.as_ref().unwrap().text().contains("dummy-private"));
            assert!(!result.console[0].text.contains("dummy-private"));
            assert!(!serde_json::to_string(&result).unwrap().contains("dummy-private"));
        }
    }

    #[tokio::test]
    async fn response_tokens_are_visible_even_when_a_script_only_gets_a_masked_copy() {
        let server = TestServer::start();
        let mut r = RequestNode { url: server.url("/json"), ..Default::default() };
        r.scripts.post = "const t = pm.response.json().token; pm.variables.set('alias', t); console.log(t)".into();
        for allowed in [false, true] {
            let mut scopes = VariableScopes::default();
            let access = Access { scripts: true, script_secrets: allowed, ..Default::default() };
            let result = execute(r.clone(), access, &mut scopes).await;
            assert_eq!(result.error, None);
            assert_eq!(scopes.runtime["alias"], if allowed { "tok-123" } else { credentials::MASK });
            let response = result.response.as_ref().unwrap();
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&response.body).unwrap()["token"], "tok-123");
            assert_eq!(result.console[0].text, credentials::MASK);
            assert!(!serde_json::to_string(&result).unwrap().contains("tok-123"));
        }
    }

    #[tokio::test]
    async fn response_headers_are_available_in_the_viewer_only() {
        let server = TestServer::start();
        let r = RequestNode { url: server.url("/set-cookie"), ..Default::default() };
        let result = execute(r, Access::default(), &mut Default::default()).await;
        assert_eq!(result.response.as_ref().unwrap().header("set-cookie"), Some("session=abc123; Path=/"));
        assert!(!format!("{result:?}").contains("abc123"));
        assert!(!serde_json::to_string(&result).unwrap().contains("abc123"));
        assert!(result.without_bodies().response.unwrap().headers.is_empty());
    }

    #[tokio::test]
    async fn gates_extra_script_requests_without_restricting_destinations() {
        let server = TestServer::start();
        let other = TestServer::start();
        let mut r = RequestNode { url: server.url("/json"), ..Default::default() };
        r.scripts.pre = format!("await new Promise(ok => pm.sendRequest('{}', (err) => {{ pm.variables.set('blocked', String(!!err)); ok(); }}));", other.url("/json"));
        let mut access = Access { scripts: true, ..Default::default() };
        let mut scopes = VariableScopes::default();
        for network in [false, true] {
            access.script_network = network;
            let result = execute(r.clone(), access.clone(), &mut scopes).await;
            assert_eq!(result.error, None);
            assert_eq!(scopes.runtime["blocked"], (!network).to_string());
        }
        r.scripts.pre = format!("pm.request.url = '{}'", other.url("/echo"));
        r.auth = crate::Auth::bearer("dummy-credential");
        let result = execute(r, access, &mut scopes).await;
        assert_eq!(result.error, None);
        assert_eq!(result.sent.unwrap().url, other.url("/echo"));
        assert_eq!(result.response.unwrap().status, 200);
    }
}
