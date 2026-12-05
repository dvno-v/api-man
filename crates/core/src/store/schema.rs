//! Conversion between the in-memory model and the YAML that lands on disk.
//!
//! Pure, so the file format is testable without a filesystem. Key/value blocks
//! accept two shapes:
//!
//! ```yaml
//! headers:                     headers:
//!   Accept: application/json     - name: Accept
//!                                  value: application/json
//!                                  enabled: false
//! ```
//!
//! The map form is written whenever it is lossless (every row enabled, no
//! duplicate names, no secrets, no file fields) because it diffs far better.

use std::path::Path;

use serde_yaml_ng::Value;

use super::yaml::{self, MapBuilder, Node};
use crate::model::{
    ApiKeyPlacement, Auth, AuthType, Body, BodyType, Collection, Environment, FolderNode, HttpMethod, KeyValue,
    RequestNode, Scripts,
};

// ---------------------------------------------------------------------------
// Key/value rows
// ---------------------------------------------------------------------------

/// Accepts both the map form and the list form; always yields rows.
pub fn parse_key_values(input: Option<&Value>) -> Vec<KeyValue> {
    match input {
        Some(Value::Sequence(rows)) => rows
            .iter()
            .filter_map(|row| {
                let name = yaml::get_string(row, "name").or_else(|| yaml::get_string(row, "key"))?;
                if name.is_empty() {
                    return None;
                }
                let flag = |key: &str| matches!(yaml::get(row, key), Some(Value::Bool(true)));
                let explicitly_off = matches!(yaml::get(row, "enabled"), Some(Value::Bool(false)));
                Some(KeyValue {
                    name,
                    value: yaml::get_string(row, "value").unwrap_or_default(),
                    enabled: !explicitly_off && !flag("disabled"),
                    secret: flag("secret"),
                    file: flag("file") || yaml::get_string(row, "type").as_deref() == Some("file"),
                })
            })
            .collect(),
        Some(Value::Mapping(map)) => map
            .iter()
            .filter_map(|(k, v)| {
                let name = yaml::as_string(k)?;
                Some(KeyValue::new(name, yaml::as_string(v).unwrap_or_default()))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Picks the map form when it loses nothing, otherwise the list form.
pub fn serialize_key_values(rows: &[KeyValue]) -> Option<Node> {
    let kept: Vec<&KeyValue> = rows.iter().filter(|r| !r.name.is_empty()).collect();
    if kept.is_empty() {
        return None;
    }

    let mut names: Vec<&str> = kept.iter().map(|r| r.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let lossless = names.len() == kept.len() && kept.iter().all(|r| r.enabled && !r.secret && !r.file);

    if lossless {
        return Some(Node::Map(kept.iter().map(|r| (r.name.clone(), Node::str(&r.value))).collect()));
    }

    Some(Node::Seq(
        kept.iter()
            .map(|r| {
                let mut row = MapBuilder::new().put("name", Node::str(&r.name)).put("value", Node::str(&r.value));
                if r.file {
                    row = row.put("type", Node::str("file"));
                }
                if !r.enabled {
                    row = row.put("enabled", Node::Bool(false));
                }
                if r.secret {
                    row = row.put("secret", Node::Bool(true));
                }
                row.build()
            })
            .collect(),
    ))
}

// ---------------------------------------------------------------------------
// Auth, body, scripts
// ---------------------------------------------------------------------------

/// `fallback` is what an absent `auth:` block means in this kind of file.
pub fn parse_auth(input: Option<&Value>, fallback: AuthType) -> Auth {
    let Some(raw) = input.filter(|v| v.is_mapping()) else {
        return Auth { kind: fallback, ..Auth::default() };
    };
    let text = |key: &str| yaml::get_string(raw, key).unwrap_or_default();
    Auth {
        kind: yaml::get_string(raw, "type").and_then(|t| AuthType::parse(&t)).unwrap_or(AuthType::None),
        token: text("token"),
        username: text("username"),
        password: text("password"),
        key: text("key"),
        value: text("value"),
        placement: match yaml::get_string(raw, "placement").as_deref() {
            Some("query") => Some(ApiKeyPlacement::Query),
            Some("header") => Some(ApiKeyPlacement::Header),
            _ => None,
        },
    }
}

/// `omit` is the auth type that need not be written (the file's default).
fn serialize_auth(auth: &Auth, omit: AuthType) -> Option<Node> {
    if auth.kind == omit {
        return None;
    }
    let mut map = MapBuilder::new()
        .put("type", Node::str(auth.kind.as_str()))
        .put_str("token", &auth.token)
        .put_str("username", &auth.username)
        .put_str("password", &auth.password)
        .put_str("key", &auth.key)
        .put_str("value", &auth.value);
    if let Some(placement) = auth.placement {
        map = map.put(
            "placement",
            Node::str(match placement {
                ApiKeyPlacement::Header => "header",
                ApiKeyPlacement::Query => "query",
            }),
        );
    }
    Some(map.build())
}

pub fn parse_body(input: Option<&Value>) -> Body {
    match input {
        None => Body::none(),
        Some(Value::String(text)) => Body::text(BodyType::Text, text.clone()),
        Some(raw @ Value::Mapping(_)) => Body {
            kind: yaml::get_string(raw, "type").and_then(|t| BodyType::parse(&t)).unwrap_or(BodyType::None),
            text: yaml::get_string(raw, "text").unwrap_or_default(),
            fields: parse_key_values(yaml::get(raw, "fields")),
            variables: yaml::get_string(raw, "variables").unwrap_or_default(),
            file: yaml::get_string(raw, "file").unwrap_or_default(),
        },
        Some(_) => Body::none(),
    }
}

fn serialize_body(body: &Body) -> Option<Node> {
    if body.kind == BodyType::None {
        return None;
    }
    Some(
        MapBuilder::new()
            .put("type", Node::str(body.kind.as_str()))
            .put_str("text", &body.text)
            .put_opt("fields", serialize_key_values(&body.fields))
            .put_str("variables", &body.variables)
            .put_str("file", &body.file)
            .build(),
    )
}

pub fn parse_scripts(input: Option<&Value>) -> Scripts {
    let Some(raw) = input else { return Scripts::default() };
    Scripts {
        pre: yaml::get_string(raw, "pre").unwrap_or_default(),
        post: yaml::get_string(raw, "post").unwrap_or_default(),
    }
}

fn serialize_scripts(scripts: &Scripts) -> Option<Node> {
    let map = MapBuilder::new().put_str("pre", &scripts.pre).put_str("post", &scripts.post);
    if map.is_empty() { None } else { Some(map.build()) }
}

fn parse_asserts(input: Option<&Value>) -> Vec<String> {
    match input {
        Some(Value::Sequence(items)) => {
            items.iter().filter_map(yaml::as_string).filter(|s| !s.trim().is_empty()).collect()
        }
        Some(Value::String(text)) => {
            text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
        }
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// Builds a request from one YAML document. `file_path` sets `id` as well.
pub fn request_from_yaml(text: &str, file_path: &Path, fallback_name: &str) -> Result<RequestNode, String> {
    let raw = yaml::parse(text)?;
    if !raw.is_mapping() && !raw.is_null() {
        return Err("expected a mapping at the top level".into());
    }
    let mut request = RequestNode::new(
        yaml::get_string(&raw, "name").filter(|n| !n.is_empty()).unwrap_or_else(|| fallback_name.to_string()),
        file_path.to_path_buf(),
    );
    request.method =
        yaml::get_string(&raw, "method").and_then(|m| HttpMethod::parse(&m)).unwrap_or(HttpMethod::Get);
    request.url = yaml::get_string(&raw, "url").unwrap_or_default();
    request.params = parse_key_values(yaml::get(&raw, "params").or_else(|| yaml::get(&raw, "query")));
    request.headers = parse_key_values(yaml::get(&raw, "headers"));
    request.body = parse_body(yaml::get(&raw, "body"));
    // A request file with no auth block sends no auth; `inherit` is always written out.
    request.auth = parse_auth(yaml::get(&raw, "auth"), AuthType::None);
    request.scripts = parse_scripts(yaml::get(&raw, "scripts"));
    request.asserts = parse_asserts(yaml::get(&raw, "asserts").or_else(|| yaml::get(&raw, "tests")));
    request.seq = yaml::get_i64(&raw, "seq").unwrap_or(0);
    request.docs = yaml::get_string(&raw, "docs").unwrap_or_default();
    Ok(request)
}

/// Field order here is the on-disk order; keep it stable for clean diffs.
pub fn request_to_yaml(request: &RequestNode) -> String {
    let doc = MapBuilder::new()
        .put("name", Node::str(&request.name))
        .put("seq", Node::Int(request.seq))
        .put("method", Node::str(request.method.as_str()))
        .put("url", Node::str(&request.url))
        .put_opt("params", serialize_key_values(&request.params))
        .put_opt("headers", serialize_key_values(&request.headers))
        .put_opt("body", serialize_body(&request.body))
        .put_opt("auth", serialize_auth(&request.auth, AuthType::None))
        .put_opt("scripts", serialize_scripts(&request.scripts))
        .put_opt(
            "asserts",
            (!request.asserts.is_empty()).then(|| Node::Seq(request.asserts.iter().map(Node::str).collect())),
        )
        .put_str("docs", &request.docs)
        .build();
    yaml::emit(&doc)
}

// ---------------------------------------------------------------------------
// Collection and folder metadata
// ---------------------------------------------------------------------------

/// The parts of a collection stored in `collection.yaml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CollectionMeta {
    pub name: String,
    pub headers: Vec<KeyValue>,
    pub auth: Auth,
    pub variables: Vec<KeyValue>,
    pub scripts: Scripts,
    pub docs: String,
}

impl CollectionMeta {
    pub fn of(collection: &Collection) -> Self {
        CollectionMeta {
            name: collection.name.clone(),
            headers: collection.headers.clone(),
            auth: collection.auth.clone(),
            variables: collection.variables.clone(),
            scripts: collection.scripts.clone(),
            docs: collection.docs.clone(),
        }
    }

    pub fn named(name: impl Into<String>) -> Self {
        CollectionMeta { name: name.into(), ..CollectionMeta::default() }
    }
}

pub fn collection_meta_from_yaml(text: &str, fallback_name: &str) -> Result<CollectionMeta, String> {
    let raw = yaml::parse(text)?;
    Ok(CollectionMeta {
        name: yaml::get_string(&raw, "name").filter(|n| !n.is_empty()).unwrap_or_else(|| fallback_name.to_string()),
        headers: parse_key_values(yaml::get(&raw, "headers")),
        auth: parse_auth(yaml::get(&raw, "auth"), AuthType::None),
        variables: parse_key_values(yaml::get(&raw, "variables").or_else(|| yaml::get(&raw, "vars"))),
        scripts: parse_scripts(yaml::get(&raw, "scripts")),
        docs: yaml::get_string(&raw, "docs").unwrap_or_default(),
    })
}

pub fn collection_meta_to_yaml(meta: &CollectionMeta) -> String {
    let doc = MapBuilder::new()
        .put("name", Node::str(&meta.name))
        .put_opt("variables", serialize_key_values(&meta.variables))
        .put_opt("headers", serialize_key_values(&meta.headers))
        .put_opt("auth", serialize_auth(&meta.auth, AuthType::None))
        .put_opt("scripts", serialize_scripts(&meta.scripts))
        .put_str("docs", &meta.docs)
        .build();
    yaml::emit(&doc)
}

/// The parts of a folder stored in its optional `folder.yaml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderMeta {
    pub name: Option<String>,
    pub seq: i64,
    pub auth: Auth,
    pub scripts: Scripts,
    pub docs: String,
}

impl Default for FolderMeta {
    fn default() -> Self {
        FolderMeta { name: None, seq: 0, auth: Auth::inherit(), scripts: Scripts::default(), docs: String::new() }
    }
}

impl FolderMeta {
    pub fn of(folder: &FolderNode) -> Self {
        FolderMeta {
            name: Some(folder.name.clone()),
            seq: folder.seq,
            auth: folder.auth.clone(),
            scripts: folder.scripts.clone(),
            docs: folder.docs.clone(),
        }
    }

    /// True when a `folder.yaml` adds nothing the directory name does not say.
    pub fn is_redundant(&self, dir_name: &str) -> bool {
        self.name.as_deref().is_none_or(|n| n == dir_name)
            && self.seq == 0
            && self.auth.kind == AuthType::Inherit
            && self.scripts.is_empty()
            && self.docs.is_empty()
    }
}

pub fn folder_meta_from_yaml(text: &str) -> Result<FolderMeta, String> {
    let raw = yaml::parse(text)?;
    Ok(FolderMeta {
        name: yaml::get_string(&raw, "name").filter(|n| !n.is_empty()),
        seq: yaml::get_i64(&raw, "seq").unwrap_or(0),
        // Folders inherit unless they say otherwise.
        auth: parse_auth(yaml::get(&raw, "auth"), AuthType::Inherit),
        scripts: parse_scripts(yaml::get(&raw, "scripts")),
        docs: yaml::get_string(&raw, "docs").unwrap_or_default(),
    })
}

pub fn folder_meta_to_yaml(meta: &FolderMeta) -> String {
    let mut doc = MapBuilder::new();
    if let Some(name) = &meta.name {
        doc = doc.put("name", Node::str(name));
    }
    if meta.seq != 0 {
        doc = doc.put("seq", Node::Int(meta.seq));
    }
    let doc = doc
        .put_opt("auth", serialize_auth(&meta.auth, AuthType::Inherit))
        .put_opt("scripts", serialize_scripts(&meta.scripts))
        .put_str("docs", &meta.docs)
        .build();
    yaml::emit(&doc)
}

// ---------------------------------------------------------------------------
// Environments
// ---------------------------------------------------------------------------

pub fn environment_from_yaml(text: &str, file_path: &Path, fallback_name: &str, local: bool) -> Result<Environment, String> {
    let raw = yaml::parse(text)?;
    // Only a file shaped like an environment is one: other YAML that ends
    // up in the folder (a compose file, notes) must not be loaded, and then
    // rewritten as an environment on the next save.
    match &raw {
        serde_yaml_ng::Value::Null => {}
        serde_yaml_ng::Value::Mapping(map) => {
            for key in map.keys() {
                let key = key.as_str().unwrap_or("");
                if !matches!(key, "name" | "values" | "variables" | "vars") {
                    return Err(format!("not an environment: it has a \u{201c}{key}\u{201d} key"));
                }
            }
        }
        _ => return Err("not an environment: expected a mapping".into()),
    }
    Ok(Environment {
        name: yaml::get_string(&raw, "name").filter(|n| !n.is_empty()).unwrap_or_else(|| fallback_name.to_string()),
        file_path: file_path.to_path_buf(),
        values: parse_key_values(
            yaml::get(&raw, "values").or_else(|| yaml::get(&raw, "variables")).or_else(|| yaml::get(&raw, "vars")),
        ),
        local,
    })
}

pub fn environment_to_yaml(env: &Environment) -> String {
    let doc = MapBuilder::new()
        .put("name", Node::str(&env.name))
        .put_opt("values", serialize_key_values(&env.values))
        .build();
    yaml::emit(&doc)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn sample() -> RequestNode {
        let mut r = RequestNode::new("Get User", PathBuf::from("/c/get-user.yaml"));
        r.method = HttpMethod::Post;
        r.url = "{{baseUrl}}/users/{{id}}".into();
        r.params = vec![KeyValue::new("verbose", "true")];
        r.headers = vec![KeyValue::new("Accept", "application/json")];
        r.body = Body::text(BodyType::Json, "{\"a\": 1}");
        r.auth = Auth::bearer("{{token}}");
        r.scripts = Scripts { pre: String::new(), post: "pm.test(\"ok\", () => {})".into() };
        r.asserts = vec!["res.code === 200".into()];
        r.seq = 3;
        r.docs = "Fetches one user.".into();
        r
    }

    fn val(text: &str) -> Value {
        yaml::parse(text).unwrap()
    }

    #[test]
    fn reads_the_map_form() {
        assert_eq!(
            parse_key_values(Some(&val("Accept: application/json"))),
            vec![KeyValue::new("Accept", "application/json")]
        );
    }

    #[test]
    fn reads_the_list_form_including_disabled_rows() {
        let rows = parse_key_values(Some(&val("- name: A\n  value: '1'\n- name: B\n  value: '2'\n  enabled: false")));
        assert_eq!(rows, vec![KeyValue::new("A", "1"), KeyValue::new("B", "2").disabled()]);
    }

    #[test]
    fn coerces_non_string_scalars() {
        assert_eq!(
            parse_key_values(Some(&val("port: 8080\ndebug: true"))),
            vec![KeyValue::new("port", "8080"), KeyValue::new("debug", "true")]
        );
    }

    #[test]
    fn drops_rows_with_no_name() {
        assert!(parse_key_values(Some(&val("- value: orphan"))).is_empty());
    }

    #[test]
    fn writes_the_compact_form_when_lossless() {
        assert_eq!(
            serialize_key_values(&[KeyValue::new("A", "1")]),
            Some(Node::Map(vec![("A".into(), Node::str("1"))]))
        );
    }

    #[test]
    fn falls_back_to_the_list_form() {
        assert!(matches!(serialize_key_values(&[KeyValue::new("A", "1").disabled()]), Some(Node::Seq(_))));
        assert!(matches!(
            serialize_key_values(&[KeyValue::new("X", "1"), KeyValue::new("X", "2")]),
            Some(Node::Seq(_))
        ));
        let file = KeyValue { file: true, ..KeyValue::new("upload", "./a.png") };
        assert!(matches!(serialize_key_values(&[file]), Some(Node::Seq(_))));
    }

    #[test]
    fn request_round_trips() {
        let r = sample();
        let text = request_to_yaml(&r);
        assert_eq!(request_from_yaml(&text, &r.file_path, "fallback").unwrap(), r);
    }

    #[test]
    fn every_body_type_round_trips() {
        for kind in BodyType::ALL {
            let mut r = sample();
            r.body = Body {
                kind,
                text: "query { a }".into(),
                fields: vec![KeyValue::new("a", "1"), KeyValue { file: true, ..KeyValue::new("f", "x.bin") }],
                variables: "{\"id\": 1}".into(),
                file: "data/blob.bin".into(),
            };
            if kind == BodyType::None {
                r.body = Body::none();
            }
            let back = request_from_yaml(&request_to_yaml(&r), &r.file_path, "x").unwrap();
            assert_eq!(back.body, r.body, "{kind:?}");
        }
    }

    #[test]
    fn every_auth_round_trips() {
        for auth in [
            Auth::inherit(),
            Auth::none(),
            Auth::bearer("t"),
            Auth::basic("u", "p"),
            Auth::api_key("X-Key", "v", ApiKeyPlacement::Query),
        ] {
            let mut r = sample();
            r.auth = auth.clone();
            assert_eq!(request_from_yaml(&request_to_yaml(&r), &r.file_path, "x").unwrap().auth, auth);
        }
    }

    #[test]
    fn omits_empty_sections() {
        let mut r = sample();
        r.params.clear();
        r.headers.clear();
        r.body = Body::none();
        r.auth = Auth::none();
        r.scripts = Scripts::default();
        r.asserts.clear();
        r.docs.clear();
        let text = request_to_yaml(&r);
        for word in ["params", "headers", "body", "auth", "scripts", "asserts", "docs"] {
            assert!(!text.contains(word), "{word} in\n{text}");
        }
    }

    #[test]
    fn defaults_a_file_with_only_a_url() {
        let r = request_from_yaml("url: https://api.test", Path::new("/c/x.yaml"), "x").unwrap();
        assert_eq!(r.method, HttpMethod::Get);
        assert_eq!(r.name, "x");
        assert_eq!(r.url, "https://api.test");
        assert_eq!(r.auth.kind, AuthType::None);
    }

    #[test]
    fn unknown_method_falls_back_to_get() {
        assert_eq!(request_from_yaml("method: TRACE", Path::new("/c/x.yaml"), "x").unwrap().method, HttpMethod::Get);
    }

    #[test]
    fn accepts_asserts_as_a_block_string() {
        let r = request_from_yaml("asserts: |\n  res.code === 200\n  res.code < 300", Path::new("/c/x.yaml"), "x").unwrap();
        assert_eq!(r.asserts, vec!["res.code === 200", "res.code < 300"]);
    }

    #[test]
    fn writes_scripts_as_literal_blocks() {
        let mut r = sample();
        r.scripts.pre = "const a = 1\nconst b = 2".into();
        let text = request_to_yaml(&r);
        assert!(text.contains("pre: |"), "{text}");
        assert!(!text.contains("\\n"));
    }

    #[test]
    fn matches_the_files_the_electron_version_wrote() {
        let text = "name: List Users\nseq: 0\nmethod: GET\nurl: \"{{baseUrl}}/{{apiVersion}}/users\"\nparams:\n  limit: \"2\"\nheaders:\n  Accept: application/json\nauth:\n  type: bearer\n  token: \"{{token}}\"\nasserts:\n  - res.code === 200\n  - res.json().users.length === 2\nscripts:\n  post: |\n    pm.test(\"first user has an id\", function () {\n      pm.expect(pm.response.json().users[0].id).to.be.ok\n    })\n";
        let r = request_from_yaml(text, Path::new("/c/list-users.yaml"), "x").unwrap();
        assert_eq!(r.params, vec![KeyValue::new("limit", "2")]);
        // Re-saving an untouched file must not change a byte (bar key order of `scripts`).
        let again = request_to_yaml(&r);
        let reparsed = request_from_yaml(&again, &r.file_path, "x").unwrap();
        assert_eq!(reparsed, r);
        assert!(again.starts_with("name: List Users\nseq: 0\nmethod: GET\nurl: \"{{baseUrl}}/{{apiVersion}}/users\"\nparams:\n  limit: \"2\"\nheaders:\n  Accept: application/json\nauth:\n  type: bearer\n  token: \"{{token}}\"\n"));
    }

    #[test]
    fn environment_keeps_secret_flags() {
        let env = Environment {
            name: "dev".into(),
            file_path: PathBuf::from("/c/environments/dev.yaml"),
            local: true,
            values: vec![KeyValue::new("baseUrl", "http://localhost"), KeyValue::new("token", "abc").secret()],
        };
        assert_eq!(environment_from_yaml(&environment_to_yaml(&env), &env.file_path, "dev", true).unwrap(), env);
    }

    #[test]
    fn folder_meta_round_trips_and_defaults_to_inherit() {
        let meta = FolderMeta {
            name: Some("Users / Admin".into()),
            seq: 2,
            auth: Auth::bearer("{{adminToken}}"),
            scripts: Scripts { pre: "console.log(1)".into(), post: String::new() },
            docs: "Admin endpoints".into(),
        };
        assert_eq!(folder_meta_from_yaml(&folder_meta_to_yaml(&meta)).unwrap(), meta);
        assert_eq!(folder_meta_from_yaml("name: x").unwrap().auth.kind, AuthType::Inherit);
        assert!(FolderMeta { name: Some("users".into()), ..FolderMeta::default() }.is_redundant("users"));
        assert!(!FolderMeta { name: Some("Users".into()), ..FolderMeta::default() }.is_redundant("users"));
    }

    #[test]
    fn collection_meta_round_trips() {
        let meta = CollectionMeta {
            name: "API".into(),
            headers: vec![KeyValue::new("X-Client", "api-man")],
            auth: Auth::basic("{{user}}", "{{pass}}"),
            variables: vec![KeyValue::new("baseUrl", "https://api.test")],
            scripts: Scripts { pre: String::new(), post: "pm.test('a', () => {})\n".into() },
            docs: "line one\nline two".into(),
        };
        assert_eq!(collection_meta_from_yaml(&collection_meta_to_yaml(&meta), "x").unwrap(), meta);
    }
}
