//! Pre-request and post-response scripting with Postman's `pm.*` API.
//!
//! Scripts run in an embedded QuickJS engine with no filesystem, network, or
//! process access of their own (`pm.sendRequest` goes through [`SendHook`]).
//! That is a guardrail against mistakes, not a security boundary: the trust
//! model is Postman's — you are running code you or your team wrote.
//!
//! The whole `pm` API lives in `prelude.js`. The host hands it one JSON string
//! describing the request, response, and variable scopes, drives the event loop
//! (promise jobs, `pm.sendRequest`, `setTimeout`), and reads the outcome back
//! as one JSON string. Native functions exist only for what JavaScript cannot
//! do itself: the network hook, hashing, and UUIDs.

mod native;

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use rquickjs::{Context, Ctx, Function, Runtime, Value};
use serde::Deserialize;
use serde_json::json;

use crate::model::{
    ConsoleLine, HttpResponse, KeyValue, LogLevel, RequestNode, SentRequest, TestResult,
    VariableScopes,
};

/// Scripts are cut off here so an accidental `while (true)` cannot wedge the app.
pub const SCRIPT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a script's timers may keep it waiting in all. Waiting isn't
/// running, so it doesn't count against [`SCRIPT_TIMEOUT`], but an interval
/// nobody clears must still end.
pub const MAX_TIMER_WAIT: Duration = Duration::from_secs(60);

/// A script that shows no sign of life for this long is stuck inside a
/// built-in QuickJS can't interrupt (`Array.prototype.join` on an array-like
/// of length 2**53-1 loops for ever without polling). No single call can
/// legitimately take longer than a script's whole allowance.
pub const STUCK_AFTER: Duration = Duration::from_secs(SCRIPT_TIMEOUT.as_secs() + 2);

thread_local! {
    static CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
    static HEARTBEAT: RefCell<Option<Heartbeat>> = const { RefCell::new(None) };
}

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// A script's sign of life: beats while JavaScript runs, waits on a timer,
/// or is away on a `pm.sendRequest`. A caller watching it from another
/// thread can tell a slow script from a stuck one ([`STUCK_AFTER`]).
#[derive(Clone, Debug)]
pub struct Heartbeat(Arc<AtomicU64>);

impl Default for Heartbeat {
    fn default() -> Self {
        Heartbeat(Arc::new(AtomicU64::new(now_ms())))
    }
}

impl Heartbeat {
    fn beat(&self) {
        self.0.store(now_ms(), Ordering::Relaxed);
    }

    /// Away on a send, whose own timeout bounds it.
    fn away(&self) {
        self.0.store(u64::MAX, Ordering::Relaxed);
    }

    /// How long since the last beat.
    pub fn silent_for(&self) -> Duration {
        Duration::from_millis(now_ms().saturating_sub(self.0.load(Ordering::Relaxed)))
    }
}

/// Runs `f`, during which scripts on this thread beat `heartbeat`.
pub fn with_heartbeat<R>(heartbeat: Heartbeat, f: impl FnOnce() -> R) -> R {
    HEARTBEAT.with(|h| *h.borrow_mut() = Some(heartbeat));
    let out = f();
    HEARTBEAT.with(|h| *h.borrow_mut() = None);
    out
}

/// Runs `f`, during which any script on this thread stops as soon as
/// `cancel` is set: mid-JavaScript, while waiting on a timer, or before its
/// next `pm.sendRequest`. (The send hook itself should watch it too.)
pub fn with_cancel<R>(cancel: Arc<AtomicBool>, f: impl FnOnce() -> R) -> R {
    CANCEL.with(|c| *c.borrow_mut() = Some(cancel));
    let out = f();
    CANCEL.with(|c| *c.borrow_mut() = None);
    out
}

/// The engine's heap cap, so a runaway allocation fails the script, not the app.
const MEMORY_LIMIT: usize = 128 * 1024 * 1024;

/// QuickJS's own recursion guard. Kept well under the 2 MiB stacks of the
/// threads scripts run on, so deep recursion is a script error, not a crash.
const MAX_STACK: usize = 768 * 1024;

const PRELUDE: &str = include_str!("prelude.js");

