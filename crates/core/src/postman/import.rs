//! Reads a Postman Collection v2.0/v2.1 export into our model.
//!
//! Conversion is lossy where Postman is vague and we are not. Every drop is
//! recorded in `warnings` rather than silently swallowed, so an import always
//! says what it could not carry across.

use serde_json::{Map, Value};

use crate::model::{
    ApiKeyPlacement, Auth, AuthType, Body, BodyType, Collection, Environment, FolderNode,
    HttpMethod, KeyValue, RequestNode, Scripts, TreeNode,
};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ImportError(pub String);

#[derive(Clone, Debug)]
pub struct ImportResult {
    /// `root_dir`, ids, and file paths are placeholders; the caller assigns real ones.
    pub collection: Collection,
    pub warnings: Vec<String>,
    pub request_count: usize,
}

/// A scalar as text: strings verbatim, numbers and booleans formatted, anything else empty.
fn scalar(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// Postman descriptions are either a string or `{ content }`.
fn description(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => scalar(o.get("content")),
        _ => String::new(),
    }
}

fn is_true(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Bool(true)))
}

fn is_false(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Bool(false)))
}

/// Collections mark a row off with `disabled: true`; environments with `enabled: false`.
fn row_enabled(row: &Map<String, Value>) -> bool {
    !is_true(row.get("disabled")) && !is_false(row.get("enabled"))
}

fn key_values(rows: Option<&Value>) -> Vec<KeyValue> {
    let Some(Value::Array(rows)) = rows else { return Vec::new() };
    rows.iter()
        .filter_map(|row| {
            let row = row.as_object()?;
            let name = scalar(row.get("key")).trim().to_string();
            if name.is_empty() {
                return None;
            }
            Some(KeyValue {
                name,
                value: scalar(row.get("value")),
                enabled: row_enabled(row),
                secret: row.get("type").and_then(Value::as_str) == Some("secret"),
                file: false,
            })
        })
        .collect()
}

fn strip_query(raw: &str) -> &str {
    raw.split_once('?').map_or(raw, |(before, _)| before)
}

fn params_from_raw(raw: &str) -> Vec<KeyValue> {
    let Some((_, query)) = raw.split_once('?') else { return Vec::new() };
    // A fragment is not part of the query.
    let query = query.split_once('#').map_or(query, |(q, _)| q);
    crate::http::build::query_rows(query)
}

/// Postman's query rows hold the text as it appears in the URL, so `%20`
/// and `+` are still encoded; ours hold what the server reads.
fn decoded_rows(mut rows: Vec<KeyValue>) -> Vec<KeyValue> {
    for row in &mut rows {
        row.name = crate::http::build::decode_query_part(&row.name);
        row.value = crate::http::build::decode_query_part(&row.value);
    }
    rows
}

