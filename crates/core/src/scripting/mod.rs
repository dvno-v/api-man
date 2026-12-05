//! Pre-request and post-response scripting with Postman's `pm.*` API.
//!
//! Scripts run in an embedded QuickJS engine with no filesystem, network, or
//! process access of their own (`pm.sendRequest` goes through [`SendHook`]).
//! That is a guardrail against mistakes, not a security boundary: the trust
//! model is Postman's — you are running code you or your team wrote.

use std::time::Duration;

use crate::model::{
    ConsoleLine, HttpResponse, RequestNode, SentRequest, TestResult, VariableScopes,
};
use indexmap::IndexMap;

/// Scripts are cut off here so an accidental `while (true)` cannot wedge the app.
pub const SCRIPT_TIMEOUT: Duration = Duration::from_secs(5);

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
    let _ = (code, scopes, request, info, send);
    todo!("scripting: run_pre_request")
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
    let _ = (code, asserts, scopes, sent, response, info, send);
    todo!("scripting: run_post_response")
}
