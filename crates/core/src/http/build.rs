//! Turns a stored request into exactly what goes on the wire.
//!
//! No network and no clock: everything that decides the final URL, headers, and
//! body is here so it can be tested directly and shown as a preview. The only
//! side effect is reading files for binary bodies and multipart file fields.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use url::Url;

use crate::model::{
    ApiKeyPlacement, Auth, AuthType, BodyType, Collection, FolderNode, KeyValue, RequestNode, SentRequest, VarMap,
};
use crate::template::{interpolate, resolve};

pub const USER_AGENT: &str = concat!("api-man/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct BuildError(pub String);

/// Multipart bodies need a boundary; the caller supplies one so this stays deterministic.
#[derive(Clone, Debug, Default)]
pub struct BuildOptions {
    /// Files outside the collection that may be read: those chosen with a
    /// file button on this computer ([`crate::RequestSettings::allowed_files`]).
    pub allowed_files: Vec<PathBuf>,
    pub multipart_boundary: Option<String>,
}

impl BuildOptions {
    pub fn random() -> Self {
        BuildOptions { multipart_boundary: Some(format!("----apiman{}", uuid::Uuid::new_v4().simple())), allowed_files: Vec::new() }
    }
}

/// `a=1&b=x%20y` as rows, decoded as a server reads them (`+` is a space).
/// Rows are stored decoded because the builder encodes them on send: a row
/// kept as `x%20y` would go out as `x%2520y`. `{{var}}` has nothing to decode.
pub fn query_rows(query: &str) -> Vec<KeyValue> {
    url::form_urlencoded::parse(query.as_bytes()).map(|(k, v)| KeyValue::new(k, v)).collect()
}

/// One query name or value, decoded as in [`query_rows`].
pub fn decode_query_part(text: &str) -> String {
    percent_encoding::percent_decode_str(&text.replace('+', " ")).decode_utf8_lossy().into_owned()
}

/// Escapes what would change a decoded name or value's meaning in a query
/// written by hand: `%`, `&`, `#`, `+`, and `=` in a name. Everything else,
/// `{{var}}` included, stays readable.
pub fn encode_query_part(text: &str, is_name: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '%' => out.push_str("%25"),
            '&' => out.push_str("%26"),
            '#' => out.push_str("%23"),
            '+' => out.push_str("%2B"),
            '=' if is_name => out.push_str("%3D"),
            c => out.push(c),
        }
    }
    out
}

fn resolved_rows(rows: &[KeyValue], vars: &VarMap) -> Vec<KeyValue> {
    rows.iter()
        .filter(|r| r.enabled && !r.name.trim().is_empty())
        .map(|r| KeyValue { name: interpolate(&r.name, vars), value: interpolate(&r.value, vars), ..r.clone() })
        .collect()
}

/// Headers are case-insensitive; a later write replaces the value but keeps the slot.
#[derive(Default)]
struct HeaderBag(Vec<(String, String)>);

impl HeaderBag {
    /// Makes `value` the header's only value, in the first one's slot.
    fn set(&mut self, name: &str, value: &str) {
        match self.0.iter().position(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some(at) => {
                self.0[at] = (name.to_string(), value.to_string());
                let mut index = 0;
                self.0.retain(|(n, _)| {
                    index += 1;
                    index - 1 == at || !n.eq_ignore_ascii_case(name)
                });
            }
            None => self.0.push((name.to_string(), value.to_string())),
        }
    }