fn join_parts(value: Option<&Value>, separator: &str) -> String {
    match value {
        Some(Value::Array(parts)) => parts
            .iter()
            .map(|part| match part {
                // Some exports write path segments as `{ type, value }`.
                Value::Object(o) => scalar(o.get("value")),
                other => scalar(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(separator),
        other => scalar(other),
    }
}

/// Postman stores a URL either as a raw string or as exploded parts. The query
/// is extracted into `params` separately, so it is stripped here: leaving it in
/// both places would send every parameter twice.
fn url_to_string(url: Option<&Value>) -> String {
    match url {
        Some(Value::String(raw)) => strip_query(raw).to_string(),
        Some(Value::Object(parts)) => {
            if let Some(raw) = parts.get("raw").and_then(Value::as_str)
                && !raw.is_empty()
            {
                return strip_query(raw).to_string();
            }
            let host = join_parts(parts.get("host"), ".");
            let path = join_parts(parts.get("path"), "/");
            let protocol = scalar(parts.get("protocol"));
            let port = scalar(parts.get("port"));
            let scheme = if protocol.is_empty() { String::new() } else { format!("{protocol}://") };
            let port = if port.is_empty() { String::new() } else { format!(":{port}") };
            let slash = if !path.is_empty() && !path.starts_with('/') { "/" } else { "" };
            format!("{scheme}{host}{port}{slash}{path}")
        }
        _ => String::new(),
    }
}

/// Query params live in `url.query`, or inline in `url.raw` for older exports.
fn query_params(url: Option<&Value>) -> Vec<KeyValue> {
    match url {
        Some(Value::String(raw)) => params_from_raw(raw),
        Some(Value::Object(parts)) => match parts.get("query") {
            Some(Value::Array(rows)) if !rows.is_empty() => decoded_rows(key_values(parts.get("query"))),
            _ => params_from_raw(parts.get("raw").and_then(Value::as_str).unwrap_or("")),
        },
        _ => Vec::new(),
    }
}

/// Fills `:name` path segments from `url.variable`. Our model has no path
/// variables, so a segment with a value is substituted; one without is left
/// as written and reported.
fn apply_path_variables(url: String, raw_url: Option<&Value>, warnings: &mut Vec<String>, place: &str) -> String {
    let Some(Value::Object(parts)) = raw_url else { return url };
    let Some(Value::Array(variables)) = parts.get("variable") else { return url };
    if variables.is_empty() {
        return url;
    }

    let values: Vec<(String, String)> = variables
        .iter()
        .filter_map(|v| {
            let v = v.as_object()?;
            Some((scalar(v.get("key")), scalar(v.get("value"))))
        })
        .collect();

    let mut unfilled = Vec::new();
    let rebuilt = url
        .split('/')
        .map(|segment| {
            let Some(name) = segment.strip_prefix(':') else { return segment.to_string() };
            match values.iter().find(|(key, _)| key == name) {
                Some((_, value)) if !value.is_empty() => value.clone(),
                _ => {
                    unfilled.push(format!(":{name}"));
                    segment.to_string()
                }
            }
        })
        .collect::<Vec<_>>()
        .join("/");

    if !unfilled.is_empty() {
        warnings.push(format!(
            "{place}: path variable(s) {} have no value and were left in the URL as written.",
            unfilled.join(", ")
        ));
    }
    rebuilt
}

/// Reads one credential field. v2.1 writes `[{ key, value }]`; v2.0 wrote `{ key: value }`.
fn auth_field(rows: Option<&Value>, key: &str) -> String {
    match rows {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(Value::as_object)
            .find(|row| row.get("key").and_then(Value::as_str) == Some(key))
            .map(|row| scalar(row.get("value")))
            .unwrap_or_default(),
        Some(Value::Object(fields)) => scalar(fields.get(key)),
        _ => String::new(),
    }
}

fn convert_auth(auth: Option<&Value>, warnings: &mut Vec<String>, place: &str) -> Auth {
    let Some(auth) = auth.and_then(Value::as_object) else { return Auth::inherit() };
    let Some(kind) = auth.get("type").and_then(Value::as_str).filter(|t| !t.is_empty()) else {
        return Auth::inherit();
    };

    match kind {
        "inherit" => Auth::inherit(),
        "noauth" => Auth::none(),
        "bearer" => Auth::bearer(auth_field(auth.get("bearer"), "token")),
        "basic" => Auth::basic(
            auth_field(auth.get("basic"), "username"),
            auth_field(auth.get("basic"), "password"),
        ),
        "apikey" => {
            let rows = auth.get("apikey");
            let placement = if auth_field(rows, "in") == "query" {
                ApiKeyPlacement::Query
            } else {
                ApiKeyPlacement::Header
            };
            Auth::api_key(auth_field(rows, "key"), auth_field(rows, "value"), placement)
        }
        other => {
            warnings.push(format!("{place}: auth type \"{other}\" is not supported; set to none."));
            Auth::none()
        }
    }
}

/// A file field's `src` is a path, or an array of paths for multi-file fields.
fn file_src(value: Option<&Value>) -> String {
    match value {
        Some(Value::Array(paths)) => paths.first().map(|p| scalar(Some(p))).unwrap_or_default(),
        other => scalar(other),
    }
}

fn form_fields(rows: Option<&Value>) -> (Vec<KeyValue>, usize) {
    let Some(Value::Array(rows)) = rows else { return (Vec::new(), 0) };
    let mut files = 0;
    let fields = rows
        .iter()
        .filter_map(|row| {
            let row = row.as_object()?;
            let name = scalar(row.get("key")).trim().to_string();
            if name.is_empty() {
                return None;
            }
            let is_file = row.get("type").and_then(Value::as_str) == Some("file");
            if is_file {
                files += 1;
            }
            Some(KeyValue {
                name,
                value: if is_file { file_src(row.get("src")) } else { scalar(row.get("value")) },
                enabled: row_enabled(row),
                secret: false,
                file: is_file,
            })
        })
        .collect();
    (fields, files)
}

fn convert_body(body: Option<&Value>, warnings: &mut Vec<String>, place: &str) -> Body {
    let Some(body) = body.and_then(Value::as_object) else { return Body::none() };
    let Some(mode) = body.get("mode").and_then(Value::as_str).filter(|m| !m.is_empty()) else {
        return Body::none();
    };
    if is_true(body.get("disabled")) {
        warnings.push(format!("{place}: the body was disabled in Postman, so it wasn't imported."));
        return Body::none();
    }

    match mode {
        "raw" => {
            let language = body
                .get("options")
                .and_then(|o| o.get("raw"))
                .and_then(|r| r.get("language"))
                .and_then(Value::as_str);
            let kind = match language {
                Some("json") => BodyType::Json,
                Some("xml") => BodyType::Xml,
                _ => BodyType::Text,
            };
            Body::text(kind, scalar(body.get("raw")))
        }
        "urlencoded" => Body::fields(BodyType::UrlEncoded, key_values(body.get("urlencoded"))),
        "formdata" => {
            let (fields, files) = form_fields(body.get("formdata"));
            if files > 0 {
                warnings.push(format!(
                    "{place}: {files} file upload field(s) point at paths on the exporting machine; \
                     re-attach the files if they are missing here."
                ));
            }
            Body::fields(BodyType::Form, fields)
        }
        "graphql" => {
            let graphql = body.get("graphql").and_then(Value::as_object);
            let query = scalar(graphql.and_then(|g| g.get("query")));
            let variables = match graphql.and_then(|g| g.get("variables")) {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Null) | None => String::new(),
                Some(other) => serde_json::to_string_pretty(other).unwrap_or_default(),
            };
            Body { kind: BodyType::GraphQl, text: query, variables, ..Body::default() }
        }
        "file" => {
            let src = file_src(body.get("file").and_then(|f| f.get("src")));
            if src.is_empty() {
                warnings.push(format!("{place}: binary file body has no file; attach one after import."));
            } else {
                warnings.push(format!(
                    "{place}: binary file body points at {src} on the exporting machine; \
                     re-attach the file if it is missing here."
                ));
            }
            Body { kind: BodyType::Binary, file: src, ..Body::default() }
        }
        other => {
            warnings.push(format!("{place}: body mode \"{other}\" is not supported; body dropped."));
            Body::none()
        }
    }
}

fn convert_scripts(events: Option<&Value>) -> Scripts {
    let mut scripts = Scripts::default();
    let Some(Value::Array(events)) = events else { return scripts };
    for event in events.iter().filter_map(Value::as_object) {
        let exec = event.get("script").and_then(|s| s.get("exec"));
        let code = match exec {
            Some(Value::Array(lines)) => {
                lines.iter().map(|l| scalar(Some(l))).collect::<Vec<_>>().join("\n")
            }
            other => scalar(other),
        };
        if code.trim().is_empty() {
            continue;
        }
        // Postman doesn't run a disabled script. Kept, but as comments.
        let code = if is_true(event.get("disabled")) {
            let lines: Vec<String> = code.lines().map(|l| format!("// {l}")).collect();
            format!("// Disabled in Postman, so not run:\n{}", lines.join("\n"))
        } else {
            code
        };
        match event.get("listen").and_then(Value::as_str) {
            Some("prerequest") => scripts.pre = code,
            Some("test") => scripts.post = code,
            _ => {}
        }
    }
    scripts
}

fn convert_method(method: Option<&Value>, warnings: &mut Vec<String>, place: &str) -> HttpMethod {
    let raw = scalar(method);
    let raw = if raw.trim().is_empty() { "GET".to_string() } else { raw };
    HttpMethod::parse(&raw).unwrap_or_else(|| {
        warnings.push(format!(
            "{place}: method {} is not supported; imported as GET.",
            raw.trim().to_ascii_uppercase()
        ));
        HttpMethod::Get
    })
}

/// v2.0 allowed headers as one `Name: value` block of text.
fn headers_from_text(text: &str) -> Vec<KeyValue> {
    text.lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            Some(KeyValue::new(name, value.trim()))
        })
        .collect()
}