/// Performs an HTTP request on behalf of `pm.sendRequest`. Called synchronously
/// from the script thread; the runner supplies one backed by the real engine.
pub type SendHook<'a> = &'a (dyn Fn(SentRequest) -> Result<HttpResponse, String> + Sync + 'a);

/// A change a pre-request script made to the outgoing request's headers via
/// `pm.request.headers.add/upsert/remove`. Applied after the request is built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderOp {
    Upsert { name: String, value: String },
    Remove { name: String },
}

/// Changes a pre-request script made to `pm.request`: its method, URL
/// (assigned, `update`d, or through its query), and raw body.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RequestEdits {
    pub method: Option<String>,
    pub url: Option<String>,
    pub body: Option<String>,
}

impl RequestEdits {
    pub fn is_empty(&self) -> bool {
        self.method.is_none() && self.url.is_none() && self.body.is_none()
    }

    /// Applies the edits to the request about to be built. A new URL holds
    /// the whole query, so the Params rows are folded into it. Returns a
    /// complaint for an edit that can't be applied.
    pub fn apply(&self, request: &mut RequestNode) -> Option<String> {
        if let Some(url) = &self.url {
            request.url = url.clone();
            request.params.clear();
        }
        if let Some(text) = &self.body {
            if request.body.kind == crate::model::BodyType::None {
                request.body.kind = crate::model::BodyType::Text;
            }
            request.body.text = text.clone();
        }
        let method = self.method.as_deref()?;
        match crate::model::HttpMethod::parse(method) {
            Some(m) => {
                request.method = m;
                None
            }
            None => Some(format!("pm.request.method = \u{201c}{method}\u{201d} isn't a method api-man can send")),
        }
    }
}

/// Runner flow control from `pm.execution.setNextRequest` / `postman.setNextRequest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextRequest {
    /// Jump to the request with this name.
    Named(String),
    /// `setNextRequest(null)`: stop the run after this request.
    Stop,
}

/// Facts exposed as `pm.info`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptInfo {
    pub request_name: String,
    pub request_id: String,
    /// Zero-based.
    pub iteration: usize,
    pub iteration_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptOutcome {
    pub tests: Vec<TestResult>,
    pub console: Vec<ConsoleLine>,
    /// Variables the script set (`Some`) or unset (`None`), in order, to be
    /// folded into the runtime scope.
    pub runtime_vars: IndexMap<String, Option<String>>,
    /// Pre-request only.
    pub header_ops: Vec<HeaderOp>,
    /// `None` when the script did not call setNextRequest.
    pub next_request: Option<NextRequest>,
    /// Pre-request only: `pm.execution.skipRequest()` was called.
    pub skip_request: bool,
    /// Pre-request only: what the script changed of `pm.request` besides
    /// headers. See [`RequestEdits::apply`].
    pub request_edits: RequestEdits,
    /// Set only when the script itself threw (or timed out).
    pub error: Option<String>,
}

/// Runs a pre-request script. `pm.request` describes `request` as stored
/// (variables unresolved); header edits come back as [`ScriptOutcome::header_ops`].
pub fn run_pre_request(
    code: &str,
    scopes: &VariableScopes,
    request: &RequestNode,
    info: &ScriptInfo,
    send: Option<SendHook<'_>>,
) -> ScriptOutcome {
    pre_request_with_timeout(code, scopes, request, info, send, SCRIPT_TIMEOUT)
}

/// Runs a post-response script, then each declarative assertion expression
/// (one per entry, evaluated against `res`/`pm.response`, truthy or
/// `undefined` passes).
pub fn run_post_response(
    code: &str,
    asserts: &[String],
    scopes: &VariableScopes,
    sent: &SentRequest,
    response: &HttpResponse,
    info: &ScriptInfo,
    send: Option<SendHook<'_>>,
) -> ScriptOutcome {
    post_response_with_timeout(code, asserts, scopes, sent, response, info, send, SCRIPT_TIMEOUT)
}