    /// One scope's rows: the first row of a name replaces what an outer
    /// scope set, and later rows of that name repeat the header.
    fn set_rows(&mut self, rows: &[KeyValue]) {
        let mut seen: Vec<String> = Vec::new();
        for row in rows {
            let name = row.name.to_ascii_lowercase();
            if seen.contains(&name) {
                self.0.push((row.name.clone(), row.value.clone()));
            } else {
                self.set(&row.name, &row.value);
                seen.push(name);
            }
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn has(&self, name: &str) -> bool {
        self.0.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
    }
}

/// Walks `inherit` up through the enclosing folders to the collection. An
/// inherit that reaches the top unresolved means no auth.
pub fn effective_auth(request: &RequestNode, ancestors: &[&FolderNode], collection: &Collection) -> Auth {
    if request.auth.kind != AuthType::Inherit {
        return request.auth.clone();
    }
    for folder in ancestors.iter().rev() {
        if folder.auth.kind != AuthType::Inherit {
            return folder.auth.clone();
        }
    }
    if collection.auth.kind == AuthType::Inherit { Auth::none() } else { collection.auth.clone() }
}

/// Where the auth a request will use comes from, for display.
pub fn auth_source(request: &RequestNode, ancestors: &[&FolderNode]) -> Option<String> {
    if request.auth.kind != AuthType::Inherit {
        return None;
    }
    for folder in ancestors.iter().rev() {
        if folder.auth.kind != AuthType::Inherit {
            return Some(format!("folder \u{201c}{}\u{201d}", folder.name));
        }
    }
    Some("the collection".to_string())
}

/// Applies the auth. Returns the name of a header it put a credential in
/// under a name of the user's choosing (an API key's).
fn apply_auth(auth: &Auth, headers: &mut HeaderBag, url: &mut Url, vars: &VarMap) -> Option<String> {
    let v = |value: &str| interpolate(value, vars);
    match auth.kind {
        AuthType::Bearer => {
            let token = v(&auth.token);
            if !token.is_empty() {
                headers.set("Authorization", &format!("Bearer {token}"));
            }
        }
        AuthType::Basic => {
            let pair = format!("{}:{}", v(&auth.username), v(&auth.password));
            let encoded = base64::engine::general_purpose::STANDARD.encode(pair);
            headers.set("Authorization", &format!("Basic {encoded}"));
        }
        AuthType::ApiKey => {
            let key = v(&auth.key);
            if key.is_empty() {
                return None;
            }
            let value = v(&auth.value);
            match auth.placement.unwrap_or_default() {
                ApiKeyPlacement::Query => {
                    url.query_pairs_mut().append_pair(&key, &value);
                }
                ApiKeyPlacement::Header => {
                    headers.set(&key, &value);
                    return Some(key);
                }
            }
        }
        AuthType::None | AuthType::Inherit => {}
    }
    None
}

fn resolve_file(path: &str, root: &Path) -> PathBuf {
    let path = Path::new(path.trim());
    let expanded = match path.strip_prefix("~") {
        Ok(rest) => dirs::home_dir().map(|h| h.join(rest)).unwrap_or_else(|| path.to_path_buf()),
        Err(_) => path.to_path_buf(),
    };
    if expanded.is_absolute() { expanded } else { root.join(expanded) }
}

/// Reads a file to upload. Only files inside the collection folder, or ones
/// chosen with a file button on this computer, may be read: otherwise a
/// collection you were sent (or imported) could name `~/.ssh/id_rsa` and
/// post it wherever its URL points as soon as you press Send.
fn read_file(path: &str, root: &Path, allowed: &[PathBuf]) -> Result<(PathBuf, Vec<u8>), BuildError> {
    if path.trim().is_empty() {
        return Err(BuildError("No file chosen for the request body".into()));
    }
    let full = resolve_file(path, root);
    let unreadable = |e: std::io::Error| BuildError(format!("Could not read {}: {e}", full.display()));
    // Links resolved first: one inside the collection may point anywhere.
    let real = std::fs::canonicalize(&full).map_err(unreadable)?;
    let inside = std::fs::canonicalize(root).is_ok_and(|root| real.starts_with(root));
    // Local secret files (including legacy plaintext) must never be treated
    // as collection fixtures, including via a symlink.
    let name = real.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if name.ends_with(".local.yaml") || name.ends_with(".local.yml") || name.ends_with(".apiman-tmp") {
        return Err(BuildError("Local secret files cannot be uploaded.".into()));
    }
    if !real.is_file() {
        return Err(BuildError("Choose a regular file for upload.".into()));
    }
    if !inside && !allowed.contains(&real) {
        return Err(BuildError(format!(
            "Not sending {}: it's outside the collection folder, and a collection can't pick files from elsewhere on your computer. Choose it with the file button to allow it on this computer, or move it into the collection.",
            full.display()
        )));
    }
    std::fs::read(&real).map(|bytes| (full.clone(), bytes)).map_err(unreadable)
}

fn content_type_for(kind: BodyType) -> Option<&'static str> {
    match kind {
        BodyType::Json | BodyType::GraphQl => Some("application/json"),
        BodyType::Xml => Some("application/xml"),
        BodyType::Text => Some("text/plain"),
        BodyType::UrlEncoded => Some("application/x-www-form-urlencoded"),
        BodyType::Binary => Some("application/octet-stream"),
        BodyType::Form | BodyType::None => None,
    }
}

fn quote_disposition(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace(['\r', '\n'], " ")
}

fn build_body(
    request: &RequestNode,
    headers: &mut HeaderBag,
    vars: &VarMap,
    root: &Path,
    options: &BuildOptions,
) -> Result<Option<Vec<u8>>, BuildError> {
    let body = &request.body;
    let set_type = |headers: &mut HeaderBag, kind: BodyType| {
        if let Some(ct) = content_type_for(kind)
            && !headers.has("content-type") {
                headers.set("Content-Type", ct);
            }
    };

    match body.kind {
        BodyType::None => Ok(None),

        BodyType::Json | BodyType::Xml | BodyType::Text => {
            let text = interpolate(&body.text, vars);
            if text.is_empty() {
                return Ok(None);
            }
            set_type(headers, body.kind);
            Ok(Some(text.into_bytes()))
        }

        BodyType::GraphQl => {
            let query = interpolate(&body.text, vars);
            let variables_text = interpolate(&body.variables, vars);
            let mut payload = serde_json::Map::new();
            payload.insert("query".into(), serde_json::Value::String(query));
            if !variables_text.trim().is_empty() {
                let variables: serde_json::Value = serde_json::from_str(&variables_text)
                    .map_err(|e| BuildError(format!("GraphQL variables are not valid JSON: {e}")))?;
                payload.insert("variables".into(), variables);
            }
            set_type(headers, BodyType::GraphQl);
            Ok(Some(serde_json::to_vec(&payload).unwrap_or_default()))
        }

        BodyType::UrlEncoded => {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            for field in resolved_rows(&body.fields, vars) {
                form.append_pair(&field.name, &field.value);
            }
            set_type(headers, BodyType::UrlEncoded);
            Ok(Some(form.finish().into_bytes()))
        }

        BodyType::Form => {
            let boundary = options.multipart_boundary.clone().unwrap_or_else(|| "api-man-boundary".into());
            let mut out: Vec<u8> = Vec::new();
            for field in resolved_rows(&body.fields, vars) {
                out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
                if field.file {
                    let (path, bytes) = read_file(&field.value, root, &options.allowed_files)?;
                    let filename = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let mime = mime_guess::from_path(&path).first_or_octet_stream();
                    out.extend_from_slice(
                        format!(
                            "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {mime}\r\n\r\n",
                            quote_disposition(&field.name),
                            quote_disposition(&filename)
                        )
                        .as_bytes(),
                    );
                    out.extend_from_slice(&bytes);
                    out.extend_from_slice(b"\r\n");
                } else {
                    out.extend_from_slice(
                        format!(
                            "Content-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n",
                            quote_disposition(&field.name),
                            field.value
                        )
                        .as_bytes(),
                    );
                }
            }
            out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            // A multipart type set by hand still needs the boundary, or the
            // server can't find the parts.
            let by_hand = headers.get("content-type").map(str::to_string);
            match by_hand {
                Some(ct) if ct.to_ascii_lowercase().starts_with("multipart/") && !ct.to_ascii_lowercase().contains("boundary=") => {
                    headers.set("Content-Type", &format!("{}; boundary={boundary}", ct.trim_end().trim_end_matches(';')));
                }
                Some(_) => {}
                None => headers.set("Content-Type", &format!("multipart/form-data; boundary={boundary}")),
            }
            Ok(Some(out))
        }

        BodyType::Binary => {
            let (path, bytes) = read_file(&interpolate(&body.file, vars), root, &options.allowed_files)?;
            if !headers.has("content-type") {
                headers.set("Content-Type", mime_guess::from_path(&path).first_or_octet_stream().essence_str());
            }
            Ok(Some(bytes))
        }
    }
}

fn is_local_host(rest: &str) -> bool {
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let name = if host.starts_with('[') {
        host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    matches!(name.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]")
        || name.ends_with(".localhost")
}

/// Adds a scheme to a URL typed without one: `http://` for local hosts,
/// `https://` for everything else.
pub fn with_scheme(raw: &str) -> String {
    let has_scheme = raw.find("://").is_some_and(|at| {
        let scheme = &raw[..at];
        !scheme.is_empty()
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    if has_scheme {
        raw.to_string()
    } else if is_local_host(raw) {
        format!("http://{raw}")
    } else {
        format!("https://{raw}")
    }
}

/// Resolves variables, merges collection headers and inherited auth, and
/// assembles the final URL and body.
///
/// Header precedence, lowest to highest: collection headers, request headers,
/// auth. Auth wins last so a token is never shadowed by a stale header row.
pub fn build_request(
    request: &RequestNode,
    collection: &Collection,
    vars: &VarMap,
    options: &BuildOptions,
) -> Result<SentRequest, BuildError> {
    let resolved = resolve(&request.url, vars);
    let raw_url = resolved.text.trim().to_string();
    if raw_url.is_empty() {
        return Err(BuildError("Request has no URL".into()));
    }

    if !resolved.runaway.is_empty() {
        let names: Vec<String> = resolved.runaway.iter().map(|n| format!("{{{{{n}}}}}")).collect();
        return Err(BuildError(format!(
            "{} keeps growing as it's filled in (does it refer to itself?), so it wasn't",
            names.join(", ")
        )));
    }
    // A leftover `{{name}}` would be percent-encoded into the host and the
    // request sent somewhere meaningless. Refuse instead.
    if !resolved.missing.is_empty() {
        let names: Vec<String> = resolved.missing.iter().map(|n| format!("{{{{{n}}}}}")).collect();
        let plural = if names.len() > 1 { "s" } else { "" };
        return Err(BuildError(format!("URL has unresolved variable{plural}: {}", names.join(", "))));
    }

    let mut url = Url::parse(&with_scheme(&raw_url)).map_err(|_| BuildError("Not a valid URL".into()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(BuildError(format!("Unsupported scheme \u{201c}{}\u{201d}; use http or https", url.scheme())));
    }

    let params = resolved_rows(&request.params, vars);
    if !params.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for param in &params {
            pairs.append_pair(&param.name, &param.value);
        }
    }

    let mut headers = HeaderBag::default();
    headers.set_rows(&resolved_rows(&collection.headers, vars));
    headers.set_rows(&resolved_rows(&request.headers, vars));

    let ancestors = collection.ancestors(&request.id);
    let auth = effective_auth(request, &ancestors, collection);
    let credential = apply_auth(&auth, &mut headers, &mut url, vars);
    let credential_query = (auth.kind == AuthType::ApiKey && auth.placement == Some(ApiKeyPlacement::Query))
        .then(|| interpolate(&auth.key, vars));

    let body = build_body(request, &mut headers, vars, &collection.root_dir, options)?;

    if !headers.has("accept") {
        headers.set("Accept", "*/*");
    }
    if !headers.has("user-agent") {
        headers.set("User-Agent", USER_AGENT);
    }

    // Keep the sensitivity of custom fields when the built request is
    // passed directly to a snippet generator without the original scopes.
    let private = |text: &str| crate::template::tokens(text).iter().any(|t| {
        crate::credentials::sensitive(&t.name) || collection.variables.iter().any(|v| v.secret && v.name == t.name)
    });
    let private_row = |r: &KeyValue| r.enabled && (r.secret || private(&r.value));
    let mut credential_headers: Vec<_> = credential.into_iter().collect();
    for row in collection.headers.iter().chain(&request.headers).filter(|r| private_row(r)) {
        credential_headers.push(interpolate(&row.name, vars));
    }
    let private_url = private(&crate::credentials::map_url(&request.url, None, |_| String::new()))
        || request.params.iter().any(|r| private_row(r) && !crate::credentials::sensitive(&r.name));
    let private_body = request.body.uploads_file() || if request.body.kind.uses_fields() {
        request.body.fields.iter().any(|r| private_row(r)
            || request.body.kind == BodyType::Form && r.enabled && crate::credentials::sensitive(&r.name))
    } else {
        [&request.body.text, &request.body.variables].iter().any(|text| {
            if !text.contains("{{") { return false; }
            // JSON credential fields are already masked individually.
            if text.trim_start().starts_with(['{', '[']) {
                private(&crate::credentials::map_json(text, |_| String::new()))
            } else {
                private(text)
            }
        })
    };
    Ok(SentRequest {
        method: request.method.as_str().to_string(),
        url: url.to_string(),
        headers: headers.0,
        body: body.map(Arc::new),
        credential_headers,
        credential_query,
        private_body,
        private_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Body, HttpMethod, TreeNode};

    fn vars(pairs: &[(&str, &str)]) -> VarMap {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn request(url: &str) -> RequestNode {
        let mut r = RequestNode::new("r", PathBuf::from("/c/r.yaml"));
        r.url = url.into();
        r
    }

    fn collection() -> Collection {
        Collection::new("c", PathBuf::from("/c"))
    }

    fn build(r: &RequestNode, c: &Collection, v: &VarMap) -> SentRequest {
        build_request(r, c, v, &BuildOptions { multipart_boundary: Some("B".into()), ..BuildOptions::default() }).unwrap()
    }

    fn body_text(sent: &SentRequest) -> String {
        sent.body_text().unwrap_or_default()
    }

    #[test]
    fn interpolates_the_url() {
        let sent = build(&request("{{base}}/users/{{id}}"), &collection(), &vars(&[("base", "https://api.test"), ("id", "7")]));
        assert_eq!(sent.url, "https://api.test/users/7");
        assert_eq!(sent.method, "GET");
    }

    #[test]
    fn adds_a_scheme_when_missing() {
        assert_eq!(build(&request("api.test/x"), &collection(), &VarMap::new()).url, "https://api.test/x");
        assert_eq!(build(&request("localhost:3000/x"), &collection(), &VarMap::new()).url, "http://localhost:3000/x");
        assert_eq!(with_scheme("127.0.0.1"), "http://127.0.0.1");
        assert_eq!(with_scheme("HTTP://a.b"), "HTTP://a.b");
    }

    #[test]
    fn appends_enabled_params_and_keeps_existing_ones() {
        let mut r = request("https://api.test/x?keep=1");
        r.params = vec![KeyValue::new("q", "a b"), KeyValue::new("skip", "1").disabled(), KeyValue::new("n", "{{n}}")];
        let sent = build(&r, &collection(), &vars(&[("n", "5")]));
        assert_eq!(sent.url, "https://api.test/x?keep=1&q=a+b&n=5");
    }

    #[test]
    fn rejects_bad_urls() {
        let err = |url: &str| build_request(&request(url), &collection(), &VarMap::new(), &BuildOptions::default()).unwrap_err().0;
        assert_eq!(err(""), "Request has no URL");
        assert_eq!(err("{{base}}/x"), "URL has unresolved variable: {{base}}");
        assert_eq!(err("{{a}}{{b}}"), "URL has unresolved variables: {{a}}, {{b}}");
        assert!(err("http://exa mple.com").starts_with("Not a valid URL"));
        assert!(err("ftp://x.y").contains("Unsupported scheme"));
    }

    #[test]
    fn merges_collection_headers_under_request_headers() {
        let mut c = collection();
        c.headers = vec![KeyValue::new("X-Client", "api-man"), KeyValue::new("accept", "text/plain")];
        let mut r = request("https://a.test");
        r.headers = vec![KeyValue::new("Accept", "application/json"), KeyValue::new("X-Id", "{{id}}")];
        let sent = build(&r, &c, &vars(&[("id", "9")]));
        assert_eq!(sent.header("x-client"), Some("api-man"));
        assert_eq!(sent.header("accept"), Some("application/json"));
        assert_eq!(sent.header("X-Id"), Some("9"));
        assert_eq!(sent.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("accept")).count(), 1);
        assert_eq!(sent.header("user-agent"), Some(USER_AGENT));
    }

    #[test]
    fn repeated_request_headers_are_all_sent() {
        let mut c = collection();
        c.headers = vec![KeyValue::new("X-Tag", "default"), KeyValue::new("X-Env", "dev")];
        let mut r = request("https://a.test");
        r.headers = vec![KeyValue::new("X-Tag", "a"), KeyValue::new("x-tag", "b"), KeyValue::new("Authorization", "stale")];
        r.auth = Auth::bearer("t");
        let sent = build(&r, &c, &vars(&[]));
        let tags: Vec<_> = sent.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("x-tag")).map(|(_, v)| v.as_str()).collect();
        assert_eq!(tags, ["a", "b"], "the request's rows replace the collection's, and repeat");
        assert_eq!(sent.header("x-env"), Some("dev"));
        let auth: Vec<_> = sent.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("authorization")).collect();
        assert_eq!(auth.len(), 1, "auth still sets one value");
        assert_eq!(sent.header("authorization"), Some("Bearer t"));
    }

    #[test]
    fn auth_inherits_through_folders_to_the_collection() {
        let mut c = collection();
        c.auth = Auth::bearer("{{token}}");
        let mut r = request("https://a.test");
        r.auth = Auth::inherit();
        c.children = vec![TreeNode::Request(r.clone())];
        let v = vars(&[("token", "abc")]);
        assert_eq!(build(&r, &c, &v).header("authorization"), Some("Bearer abc"));

        // A folder in between with its own auth wins over the collection.
        let mut folder = FolderNode::new("f", PathBuf::from("/c/f"));
        let mut inner = request("https://a.test");
        inner.set_path(PathBuf::from("/c/f/r.yaml"));
        inner.auth = Auth::inherit();
        folder.auth = Auth::basic("u", "p");
        folder.children = vec![TreeNode::Request(inner.clone())];
        c.children.push(TreeNode::Folder(folder));
        assert_eq!(build(&inner, &c, &v).header("authorization"), Some("Basic dTpw"));

        // The request's own auth wins over both.
        inner.auth = Auth::none();
        assert_eq!(build(&inner, &c, &v).header("authorization"), None);
    }

    #[test]
    fn api_key_in_query_and_header() {
        let mut r = request("https://a.test/x");
        r.auth = Auth::api_key("key", "{{k}}", ApiKeyPlacement::Query);
        assert_eq!(build(&r, &collection(), &vars(&[("k", "s3")])).url, "https://a.test/x?key=s3");
        r.auth = Auth::api_key("X-Api-Key", "s3", ApiKeyPlacement::Header);
        assert_eq!(build(&r, &collection(), &VarMap::new()).header("x-api-key"), Some("s3"));
    }

    #[test]
    fn auth_beats_a_handwritten_authorization_header() {
        let mut r = request("https://a.test");
        r.headers = vec![KeyValue::new("Authorization", "Bearer stale")];
        r.auth = Auth::bearer("fresh");
        assert_eq!(build(&r, &collection(), &VarMap::new()).header("authorization"), Some("Bearer fresh"));
    }

    #[test]
    fn doubly_inherited_auth_is_none() {
        let mut c = collection();
        c.auth = Auth::inherit();
        let mut r = request("https://a.test");
        r.auth = Auth::inherit();
        assert_eq!(build(&r, &c, &VarMap::new()).header("authorization"), None);
    }

    #[test]
    fn json_body_sets_type_unless_explicit() {
        let mut r = request("https://a.test");
        r.method = HttpMethod::Post;
        r.body = Body::text(BodyType::Json, "{\"id\": \"{{id}}\"}");
        let sent = build(&r, &collection(), &vars(&[("id", "1")]));
        assert_eq!(body_text(&sent), "{\"id\": \"1\"}");
        assert_eq!(sent.header("content-type"), Some("application/json"));

        r.headers = vec![KeyValue::new("Content-Type", "application/vnd.api+json")];
        assert_eq!(build(&r, &collection(), &VarMap::new()).header("content-type"), Some("application/vnd.api+json"));
    }

    #[test]
    fn urlencoded_and_multipart() {
        let mut r = request("https://a.test");
        r.body = Body::fields(BodyType::UrlEncoded, vec![KeyValue::new("a", "1 2"), KeyValue::new("b", "&")]);
        let sent = build(&r, &collection(), &VarMap::new());
        assert_eq!(body_text(&sent), "a=1+2&b=%26");
        assert_eq!(sent.header("content-type"), Some("application/x-www-form-urlencoded"));

        r.body.kind = BodyType::Form;
        let sent = build(&r, &collection(), &VarMap::new());
        assert_eq!(
            body_text(&sent),
            "--B\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1 2\r\n--B\r\nContent-Disposition: form-data; name=\"b\"\r\n\r\n&\r\n--B--\r\n"
        );
        assert_eq!(sent.header("content-type"), Some("multipart/form-data; boundary=B"));
    }

    #[test]
    fn multipart_file_fields_and_binary_bodies_read_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("pic.png"), [1u8, 2, 3]).unwrap();
        let mut c = collection();
        c.root_dir = dir.path().to_path_buf();
        let mut r = request("https://a.test");
        r.body = Body::fields(BodyType::Form, vec![KeyValue { file: true, ..KeyValue::new("upload", "pic.png") }]);
        let sent = build(&r, &c, &VarMap::new());
        let body = sent.body.unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("filename=\"pic.png\"\r\nContent-Type: image/png\r\n\r\n"));
        assert!(body.windows(3).any(|w| w == [1, 2, 3]));

        r.body = Body { kind: BodyType::Binary, file: "pic.png".into(), ..Body::default() };
        let sent = build(&r, &c, &VarMap::new());
        assert_eq!(sent.body.as_deref().map(Vec::as_slice), Some(&[1u8, 2, 3][..]));
        assert_eq!(sent.header("content-type"), Some("image/png"), "guessed from the name");

        r.body.file = "missing.bin".into();
        assert!(build_request(&r, &c, &VarMap::new(), &BuildOptions::default()).unwrap_err().0.contains("Could not read"));
    }