fn convert_request(item: &Map<String, Value>, seq: i64, warnings: &mut Vec<String>) -> RequestNode {
    let name = scalar(item.get("name")).trim().to_string();
    let name = if name.is_empty() { "Untitled Request".to_string() } else { name };

    // A bare string request is the shorthand form: just a URL, method GET.
    let shorthand;
    let request: &Map<String, Value> = match item.get("request") {
        Some(Value::String(url)) => {
            let mut map = Map::new();
            map.insert("method".into(), Value::String("GET".into()));
            map.insert("url".into(), Value::String(url.clone()));
            shorthand = map;
            &shorthand
        }
        Some(Value::Object(map)) => map,
        _ => {
            shorthand = Map::new();
            &shorthand
        }
    };

    let headers = match request.get("header") {
        Some(Value::String(text)) => headers_from_text(text),
        other => key_values(other),
    };

    let mut docs = description(request.get("description"));
    if docs.is_empty() {
        docs = description(item.get("description"));
    }

    let url = url_to_string(request.get("url"));
    let url = apply_path_variables(url, request.get("url"), warnings, &name);

    RequestNode {
        id: name.clone(),
        method: convert_method(request.get("method"), warnings, &name),
        url,
        params: query_params(request.get("url")),
        headers,
        body: convert_body(request.get("body"), warnings, &name),
        auth: convert_auth(request.get("auth").or_else(|| item.get("auth")), warnings, &name),
        scripts: convert_scripts(item.get("event")),
        asserts: Vec::new(),
        seq,
        docs,
        name,
        ..RequestNode::default()
    }
}