pub(crate) fn pre_request_with_timeout(
    code: &str,
    scopes: &VariableScopes,
    request: &RequestNode,
    info: &ScriptInfo,
    send: Option<SendHook<'_>>,
    timeout: Duration,
) -> ScriptOutcome {
    if code.trim().is_empty() {
        return ScriptOutcome::default();
    }
    let context = json!({
        "event": "prerequest",
        "scopes": scopes_json(scopes),
        "request": request_json(request),
        "sent": null,
        "response": null,
        "info": info_json(info),
        "hasSend": send.is_some(),
    });
    execute(&context.to_string(), code, &[], send, timeout)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn post_response_with_timeout(
    code: &str,
    asserts: &[String],
    scopes: &VariableScopes,
    sent: &SentRequest,
    response: &HttpResponse,
    info: &ScriptInfo,
    send: Option<SendHook<'_>>,
    timeout: Duration,
) -> ScriptOutcome {
    let asserts: Vec<String> = asserts
        .iter()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .collect();
    if code.trim().is_empty() && asserts.is_empty() {
        return ScriptOutcome::default();
    }
    let context = json!({
        "event": "test",
        "scopes": scopes_json(scopes),
        "request": null,
        "sent": sent_json(sent),
        "response": response_json(response),
        "info": info_json(info),
        "hasSend": send.is_some(),
    });
    execute(&context.to_string(), code, &asserts, send, timeout)
}

// ---------------------------------------------------------------- context JSON

fn scopes_json(scopes: &VariableScopes) -> serde_json::Value {
    // Names an earlier script unset stay unset in this one.
    let visible = |map: &crate::model::VarMap| -> crate::model::VarMap {
        map.iter().filter(|(k, _)| !scopes.hidden.contains(*k)).map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    json!({
        "collection": visible(&scopes.collection),
        "environment": visible(&scopes.environment),
        "runtime": scopes.runtime,
    })
}

fn pairs(rows: &[KeyValue]) -> Vec<(String, String)> {
    rows.iter()
        .filter(|r| r.enabled && !r.name.is_empty())
        .map(|r| (r.name.clone(), r.value.clone()))
        .collect()
}

fn request_json(request: &RequestNode) -> serde_json::Value {
    json!({
        "id": request.id,
        "name": request.name,
        "method": request.method.as_str(),
        "url": request.url,
        "params": pairs(&request.params),
        "headers": pairs(&request.headers),
        "body": {
            "type": request.body.kind.as_str(),
            "text": request.body.text,
            "fields": pairs(&request.body.fields),
            "variables": request.body.variables,
        },
        "auth": request.auth.kind.as_str(),
    })
}

fn sent_json(sent: &SentRequest) -> serde_json::Value {
    json!({
        "method": sent.method,
        "url": sent.url,
        "headers": sent.headers,
        "body": sent.body_text(),
    })
}

fn response_json(response: &HttpResponse) -> serde_json::Value {
    json!({
        "code": response.status,
        "status": response.status_text,
        "headers": response.headers,
        "body": response.text(),
        "responseTime": response.timing.total_ms.round() as i64,
        "responseSize": response.body_size,
    })
}

fn info_json(info: &ScriptInfo) -> serde_json::Value {
    json!({
        "requestName": info.request_name,
        "requestId": info.request_id,
        "iteration": info.iteration,
        "iterationCount": info.iteration_count.max(1),
    })
}

// ------------------------------------------------------------------ the driver

/// The wall-clock allowance for one run. Time spent inside the send hook is
/// added back, so a slow `pm.sendRequest` does not eat the script's budget.
struct Budget {
    deadline: Cell<Instant>,
    timed_out: Cell<bool>,
    timeout: Duration,
    /// Time spent sleeping for timers so far.
    waited: Cell<Duration>,
    timers_ran_out: Cell<bool>,
    cancel: Option<Arc<AtomicBool>>,
    cancelled: Cell<bool>,
    heartbeat: Option<Heartbeat>,
}

impl Budget {
    fn beat(&self) {
        if let Some(h) = &self.heartbeat {
            h.beat();
        }
    }

    fn extend(&self, by: Duration) {
        self.deadline.set(self.deadline.get() + by);
    }

    /// True once the caller has cancelled; remembers it.
    fn cancelled(&self) -> bool {
        if self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            self.cancelled.set(true);
        }
        self.cancelled.get()
    }

    /// Out of time or cancelled. Checked between callbacks too: a stream of
    /// short timer callbacks may never trip the interrupt handler.
    fn stopped(&self) -> bool {
        self.beat();
        if Instant::now() >= self.deadline.get() {
            self.timed_out.set(true);
        }
        self.timed_out.get() || self.cancelled()
    }

    /// Sleeps up to `wait` for a timer, in short slices so cancelling is
    /// prompt. The time is added back to the budget. False: stop the script.
    fn sleep_for_timer(&self, wait: Duration) -> bool {
        if self.waited.get().checked_add(wait).is_none_or(|total| total > MAX_TIMER_WAIT) {
            self.timers_ran_out.set(true);
            return false;
        }
        let started = Instant::now();
        let until = started + wait;
        while Instant::now() < until {
            self.beat();
            if self.cancelled() {
                return false;
            }
            std::thread::sleep((until - Instant::now()).min(Duration::from_millis(20)));
        }
        // A busy system can wake us substantially later than requested.
        // Charge all of that time to the timer limit, not the JS deadline.
        let slept = started.elapsed();
        self.waited.set(self.waited.get() + slept);
        self.extend(slept);
        true
    }
}

#[derive(Deserialize)]
struct Finish {
    tests: Vec<FinishTest>,
    console: Vec<FinishLine>,
    vars: Vec<(String, Option<String>)>,
    #[serde(rename = "headerOps")]
    header_ops: Vec<FinishOp>,
    next: Option<FinishNext>,
    skip: bool,
    error: Option<String>,
    #[serde(default)]
    edits: Option<RequestEdits>,
}

#[derive(Deserialize)]
struct FinishTest {
    name: String,
    passed: bool,
    error: Option<String>,
}

#[derive(Deserialize)]
struct FinishLine {
    level: String,
    text: String,
}

#[derive(Deserialize)]
struct FinishOp {
    op: String,
    name: String,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
struct FinishNext {
    #[serde(default)]
    stop: bool,
    name: Option<String>,
}

/// What `pm.sendRequest` asked for, as normalised by the prelude.
#[derive(Deserialize)]
struct SendSpec {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
}

fn execute(
    context: &str,
    code: &str,
    asserts: &[String],
    send: Option<SendHook<'_>>,
    timeout: Duration,
) -> ScriptOutcome {
    match execute_inner(context, code, asserts, send, timeout) {
        Ok(outcome) => outcome,
        Err(error) => ScriptOutcome { error: Some(error), ..ScriptOutcome::default() },
    }
}

fn execute_inner(
    context: &str,
    code: &str,
    asserts: &[String],
    send: Option<SendHook<'_>>,
    timeout: Duration,
) -> Result<ScriptOutcome, String> {
    let runtime = Runtime::new().map_err(|e| format!("Could not start the script engine: {e}"))?;
    runtime.set_memory_limit(MEMORY_LIMIT);
    runtime.set_max_stack_size(MAX_STACK);

    let budget = Rc::new(Budget {
        deadline: Cell::new(Instant::now() + timeout),
        timed_out: Cell::new(false),
        timeout,
        waited: Cell::new(Duration::ZERO),
        timers_ran_out: Cell::new(false),
        cancel: CANCEL.with(|c| c.borrow().clone()),
        cancelled: Cell::new(false),
        heartbeat: HEARTBEAT.with(|h| h.borrow().clone()),
    });
    let watch = Rc::clone(&budget);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        watch.beat();
        if watch.cancelled() {
            return true;
        }
        if Instant::now() >= watch.deadline.get() {
            watch.timed_out.set(true);
            true
        } else {
            false
        }
    })));

    let js = Context::full(&runtime).map_err(|e| format!("Could not start the script engine: {e}"))?;

    js.with(|ctx| -> Result<ScriptOutcome, String> {
        let internal = |e: rquickjs::Error| format!("Script engine error: {e}");
        let globals = ctx.globals();
        globals.set("__AM_CTX", context).map_err(internal)?;

        let queue: Rc<RefCell<Vec<(u32, String)>>> = Rc::default();
        native::install(&ctx, Rc::clone(&queue)).map_err(internal)?;

        if let Err(err) = ctx.eval::<(), _>(PRELUDE) {
            return Err(format!("Script engine error: {}", exception_text(&ctx, err)));
        }

        // Errors the host saw directly (a syntax error, a timeout); errors the
        // script raised at runtime are collected by the prelude instead.
        let mut host_error: Option<String> = None;

        let wrapped = format!("__am_start((async () => {{\n{code}\n}})())");
        if let Err(err) = ctx.eval::<(), _>(wrapped) {
            host_error = Some(exception_text(&ctx, err));
        }

        drive(&ctx, &queue, send, &budget, &mut host_error);

        if !budget.stopped()
            && let Ok(assert) = globals.get::<_, Function>("__am_assert")
        {
            for expression in asserts {
                if let Err(err) = assert.call::<_, ()>((expression.as_str(),)) {
                    let text = exception_text(&ctx, err);
                    if budget.timed_out.get() {
                        break;
                    }
                    host_error.get_or_insert(text);
                }
                // An assertion may start async work (rare, but harmless to finish).
                drive(&ctx, &queue, send, &budget, &mut host_error);
            }
        }

        if budget.cancelled() {
            host_error = Some("Script cancelled".into());
        } else if budget.timed_out.get() {
            host_error = Some(format!("Script timed out after {} ms", budget.timeout.as_millis()));
        } else if budget.timers_ran_out.get() {
            host_error = Some(format!("Script timers kept it waiting over {} s (an interval never cleared?)", MAX_TIMER_WAIT.as_secs()));
        }

        // Collecting results must not be cut off by an expired budget.
        budget.deadline.set(Instant::now() + Duration::from_secs(2));
        let finish: Function = globals.get("__am_finish").map_err(internal)?;
        let raw: String = match finish.call(()) {
            Ok(raw) => raw,
            Err(err) => return Err(format!("Script engine error: {}", exception_text(&ctx, err))),
        };
        let parsed: Finish =
            serde_json::from_str(&raw).map_err(|e| format!("Script engine error: {e}"))?;
        Ok(into_outcome(parsed, host_error))
    })
}