    /// A collection you were sent can't read files from elsewhere on your
    /// computer: not by absolute path, `~`, `..`, a variable, or a link.
    #[test]
    fn uploads_come_from_the_collection_or_your_own_choice() {
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("id_rsa");
        std::fs::write(&secret, "PRIVATE KEY").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("col");
        std::fs::create_dir_all(root.join("files")).unwrap();
        std::fs::write(root.join("files/ok.txt"), "fine").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, root.join("files/link")).unwrap();
        let mut c = collection();
        c.root_dir = root.clone();
        let send = |path: &str, allowed: &[PathBuf]| {
            let mut r = request("https://a.test");
            r.body = Body { kind: BodyType::Binary, file: path.into(), ..Body::default() };
            let options = BuildOptions { allowed_files: allowed.to_vec(), ..BuildOptions::default() };
            build_request(&r, &c, &vars(&[("key", secret.to_str().unwrap())]), &options).map(|s| s.body.unwrap().to_vec()).map_err(|e| e.0)
        };
        assert_eq!(send("files/ok.txt", &[]).unwrap(), b"fine");
        assert_eq!(send("./files/../files/ok.txt", &[]).unwrap(), b"fine");
        std::fs::write(dir.path().join("outside"), "PRIVATE KEY").unwrap();
        std::fs::write(root.join("collection.local.yaml"), "legacy").unwrap();
        assert!(send("collection.local.yaml", &[]).unwrap_err().contains("secret files"));
        for path in [secret.to_str().unwrap(), "{{key}}", "../outside"] {
            let err = send(path, &[]).unwrap_err();
            assert!(err.contains("outside the collection folder"), "{path}: {err}");
        }
        let chosen = std::fs::canonicalize(&secret).unwrap();
        assert_eq!(send(secret.to_str().unwrap(), std::slice::from_ref(&chosen)).unwrap(), b"PRIVATE KEY", "chosen on this computer");
        #[cfg(unix)]
        {
            assert!(send("files/link", &[]).unwrap_err().contains("outside the collection folder"));
            assert_eq!(send("files/link", &[chosen]).unwrap(), b"PRIVATE KEY");
        }