fn convert_items(items: &[Value], warnings: &mut Vec<String>, examples: &mut usize) -> Vec<TreeNode> {
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let item = item.as_object()?;
            let seq = index as i64;

            if let Some(Value::Array(children)) = item.get("item") {
                let name = scalar(item.get("name")).trim().to_string();
                let name = if name.is_empty() { "Untitled Folder".to_string() } else { name };
                return Some(TreeNode::Folder(FolderNode {
                    id: name.clone(),
                    children: convert_items(children, warnings, examples),
                    seq,
                    auth: convert_auth(item.get("auth"), warnings, &name),
                    scripts: convert_scripts(item.get("event")),
                    docs: description(item.get("description")),
                    name,
                    ..FolderNode::default()
                }));
            }

            if let Some(Value::Array(responses)) = item.get("response") {
                *examples += responses.len();
            }
            Some(TreeNode::Request(convert_request(item, seq, warnings)))
        })
        .collect()
}

fn count_requests(nodes: &[TreeNode]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            TreeNode::Request(_) => 1,
            TreeNode::Folder(f) => count_requests(&f.children),
        })
        .sum()
}

fn parse_json(json: &str) -> Result<Value, ImportError> {
    serde_json::from_str(json).map_err(|err| ImportError(format!("Not valid JSON: {err}")))
}

fn has_v2_schema(schema: &str) -> bool {
    schema.contains("v2.0") || schema.contains("v2.1")
}

pub fn import_collection(json: &str) -> Result<ImportResult, ImportError> {
    let parsed = parse_json(json)?;
    let Some(root) = parsed.as_object() else {
        return Err(ImportError("File does not contain a Postman collection.".into()));
    };

    // v1 exports have a top-level `requests` array and no `item`.
    if !root.contains_key("item") && matches!(root.get("requests"), Some(Value::Array(_))) {
        return Err(ImportError(
            "This is a Postman v1 collection. Re-export it from Postman as Collection v2.1.".into(),
        ));
    }

    let Some(Value::Array(items)) = root.get("item") else {
        return Err(ImportError("Collection has no `item` array; is this a Postman export?".into()));
    };

    let mut warnings = Vec::new();
    let info = root.get("info").and_then(Value::as_object);
    let schema = scalar(info.and_then(|i| i.get("schema")));
    if !schema.is_empty() && !has_v2_schema(&schema) {
        warnings.push(format!("Unrecognised schema \"{schema}\"; imported as v2.1 and may be incomplete."));
    }

    let mut examples = 0;
    let children = convert_items(items, &mut warnings, &mut examples);
    if examples > 0 {
        warnings.push(format!("{examples} saved example response(s) were not imported."));
    }

    let mut auth = convert_auth(root.get("auth"), &mut warnings, "collection");
    // A collection-level `inherit` has nothing above it to inherit from.
    if auth.kind == AuthType::Inherit {
        auth = Auth::none();
    }

    let name = scalar(info.and_then(|i| i.get("name"))).trim().to_string();
    let request_count = count_requests(&children);

    let mut collection = Collection {
        name: if name.is_empty() { "Imported Collection".to_string() } else { name },
        children,
        auth,
        variables: key_values(root.get("variable")),
        scripts: convert_scripts(root.get("event")),
        docs: description(info.and_then(|i| i.get("description"))),
        ..Collection::default()
    };

    crate::credentials::protect_collection(&mut collection);
    Ok(ImportResult { collection, warnings, request_count })
}

pub fn import_environment(json: &str) -> Result<Environment, ImportError> {
    let parsed = parse_json(json)?;
    if !matches!(parsed.get("values"), Some(Value::Array(_))) {
            return Err(ImportError(
                "File has no `values` array; is this a Postman environment export?".into(),
            ));
    }

    let name = scalar(parsed.get("name")).trim().to_string();
    let mut values = key_values(parsed.get("values"));
    crate::credentials::mark_variables(&mut values);
    let local = values.iter().any(|v| v.secret);

    Ok(Environment {
        name: if name.is_empty() { "Imported".to_string() } else { name },
        values,
        local,
        ..Environment::default()
    })
}

/// True when the JSON looks like an environment rather than a collection.
pub fn looks_like_environment(json: &str) -> bool {
    match serde_json::from_str::<Value>(json) {
        Ok(Value::Object(root)) => {
            !root.contains_key("item") && matches!(root.get("values"), Some(Value::Array(_)))
        }
        _ => false,
    }
}
