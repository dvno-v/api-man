//! Core data model, shared by the store, the HTTP pipeline, scripting, and the UI.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl HttpMethod {
    pub const ALL: [HttpMethod; 7] = [
        HttpMethod::Get,
        HttpMethod::Post,
        HttpMethod::Put,
        HttpMethod::Patch,
        HttpMethod::Delete,
        HttpMethod::Head,
        HttpMethod::Options,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Delete => "DELETE",
            HttpMethod::Head => "HEAD",
            HttpMethod::Options => "OPTIONS",
        }
    }

    /// Case-insensitive; `None` for anything outside [`HttpMethod::ALL`].
    pub fn parse(input: &str) -> Option<HttpMethod> {
        let upper = input.trim().to_ascii_uppercase();
        HttpMethod::ALL.into_iter().find(|m| m.as_str() == upper)
    }
}

impl std::fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A header, query param, form field, or variable. `enabled: false` keeps a
/// row around without sending it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValue {
    pub name: String,
    pub value: String,
    pub enabled: bool,
    /// Marks a value that must never be written to a committed file or shown unmasked.
    #[serde(default)]
    pub secret: bool,
    /// Multipart form fields only: `value` is a file path to upload rather than text.
    #[serde(default)]
    pub file: bool,
}

impl KeyValue {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        KeyValue { name: name.into(), value: value.into(), enabled: true, secret: false, file: false }
    }

    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthType {
    #[default]
    None,
    Inherit,
    Bearer,
    Basic,
    #[serde(rename = "apikey")]
    ApiKey,
}