/// Runs the event loop until nothing is left: promise jobs, then queued
/// `pm.sendRequest` calls, then timers in delay order.
fn drive(
    ctx: &Ctx<'_>,
    queue: &Rc<RefCell<Vec<(u32, String)>>>,
    send: Option<SendHook<'_>>,
    budget: &Budget,
    host_error: &mut Option<String>,
) {
    let globals = ctx.globals();
    loop {
        if budget.stopped() {
            return;
        }
        if let Err(job) = ctx.drain_jobs() {
            if budget.timed_out.get() {
                return;
            }
            let text = match job.into_value(ctx) {
                Ok(value) => value_text(ctx, value),
                Err(e) => e.to_string(),
            };
            host_error.get_or_insert(text);
            continue;
        }

        let pending: Vec<(u32, String)> = queue.borrow_mut().drain(..).collect();
        if !pending.is_empty() {
            let Ok(done) = globals.get::<_, Function>("__am_send_done") else { return };
            for (id, spec) in pending {
                if budget.stopped() {
                    return;
                }
                let started = Instant::now();
                if let Some(h) = &budget.heartbeat {
                    h.away();
                }
                let result = perform_send(send, &spec);
                budget.beat();
                budget.extend(started.elapsed());
                if let Err(err) = done.call::<_, ()>((id, result)) {
                    let text = exception_text(ctx, err);
                    if budget.timed_out.get() {
                        return;
                    }
                    host_error.get_or_insert(text);
                }
            }
            continue;
        }

        // Nothing else to do: wait for the next timer, then run it.
        let Ok(next_timer) = globals.get::<_, Function>("__am_next_timer") else { return };
        let wait = next_timer.call::<_, f64>(()).unwrap_or(-1.0);
        if wait < 0.0 {
            return;
        }
        let wait = Duration::try_from_secs_f64(wait / 1000.0).unwrap_or(Duration::MAX);
        if !wait.is_zero() && !budget.sleep_for_timer(wait) {
            return;
        }
        let Ok(run_timer) = globals.get::<_, Function>("__am_run_timer") else { return };
        match run_timer.call::<_, bool>(()) {
            Ok(true) => continue,
            Ok(false) => return,
            Err(err) => {
                let text = exception_text(ctx, err);
                if !budget.timed_out.get() {
                    host_error.get_or_insert(text);
                }
                return;
            }
        }
    }
}