        // The same rule for a multipart file field.
        let mut r = request("https://a.test");
        r.body = Body::fields(BodyType::Form, vec![KeyValue { file: true, ..KeyValue::new("f", secret.to_str().unwrap()) }]);
        assert!(build_request(&r, &c, &VarMap::new(), &BuildOptions::default()).unwrap_err().0.contains("outside"));
    }

    #[test]
    fn a_multipart_type_set_by_hand_gets_the_boundary() {
        let mut r = request("https://a.test");
        r.body = Body::fields(BodyType::Form, vec![KeyValue::new("a", "1")]);
        for (typed, sent) in [
            ("multipart/form-data", "multipart/form-data; boundary=B"),
            ("multipart/mixed;", "multipart/mixed; boundary=B"),
            ("multipart/form-data; boundary=mine", "multipart/form-data; boundary=mine"),
            ("text/plain", "text/plain"),
        ] {
            r.headers = vec![KeyValue::new("Content-Type", typed)];
            assert_eq!(build(&r, &collection(), &VarMap::new()).header("content-type"), Some(sent));
        }
    }

    #[test]
    fn a_variable_that_refers_to_itself_is_refused_not_expanded() {
        let mut r = request("https://a.test/{{a}}");
        let looping = vars(&[("a", &"{{a}}".repeat(20))]);
        let started = std::time::Instant::now();
        let err = build_request(&r, &collection(), &looping, &BuildOptions::default()).unwrap_err().0;
        assert!(err.contains("{{a}} keeps growing"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        // Through a header too, where nothing checks for leftovers.
        r.url = "https://a.test".into();
        r.headers = vec![KeyValue::new("X", "{{a}}")];
        let started = std::time::Instant::now();
        let sent = build_request(&r, &collection(), &looping, &BuildOptions::default()).unwrap();
        assert!(sent.header("x").unwrap().len() < 4 << 20);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        // Nesting that only looks deep still fills in.
        let nested = vars(&[("url", "{{scheme}}://{{host}}"), ("scheme", "https"), ("host", "{{sub}}.test"), ("sub", "api")]);
        r.url = "{{url}}/v1".into();
        assert_eq!(build(&r, &collection(), &nested).url, "https://api.test/v1");
    }

    #[test]
    fn graphql_wraps_query_and_variables() {
        let mut r = request("https://a.test/graphql");
        r.body = Body { kind: BodyType::GraphQl, text: "query { user(id: $id) { name } }".into(), variables: "{\"id\": {{id}}}".into(), ..Body::default() };
        let sent = build(&r, &collection(), &vars(&[("id", "3")]));
        let json: serde_json::Value = serde_json::from_slice(sent.body.as_ref().unwrap()).unwrap();
        assert_eq!(json["query"], "query { user(id: $id) { name } }");
        assert_eq!(json["variables"]["id"], 3);
        r.body.variables = "{oops".into();
        assert!(build_request(&r, &collection(), &vars(&[("id", "3")]), &BuildOptions::default()).is_err());
    }

    #[test]
    fn no_body_for_none_or_empty_text() {
        let mut r = request("https://a.test");
        assert!(build(&r, &collection(), &VarMap::new()).body.is_none());
        r.body = Body::text(BodyType::Json, "");
        let sent = build(&r, &collection(), &VarMap::new());
        assert!(sent.body.is_none());
        assert_eq!(sent.header("content-type"), None);
    }
}