impl AuthType {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthType::None => "none",
            AuthType::Inherit => "inherit",
            AuthType::Bearer => "bearer",
            AuthType::Basic => "basic",
            AuthType::ApiKey => "apikey",
        }
    }

    pub fn parse(input: &str) -> Option<AuthType> {
        match input.trim().to_ascii_lowercase().as_str() {
            "none" | "noauth" => Some(AuthType::None),
            "inherit" => Some(AuthType::Inherit),
            "bearer" => Some(AuthType::Bearer),
            "basic" => Some(AuthType::Basic),
            "apikey" | "api-key" | "api_key" => Some(AuthType::ApiKey),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AuthType::None => "No auth",
            AuthType::Inherit => "Inherit from parent",
            AuthType::Bearer => "Bearer token",
            AuthType::Basic => "Basic auth",
            AuthType::ApiKey => "API key",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiKeyPlacement {
    #[default]
    Header,
    Query,
}

/// Credentials. Empty strings mean "not set" and are not written to disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Auth {
    #[serde(rename = "type")]
    pub kind: AuthType,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// apikey only
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub placement: Option<ApiKeyPlacement>,
}

impl Auth {
    pub fn none() -> Self {
        Auth::default()
    }

    pub fn inherit() -> Self {
        Auth { kind: AuthType::Inherit, ..Auth::default() }
    }

    pub fn bearer(token: impl Into<String>) -> Self {
        Auth { kind: AuthType::Bearer, token: token.into(), ..Auth::default() }
    }

    pub fn basic(username: impl Into<String>, password: impl Into<String>) -> Self {
        Auth {
            kind: AuthType::Basic,
            username: username.into(),
            password: password.into(),
            ..Auth::default()
        }
    }

    pub fn api_key(key: impl Into<String>, value: impl Into<String>, placement: ApiKeyPlacement) -> Self {
        Auth {
            kind: AuthType::ApiKey,
            key: key.into(),
            value: value.into(),
            placement: Some(placement),
            ..Auth::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BodyType {
    #[default]
    None,
    Json,
    Text,
    Xml,
    /// multipart/form-data
    Form,
    /// application/x-www-form-urlencoded
    #[serde(rename = "urlencoded")]
    UrlEncoded,
    /// Sent as a JSON `{ query, variables }` POST body.
    #[serde(rename = "graphql")]
    GraphQl,
    /// Raw bytes read from `Body::file` at send time.
    Binary,
}

impl BodyType {
    pub const ALL: [BodyType; 8] = [
        BodyType::None,
        BodyType::Json,
        BodyType::Text,
        BodyType::Xml,
        BodyType::UrlEncoded,
        BodyType::Form,
        BodyType::GraphQl,
        BodyType::Binary,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            BodyType::None => "none",
            BodyType::Json => "json",
            BodyType::Text => "text",
            BodyType::Xml => "xml",
            BodyType::Form => "form",
            BodyType::UrlEncoded => "urlencoded",
            BodyType::GraphQl => "graphql",
            BodyType::Binary => "binary",
        }
    }

    pub fn parse(input: &str) -> Option<BodyType> {
        BodyType::ALL.into_iter().find(|t| t.as_str() == input.trim().to_ascii_lowercase())
    }

    pub fn label(self) -> &'static str {
        match self {
            BodyType::None => "None",
            BodyType::Json => "JSON",
            BodyType::Text => "Text",
            BodyType::Xml => "XML",
            BodyType::Form => "Multipart form",
            BodyType::UrlEncoded => "Form URL-encoded",
            BodyType::GraphQl => "GraphQL",
            BodyType::Binary => "Binary file",
        }
    }

    /// Body types edited as a key/value table rather than as text.
    pub fn uses_fields(self) -> bool {
        matches!(self, BodyType::Form | BodyType::UrlEncoded)
    }
}

/// A request body. Every variant's data is kept when the type changes, so
/// switching JSON → form → JSON loses nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Body {
    #[serde(rename = "type")]
    pub kind: BodyType,
    /// json / text / xml, and the query for graphql.
    #[serde(default)]
    pub text: String,
    /// form / urlencoded.
    #[serde(default)]
    pub fields: Vec<KeyValue>,
    /// graphql only: the variables object, as JSON text.
    #[serde(default)]
    pub variables: String,
    /// binary only: path of the file to send, relative to the collection root or absolute.
    #[serde(default)]
    pub file: String,
}

impl Body {
    pub fn uploads_file(&self) -> bool {
        self.kind == BodyType::Binary || self.kind == BodyType::Form && self.fields.iter().any(|f| f.enabled && f.file)
    }

    pub fn none() -> Self {
        Body::default()
    }

    pub fn text(kind: BodyType, text: impl Into<String>) -> Self {
        Body { kind, text: text.into(), ..Body::default() }
    }

    pub fn fields(kind: BodyType, fields: Vec<KeyValue>) -> Self {
        Body { kind, fields, ..Body::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scripts {
    /// Pre-request script. Empty means none.
    #[serde(default)]
    pub pre: String,
    /// Post-response script. Empty means none.
    #[serde(default)]
    pub post: String,
}

impl Scripts {
    pub fn is_empty(&self) -> bool {
        self.pre.trim().is_empty() && self.post.trim().is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestNode {
    /// Stable id: the backing file path, as a string.
    pub id: String,
    pub name: String,
    /// The `.yaml` file backing this request.
    pub file_path: PathBuf,
    pub method: HttpMethod,
    pub url: String,
    pub params: Vec<KeyValue>,
    pub headers: Vec<KeyValue>,
    pub body: Body,
    pub auth: Auth,
    pub scripts: Scripts,
    /// One expression per line, evaluated after the response arrives.
    pub asserts: Vec<String>,
    /// Sort order within its folder.
    pub seq: i64,
    pub docs: String,
    /// Set when the file couldn't be read (a merge conflict, a typo): why.
    /// Such a request is a placeholder, so it's never written over the file.
    #[serde(skip)]
    pub unreadable: Option<String>,
}

impl RequestNode {
    /// A blank request in the shape a new file starts with.
    pub fn new(name: impl Into<String>, file_path: PathBuf) -> Self {
        RequestNode {
            id: path_id(&file_path),
            name: name.into(),
            file_path,
            auth: Auth::inherit(),
            ..RequestNode::default()
        }
    }

    /// Points the request at a new backing file, keeping `id` in step.
    pub fn set_path(&mut self, file_path: PathBuf) {
        self.id = path_id(&file_path);
        self.file_path = file_path;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderNode {
    /// Stable id: the backing directory path, as a string.
    pub id: String,
    pub name: String,
    pub dir_path: PathBuf,
    pub children: Vec<TreeNode>,
    pub seq: i64,
    /// Applied to requests inside that inherit their auth. Default: inherit.
    pub auth: Auth,
    /// Run for every request inside, between the collection's and the request's own.
    pub scripts: Scripts,
    pub docs: String,
}

impl FolderNode {
    pub fn new(name: impl Into<String>, dir_path: PathBuf) -> Self {
        FolderNode {
            id: path_id(&dir_path),
            name: name.into(),
            dir_path,
            auth: Auth::inherit(),
            ..FolderNode::default()
        }
    }
}

// Most nodes are requests, so boxing them would add an indirection to the
// common case to save space in the rare one.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TreeNode {
    Request(RequestNode),
    Folder(FolderNode),
}

impl TreeNode {
    pub fn id(&self) -> &str {
        match self {
            TreeNode::Request(r) => &r.id,
            TreeNode::Folder(f) => &f.id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            TreeNode::Request(r) => &r.name,
            TreeNode::Folder(f) => &f.name,
        }
    }

    pub fn seq(&self) -> i64 {
        match self {
            TreeNode::Request(r) => r.seq,
            TreeNode::Folder(f) => f.seq,
        }
    }

    pub fn is_folder(&self) -> bool {
        matches!(self, TreeNode::Folder(_))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    pub id: String,
    pub name: String,
    /// The collection root directory.
    pub root_dir: PathBuf,
    pub children: Vec<TreeNode>,
    /// Applied to every request in the collection unless overridden.
    pub headers: Vec<KeyValue>,
    pub auth: Auth,
    /// Collection-wide variables; an environment overrides these by name.
    pub variables: Vec<KeyValue>,
    pub scripts: Scripts,
    pub docs: String,
}

impl Collection {
    pub fn new(name: impl Into<String>, root_dir: PathBuf) -> Self {
        Collection { id: path_id(&root_dir), name: name.into(), root_dir, ..Collection::default() }
    }

    /// Every request, depth-first in tree order.
    pub fn requests(&self) -> Vec<&RequestNode> {
        fn walk<'a>(nodes: &'a [TreeNode], out: &mut Vec<&'a RequestNode>) {
            for node in nodes {
                match node {
                    TreeNode::Request(r) => out.push(r),
                    TreeNode::Folder(f) => walk(&f.children, out),
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.children, &mut out);
        out
    }

    pub fn find(&self, id: &str) -> Option<&TreeNode> {
        fn walk<'a>(nodes: &'a [TreeNode], id: &str) -> Option<&'a TreeNode> {
            for node in nodes {
                if node.id() == id {
                    return Some(node);
                }
                if let TreeNode::Folder(f) = node
                    && let Some(found) = walk(&f.children, id)
                {
                    return Some(found);
                }
            }
            None
        }
        walk(&self.children, id)
    }

    pub fn find_request(&self, id: &str) -> Option<&RequestNode> {
        match self.find(id) {
            Some(TreeNode::Request(r)) => Some(r),
            _ => None,
        }
    }

    /// The folders enclosing `request_id`, outermost first. Empty for a
    /// request at the root, or one that is not in the tree.
    pub fn ancestors(&self, request_id: &str) -> Vec<&FolderNode> {
        fn walk<'a>(nodes: &'a [TreeNode], id: &str, trail: &mut Vec<&'a FolderNode>) -> bool {
            for node in nodes {
                match node {
                    TreeNode::Request(r) if r.id == id => return true,
                    TreeNode::Request(_) => {}
                    TreeNode::Folder(f) => {
                        trail.push(f);
                        if walk(&f.children, id, trail) {
                            return true;
                        }
                        trail.pop();
                    }
                }
            }
            false
        }
        let mut trail = Vec::new();
        if walk(&self.children, request_id, &mut trail) { trail } else { Vec::new() }
    }

    /// Requests under `dir` (a folder path or the root), depth-first in tree order.
    pub fn requests_under(&self, dir: &Path) -> Vec<&RequestNode> {
        if dir == self.root_dir {
            return self.requests();
        }
        fn walk<'a>(nodes: &'a [TreeNode], dir: &Path, inside: bool, out: &mut Vec<&'a RequestNode>) {
            for node in nodes {
                match node {
                    TreeNode::Request(r) if inside => out.push(r),
                    TreeNode::Request(_) => {}
                    TreeNode::Folder(f) => walk(&f.children, dir, inside || f.dir_path == dir, out),
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.children, dir, false, &mut out);
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Environment {
    pub name: String,
    pub file_path: PathBuf,
    pub values: Vec<KeyValue>,
    /// True when the file is gitignored (`*.local.yaml`) and may hold secrets.
    pub local: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResponseTiming {
    /// Wall-clock milliseconds from send to last byte.
    pub total_ms: f64,
    /// Milliseconds until the response headers arrived.
    pub first_byte_ms: f64,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    pub status_text: String,
    /// e.g. "HTTP/1.1", "HTTP/2".
    pub version: String,
    /// In arrival order; a repeated header (Set-Cookie) appears once per value.
    pub headers: Vec<(String, String)>,
    /// The decoded body (after content-encoding), possibly truncated at the size cap.
    pub body: Arc<Vec<u8>>,
    /// True when the content type is textual and `body` is shown as text.
    pub is_text: bool,
    /// Decoded size in bytes.
    pub body_size: usize,
    /// True when the body hit the size cap and was cut short.
    pub truncated: bool,
    pub timing: ResponseTiming,
    /// Each hop the client followed, in order.
    pub redirects: Vec<String>,
}

// Response headers and bodies can contain newly minted credentials.
impl std::fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("body_size", &self.body_size)
            .field("timing", &self.timing)
            .finish_non_exhaustive()
    }
}

impl HttpResponse {
    fn into_summary(mut self) -> Self {
        self.headers = Vec::new();
        self.body = Arc::default();
        self
    }

    /// The first value of a header, case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn content_type(&self) -> Option<&str> {
        self.header("content-type")
    }

    /// The body as text, replacing invalid UTF-8.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestResult {
    pub name: String,
    pub passed: bool,
    pub error: Option<String>,
}

impl TestResult {
    pub fn pass(name: impl Into<String>) -> Self {
        TestResult { name: name.into(), passed: true, error: None }
    }

    pub fn fail(name: impl Into<String>, error: impl Into<String>) -> Self {
        TestResult { name: name.into(), passed: false, error: Some(error.into()) }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    #[default]
    Log,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleLine {
    pub level: LogLevel,
    pub text: String,
}

/// What actually went on the wire, after interpolation, scripts, and auth.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Arc<Vec<u8>>>,
    /// Headers that carry credentials under a name of the user's choosing
    /// (an API key's), dropped like `Authorization` on a redirect elsewhere.
    #[serde(default)]
    pub credential_headers: Vec<String>,
    #[serde(default)]
    pub credential_query: Option<String>,
    /// Omit uploads and unstructured credentials from presentation copies.
    #[serde(default)]
    pub private_body: bool,
    #[serde(default)]
    pub private_url: bool,
}

impl SentRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Replaces every header of this name (case-insensitively), or appends it.
    pub fn set_header(&mut self, name: &str, value: &str) {
        if let Some(slot) = self.headers.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            slot.0 = name.to_string();
            slot.1 = value.to_string();
            let mut seen = false;
            self.headers.retain(|(n, _)| {
                if !n.eq_ignore_ascii_case(name) {
                    return true;
                }
                let keep = !seen;
                seen = true;
                keep
            });
        } else {
            self.headers.push((name.to_string(), value.to_string()));
        }
    }

    pub fn remove_header(&mut self, name: &str) {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    }

    /// The body as text for display, or `None` when there is no body.
    pub fn body_text(&self) -> Option<String> {
        self.body.as_ref().map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExecResult {
    pub request_id: String,
    pub request_name: String,
    pub sent: Option<SentRequest>,
    /// Full response for the interactive viewer. Keep only metadata in reports.
    #[serde(serialize_with = "serialize_response_summary")]
    pub response: Option<HttpResponse>,
    pub tests: Vec<TestResult>,
    pub console: Vec<ConsoleLine>,
    /// Set when the request could not complete at all (DNS, TLS, timeout, script throw).
    pub error: Option<String>,
    /// True when a pre-request script called `pm.execution.skipRequest()`.
    pub skipped: bool,
}

fn serialize_response_summary<S: serde::Serializer>(
    response: &Option<HttpResponse>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    response.clone().map(HttpResponse::into_summary).serialize(serializer)
}

impl ExecResult {
    /// This result without bodies or response headers, for keeping
    /// many: a run's rows and summary, where a 25 MB body each adds up.
    pub fn without_bodies(mut self) -> ExecResult {
        self.response = self.response.map(HttpResponse::into_summary);
        if let Some(sent) = self.sent.as_mut() {
            sent.body = None;
        }
        self
    }

    pub fn passed(&self) -> usize {
        self.tests.iter().filter(|t| t.passed).count()
    }

    pub fn failed(&self) -> usize {
        self.tests.iter().filter(|t| !t.passed).count()
    }
}

pub type VarMap = IndexMap<String, String>;

/// Variable scopes, lowest to highest precedence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariableScopes {
    pub secrets: std::collections::BTreeSet<String>,
    pub collection: VarMap,
    pub environment: VarMap,
    /// Set at runtime by scripts; survives for the life of the app session.
    pub runtime: VarMap,
    /// Unset by scripts (`pm.environment.unset`, ...): hidden from the
    /// environment and collection for the session, as the script saw it,
    /// until set again or cleared.
    pub hidden: std::collections::BTreeSet<String>,
}

impl VariableScopes {
    /// One lookup table: runtime beats environment beats collection.
    pub fn flatten(&self) -> VarMap {
        let mut out = self.collection.clone();
        for (k, v) in self.environment.iter() {
            out.insert(k.clone(), v.clone());
        }
        out.retain(|k, _| !self.hidden.contains(k));
        for (k, v) in self.runtime.iter() {
            out.insert(k.clone(), v.clone());
        }
        out
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        if let Some(value) = self.runtime.get(name) {
            return Some(value);
        }
        if self.hidden.contains(name) {
            return None;
        }
        self.environment.get(name).or_else(|| self.collection.get(name)).map(String::as_str)
    }

    /// Records a script's set (`Some`) or unset (`None`) in the session.
    pub fn apply_change(&mut self, name: &str, value: Option<&str>) {
        match value {
            Some(value) => {
                self.runtime.insert(name.to_string(), value.to_string());
                self.hidden.remove(name);
            }
            None => {
                self.runtime.shift_remove(name);
                self.hidden.insert(name.to_string());
            }
        }
    }
}

/// Enabled, named rows as a lookup table; later rows win.
pub fn rows_to_map(rows: &[KeyValue]) -> VarMap {
    rows.iter()
        .filter(|r| r.enabled && !r.name.is_empty())
        .map(|r| (r.name.clone(), r.value.clone()))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RequestSettings {
    /// Computed from local grants for this execution. Never accepted from YAML.
    #[serde(skip)]
    pub access: crate::security::Access,
    pub timeout_ms: u64,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    /// On by default; turn off for self-signed certs in dev environments.
    pub validate_tls: bool,
    /// Keep cookies from responses and send them back, like a browser (and Postman).
    pub cookie_jar: bool,
    /// Files outside any collection that were chosen with a file button on
    /// this computer, so may be uploaded. Kept per computer, never in a
    /// collection: a collection can't grant itself access to your files.
    #[serde(default)]
    pub allowed_files: Vec<std::path::PathBuf>,
}

impl Default for RequestSettings {
    fn default() -> Self {
        RequestSettings {
            access: Default::default(),
            timeout_ms: 30_000,
            follow_redirects: true,
            max_redirects: 10,
            validate_tls: true,
            cookie_jar: true,
            allowed_files: Vec::new(),
        }
    }
}

/// The id used for a node backed by `path`.
pub fn path_id(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