fn perform_send(send: Option<SendHook<'_>>, spec: &str) -> String {
    let fail = |error: String| json!({ "ok": false, "error": error }).to_string();
    let Some(send) = send else {
        return fail("pm.sendRequest is not available here".into());
    };
    let spec: SendSpec = match serde_json::from_str(spec) {
        Ok(spec) => spec,
        Err(e) => return fail(format!("Could not read the request: {e}")),
    };
    if spec.url.trim().is_empty() {
        return fail("pm.sendRequest needs a URL".into());
    }
    let request = SentRequest {
        method: spec.method,
        url: spec.url,
        headers: spec.headers,
        body: spec.body.map(|b| Arc::new(b.into_bytes())),
        ..SentRequest::default()
    };
    match send(request) {
        Ok(response) => json!({ "ok": true, "response": response_json(&response) }).to_string(),
        Err(error) => fail(error),
    }
}

fn into_outcome(finish: Finish, host_error: Option<String>) -> ScriptOutcome {
    let tests = finish
        .tests
        .into_iter()
        .map(|t| TestResult { name: t.name, passed: t.passed, error: if t.passed { None } else { t.error } })
        .collect();
    let console = finish
        .console
        .into_iter()
        .map(|line| ConsoleLine {
            level: match line.level.as_str() {
                "info" => LogLevel::Info,
                "warn" => LogLevel::Warn,
                "error" => LogLevel::Error,
                _ => LogLevel::Log,
            },
            text: line.text,
        })
        .collect();
    let mut runtime_vars = IndexMap::new();
    for (name, value) in finish.vars {
        runtime_vars.insert(name, value);
    }
    let header_ops = finish
        .header_ops
        .into_iter()
        .map(|op| match op.op.as_str() {
            "remove" => HeaderOp::Remove { name: op.name },
            _ => HeaderOp::Upsert { name: op.name, value: op.value },
        })
        .collect();
    let next_request = finish.next.map(|next| match next.name {
        Some(name) if !next.stop => NextRequest::Named(name),
        _ => NextRequest::Stop,
    });

    ScriptOutcome {
        tests,
        console,
        runtime_vars,
        header_ops,
        next_request,
        skip_request: finish.skip,
        request_edits: finish.edits.unwrap_or_default(),
        error: host_error.or(finish.error),
    }
}

