//! The full send pipeline: pre-request scripts → build → network →
//! post-response scripts and assertions. And the collection runner on top.
//!
//! Scripts run at every level, outermost first, as in Postman: the
//! collection's, then each enclosing folder's, then the request's own.
//! Variables a pre-request script sets are visible to the build step, so a
//! script that fetches a token can put it straight into `{{token}}`.

use std::time::Instant;

use crate::http::build::{build_request, BuildOptions};
use crate::http::engine::Engine;
use crate::model::{
    Collection, ConsoleLine, ExecResult, LogLevel, RequestNode, RequestSettings, SentRequest, VariableScopes,
};
use crate::scripting::{self, HeaderOp, NextRequest, ScriptInfo, ScriptOutcome};
use crate::template::interpolate;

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

/// Folds variables a script set or unset into the runtime scope.
fn absorb(scopes: &mut VariableScopes, outcome: &ScriptOutcome) {
    for (name, value) in &outcome.runtime_vars {
        match value {
            Some(value) => {
                scopes.runtime.insert(name.clone(), value.clone());
            }
            None => {
                scopes.runtime.shift_remove(name);
            }
        }
    }
}

/// Runs a script on the blocking pool with a `pm.sendRequest` hook wired to
/// the real engine.
async fn run_script<F>(engine: &Engine, settings: &RequestSettings, call: F) -> ScriptOutcome
where
    F: FnOnce(scripting::SendHook<'_>) -> ScriptOutcome + Send + 'static,
{
    let engine = engine.clone();
    let settings = settings.clone();
    let handle = tokio::runtime::Handle::current();
    let joined = tokio::task::spawn_blocking(move || {
        let hook = move |mut sent: SentRequest| -> Result<crate::model::HttpResponse, String> {
            handle.block_on(engine.execute(&mut sent, &settings)).map_err(|e| e.0)
        };
        call(&hook)
    })
    .await;
    joined.unwrap_or_else(|err| ScriptOutcome { error: Some(format!("the script engine crashed: {err}")), ..ScriptOutcome::default() })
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
    let mut result = ExecResult {
        request_id: request.id.clone(),
        request_name: request.name.clone(),
        ..ExecResult::default()
    };
    let mut next = None;
    let mut header_ops = Vec::new();

    for stage in stages(request, collection, true) {
        let (code, snapshot, req, info) = (stage.code.clone(), scopes.clone(), request.clone(), info.clone());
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
        if outcome.skip_request {
            result.skipped = true;
            return RequestOutcome { result, next };
        }
    }

    let mut sent = match build_request(request, collection, &scopes.flatten(), &BuildOptions::random()) {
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
        let (code, snapshot, sent, response, info) =
            (stage.code.clone(), scopes.clone(), sent.clone(), response.clone(), info.clone());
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
            summary.results.push(result);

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
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &RequestSettings::default(), info()).await;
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
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &RequestSettings::default(), info()).await;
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
        let summary = run_sequence(
            &Engine::new(),
            &[login, me],
            &c,
            &mut scopes,
            &RequestSettings::default(),
            &RunOptions::default(),
            |_| events += 1,
        )
        .await;
        assert_eq!(events, 4);
        assert_eq!(summary.results.len(), 2);
        let echo: serde_json::Value =
            serde_json::from_slice(&summary.results[1].response.as_ref().unwrap().body).unwrap();
        assert_eq!(echo["headers"]["authorization"], "Bearer tok-123");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn build_failures_send_nothing() {
        let r = request("x", "{{missing}}/path");
        let c = collection_of(std::slice::from_ref(&r));
        let out = run_request(&Engine::new(), &r, &c, &mut VariableScopes::default(), &RequestSettings::default(), info()).await;
        assert_eq!(out.result.error.as_deref(), Some("URL has unresolved variable: {{missing}}"));
        assert!(out.result.sent.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_throwing_pre_request_script_stops_the_send() {
        let server = TestServer::start();
        let mut r = request("x", &server.url("/json"));
        r.scripts.pre = "throw new Error('nope')".into();
        let c = collection_of(&[r.clone()]);
        let out = run_request(&Engine::new(), &r, &c, &mut VariableScopes::default(), &RequestSettings::default(), info()).await;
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

        let out = run_request(&Engine::new(), &inner, &c, &mut VariableScopes::default(), &RequestSettings::default(), info()).await;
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
        let out = run_request(&Engine::new(), &r, &c, &mut VariableScopes::default(), &RequestSettings::default(), info()).await;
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
            &RequestSettings::default(),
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
        let out = run_request(&Engine::new(), &r, &c, &mut scopes, &RequestSettings::default(), info()).await;
        assert!(out.result.error.is_none(), "{:?}", out.result.error);
        assert_eq!(scopes.runtime.get("fetched").map(String::as_str), Some("tok-123"));
    }
}
