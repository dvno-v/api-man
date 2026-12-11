//! Writes our model back out as a Postman Collection v2.1 export.
//!
//! The output is what Postman's own importer accepts, so a collection can make
//! the round trip for teammates who have not switched over yet.

use serde_json::{json, Map, Value};

use crate::http::build::encode_query_part;

use crate::model::{
    ApiKeyPlacement, Auth, AuthType, Body, BodyType, Collection, Environment, FolderNode,
    KeyValue, RequestNode, Scripts, TreeNode,
};

const SCHEMA: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

fn object(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn key_value(row: &KeyValue) -> Value {
    let mut out = Map::new();
    out.insert("key".into(), Value::String(row.name.clone()));
    out.insert("value".into(), Value::String(row.value.clone()));
    if row.secret { out.insert("type".into(), Value::String("secret".into())); }
    if !row.enabled {
        out.insert("disabled".into(), Value::Bool(true));
    }
    Value::Object(out)
}

fn key_values(rows: &[KeyValue]) -> Vec<Value> {
    rows.iter().filter(|row| !row.name.is_empty()).map(key_value).collect()
}

fn form_data(rows: &[KeyValue]) -> Vec<Value> {
    rows.iter()
        .filter(|row| !row.name.is_empty())
        .map(|row| {
            let mut out = Map::new();
            out.insert("key".into(), Value::String(row.name.clone()));
            if row.file {
                out.insert("type".into(), Value::String("file".into()));
                out.insert("src".into(), Value::String(row.value.clone()));
            } else {
                out.insert("value".into(), Value::String(row.value.clone()));
                out.insert("type".into(), Value::String("text".into()));
            }
            if !row.enabled {
                out.insert("disabled".into(), Value::Bool(true));
            }
            Value::Object(out)
        })
        .collect()
}

fn pair(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": value })
}

/// `None` for inherit: that is Postman's default when the key is absent entirely.
fn export_auth(auth: &Auth) -> Option<Value> {
    match auth.kind {
        AuthType::Bearer => Some(json!({ "type": "bearer", "bearer": [pair("token", &auth.token)] })),
        AuthType::Basic => Some(json!({
            "type": "basic",
            "basic": [pair("username", &auth.username), pair("password", &auth.password)]
        })),
        AuthType::ApiKey => {
            let placement = match auth.placement.unwrap_or_default() {
                ApiKeyPlacement::Header => "header",
                ApiKeyPlacement::Query => "query",
            };
            Some(json!({
                "type": "apikey",
                "apikey": [pair("key", &auth.key), pair("value", &auth.value), pair("in", placement)]
            }))
        }
        AuthType::None => Some(json!({ "type": "noauth" })),
        AuthType::Inherit => None,
    }
}

fn export_body(body: &Body) -> Option<Value> {
    match body.kind {
        BodyType::Json | BodyType::Xml | BodyType::Text => {
            if body.text.is_empty() {
                return None;
            }
            let language = match body.kind {
                BodyType::Json => "json",
                BodyType::Xml => "xml",
                _ => "text",
            };
            Some(json!({ "mode": "raw", "raw": body.text, "options": { "raw": { "language": language } } }))
        }
        BodyType::UrlEncoded => Some(object(vec![
            ("mode", Value::String("urlencoded".into())),
            ("urlencoded", Value::Array(key_values(&body.fields))),
        ])),
        BodyType::Form => Some(object(vec![
            ("mode", Value::String("formdata".into())),
            ("formdata", Value::Array(form_data(&body.fields))),
        ])),
        BodyType::GraphQl => {
            if body.text.is_empty() && body.variables.is_empty() {
                return None;
            }
            Some(json!({ "mode": "graphql", "graphql": { "query": body.text, "variables": body.variables } }))
        }
        BodyType::Binary => Some(json!({ "mode": "file", "file": { "src": body.file } })),
        BodyType::None => None,
    }
}

fn script_event(listen: &str, code: &str) -> Value {
    json!({
        "listen": listen,
        "script": {
            "type": "text/javascript",
            "exec": code.split('\n').collect::<Vec<_>>()
        }
    })
}

fn export_scripts(scripts: &Scripts) -> Option<Value> {
    let mut events = Vec::new();
    if !scripts.pre.trim().is_empty() {
        events.push(script_event("prerequest", &scripts.pre));
    }
    if !scripts.post.trim().is_empty() {
        events.push(script_event("test", &scripts.post));
    }
    if events.is_empty() { None } else { Some(Value::Array(events)) }
}

/// Declarative asserts have no Postman equivalent, so they become a test
/// script. Postman has no `res`, so each test defines it, and keeps the
/// rule that an expression with no value passes unless it throws.
fn asserts_as_script(request: &RequestNode) -> String {
    let tests: Vec<String> = request
        .asserts
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .map(|expression| {
            let name = serde_json::to_string(expression).unwrap_or_default();
            // A line comment would swallow the closing parenthesis.
            let end = if expression.contains("//") { "\n    " } else { "" };
            format!(
                "pm.test({name}, function () {{\n    const res = pm.response;\n    const value = ({expression}{end});\n    if (value !== undefined) pm.expect(value).to.be.ok;\n}});"
            )
        })
        .collect();
    if tests.is_empty() {
        return String::new();
    }
    format!("// api-man asserts: each passes when truthy, or when it has no value and doesn't throw.\n{}", tests.join("\n"))
}

/// `raw` carries the whole URL so `{{var}}` tokens stay readable in Postman.
fn export_url(request: &RequestNode) -> Value {
    let query = request
        .params
        .iter()
        .filter(|p| p.enabled && !p.name.is_empty())
        .map(|p| format!("{}={}", encode_query_part(&p.name, true), encode_query_part(&p.value, false)))
        .collect::<Vec<_>>()
        .join("&");

    let mut out = Map::new();
    let raw = if query.is_empty() { request.url.clone() } else { format!("{}?{query}", request.url) };
    out.insert("raw".into(), Value::String(raw));
    // Postman's rows hold the text as it appears in the URL.
    let encoded: Vec<KeyValue> = request
        .params
        .iter()
        .map(|p| KeyValue { name: encode_query_part(&p.name, true), value: encode_query_part(&p.value, false), ..p.clone() })
        .collect();
    let rows = key_values(&encoded);
    if !rows.is_empty() {
        out.insert("query".into(), Value::Array(rows));
    }
    Value::Object(out)
}

fn export_request(request: &RequestNode) -> Value {
    let mut scripts = request.scripts.clone();
    let assert_script = asserts_as_script(request);
    if !assert_script.is_empty() {
        scripts.post = if scripts.post.is_empty() {
            assert_script
        } else {
            format!("{}\n\n{assert_script}", scripts.post)
        };
    }

    let mut inner = Map::new();
    inner.insert("method".into(), Value::String(request.method.as_str().into()));
    inner.insert("header".into(), Value::Array(key_values(&request.headers)));
    inner.insert("url".into(), export_url(request));
    if let Some(body) = export_body(&request.body) {
        inner.insert("body".into(), body);
    }
    if let Some(auth) = export_auth(&request.auth) {
        inner.insert("auth".into(), auth);
    }
    if !request.docs.is_empty() {
        inner.insert("description".into(), Value::String(request.docs.clone()));
    }

    let mut item = Map::new();
    item.insert("name".into(), Value::String(request.name.clone()));
    item.insert("request".into(), Value::Object(inner));
    if let Some(event) = export_scripts(&scripts) {
        item.insert("event".into(), event);
    }
    Value::Object(item)
}

fn export_folder(folder: &FolderNode) -> Value {
    let mut item = Map::new();
    item.insert("name".into(), Value::String(folder.name.clone()));
    item.insert("item".into(), Value::Array(export_nodes(&folder.children)));
    if !folder.docs.is_empty() {
        item.insert("description".into(), Value::String(folder.docs.clone()));
    }
    if let Some(auth) = export_auth(&folder.auth) {
        item.insert("auth".into(), auth);
    }
    if let Some(event) = export_scripts(&folder.scripts) {
        item.insert("event".into(), event);
    }
    Value::Object(item)
}

fn export_nodes(nodes: &[TreeNode]) -> Vec<Value> {
    nodes
        .iter()
        .map(|node| match node {
            TreeNode::Folder(folder) => export_folder(folder),
            TreeNode::Request(request) => export_request(request),
        })
        .collect()
}

/// Collection-level headers have no v2.1 equivalent, so they are folded into
/// every request on the way out. The request's own header wins on a name clash.
fn prepend_headers(items: &mut [Value], shared: &[Value]) {
    for item in items {
        if let Some(Value::Array(children)) = item.get_mut("item") {
            prepend_headers(children, shared);
            continue;
        }
        let Some(Value::Object(request)) = item.get_mut("request") else { continue };

        let existing = match request.get("header") {
            Some(Value::Array(rows)) => rows.clone(),
            _ => Vec::new(),
        };
        let taken: Vec<String> = existing
            .iter()
            .filter_map(|h| h.get("key").and_then(Value::as_str))
            .map(str::to_ascii_lowercase)
            .collect();

        let mut merged: Vec<Value> = shared
            .iter()
            .filter(|h| {
                let key = h.get("key").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                !taken.contains(&key)
            })
            .cloned()
            .collect();
        merged.extend(existing);
        request.insert("header".into(), Value::Array(merged));
    }
}

fn pretty(doc: &Value) -> String {
    let mut text = serde_json::to_string_pretty(doc).unwrap_or_default();
    text.push('\n');
    text
}

pub fn export_collection(collection: &Collection) -> String {
    let mut collection = collection.clone();
    crate::credentials::protect_collection(&mut collection);
    let mut items = export_nodes(&collection.children);

    let shared: Vec<KeyValue> = collection
        .headers
        .iter()
        .filter(|h| h.enabled && !h.name.is_empty())
        .cloned()
        .collect();
    if !shared.is_empty() {
        prepend_headers(&mut items, &key_values(&shared));
    }

    let mut info = Map::new();
    info.insert("_postman_id".into(), Value::String(uuid::Uuid::new_v4().to_string()));
    info.insert("name".into(), Value::String(collection.name.clone()));
    info.insert("schema".into(), Value::String(SCHEMA.into()));
    if !collection.docs.is_empty() {
        info.insert("description".into(), Value::String(collection.docs.clone()));
    }

    let mut doc = Map::new();
    doc.insert("info".into(), Value::Object(info));
    doc.insert("item".into(), Value::Array(items));
    // Secret values stay home, as with environments.
    let blanked: Vec<KeyValue> = collection
        .variables
        .iter()
        .map(|v| if v.secret { KeyValue { value: String::new(), ..v.clone() } } else { v.clone() })
        .collect();
    let variables = key_values(&blanked);
    if !variables.is_empty() {
        doc.insert("variable".into(), Value::Array(variables));
    }
    if let Some(auth) = export_auth(&collection.auth) {
        doc.insert("auth".into(), auth);
    }
    if let Some(event) = export_scripts(&collection.scripts) {
        doc.insert("event".into(), event);
    }

    pretty(&Value::Object(doc))
}

/// Secret values are left blank: an export is a file to hand to someone,
/// and the secrets were kept out of the shared files for a reason.
pub fn export_environment(env: &Environment) -> String {
    let mut env = env.clone();
    crate::credentials::mark_variables(&mut env.values);
    let values: Vec<Value> = env
        .values
        .iter()
        .map(|value| {
            json!({
                "key": value.name,
                "value": if value.secret { "" } else { value.value.as_str() },
                "enabled": value.enabled,
                "type": if value.secret { "secret" } else { "default" }
            })
        })
        .collect();

    let doc = object(vec![
        ("id", Value::String(uuid::Uuid::new_v4().to_string())),
        ("name", Value::String(env.name.clone())),
        ("values", Value::Array(values)),
        ("_postman_variable_scope", Value::String("environment".into())),
    ]);
    pretty(&doc)
}