/// The message of the exception behind `err`.
fn exception_text(ctx: &Ctx<'_>, err: rquickjs::Error) -> String {
    match err {
        rquickjs::Error::Exception => value_text(ctx, ctx.catch()),
        other => other.to_string(),
    }
}

/// Describes a thrown value: an Error's message (prefixed with its name for a
/// SyntaxError, which otherwise reads like a runtime failure), else the value.
fn value_text<'js>(_ctx: &Ctx<'js>, value: Value<'js>) -> String {
    if let Some(exception) = value.as_exception() {
        let text = exception.message().unwrap_or_default();
        let name: Option<String> = exception.as_object().get("name").ok();
        return match name.as_deref() {
            Some("SyntaxError") => format!("SyntaxError: {text}"),
            Some("InternalError") if text == "interrupted" => "Script was interrupted".into(),
            _ if text.is_empty() => name.unwrap_or_else(|| "Error".into()),
            _ => text,
        };
    }
    if let Some(s) = value.as_string() {
        return s.to_string().unwrap_or_default();
    }
    if value.is_undefined() {
        return "undefined".into();
    }
    if value.is_null() {
        return "null".into();
    }
    if let Some(obj) = value.as_object()
        && let Ok(message) = obj.get::<_, String>("message")
    {
        return message;
    }
    if let Some(n) = value.as_number() {
        return n.to_string();
    }
    if let Some(b) = value.as_bool() {
        return b.to_string();
    }
    "Script threw a value that is not an Error".into()
}
