//! Credential recognition shared by import, persistence, previews and HTTP.
use crate::{Auth, Collection, KeyValue, RequestNode, TreeNode, template};
use std::collections::BTreeSet;

pub const MASK: &str = "[REDACTED]";

pub fn sensitive(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let compact = name.replace(['-', '_', '.'], "");
    matches!(
        compact.as_str(),
        "key" | "auth" | "pwd" | "sid" | "jwt" | "pass" | "bearer" | "session" | "sessionid" | "xkey" | "xauth"
    ) || [
        "authorization",
        "cookie",
        "token",
        "secret",
        "password",
        "passwd",
        "apikey",
        "signature",
        "credential",
        "accesskey",
        "privatekey",
        "sessionid",
    ]
    .iter()
    .any(|part| compact.contains(part))
        || name.ends_with("-key")
}

pub fn mark_variables(vars: &mut [KeyValue]) {
    for row in vars {
        row.secret |= sensitive(&row.name);
    }
}

fn reference(value: &str) -> bool {
    let value = value.trim();
    matches!(template::tokens(value).as_slice(), [t] if t.range == (0..value.len()))
}

pub fn literal(value: &str) -> bool {
    !value.is_empty()
        && !reference(value)
        && !value.split_once(' ').is_some_and(|(scheme, rest)| {
            (scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic")) && reference(rest)
        })
}

fn protect(value: &mut String, hint: &str, vars: &mut Vec<KeyValue>) {
    if !literal(value) {
        return;
    }
    let name = format!("secret_{hint}_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let raw = std::mem::replace(value, format!("{{{{{name}}}}}"));
    vars.push(KeyValue::new(name, raw).secret());
}

pub fn protect_auth(auth: &mut Auth, vars: &mut Vec<KeyValue>) {
    protect(&mut auth.token, "bearer", vars);
    protect(&mut auth.password, "password", vars);
    protect(&mut auth.value, "api_key", vars);
}

pub fn protect_rows(rows: &mut [KeyValue], vars: &mut Vec<KeyValue>) {
    for row in rows {
        if row.secret || sensitive(&row.name) {
            protect(&mut row.value, if row.name.eq_ignore_ascii_case("cookie") { "cookie" } else { "value" }, vars);
        }
    }
}

/// Keep escaping, repeated parameters, fragments and template syntax intact.
pub fn map_url(url: &str, query_key: Option<&str>, mut replace: impl FnMut(&str) -> String) -> String {
    let start = url.find("://").filter(|i| !url[..*i].contains(['?', '#', '/'])).map_or(0, |i| i + 3);
    let end = url[start..].find(['/', '?', '#']).map_or(url.len(), |i| i + start);
    let mut out = url[..end].to_string();
    if let Some(at) = url[start..end].rfind('@') {
        out.replace_range(start..start + at, &replace(&url[start..start + at]));
    }
    let mut tail = &url[end..];
    while let Some(i) = tail.find(['?', '&', '#']) {
        out.push_str(&tail[..=i]);
        tail = &tail[i + 1..];
        // A question mark inside a query value belongs to the value.
        let end = tail.find(['&', '#']).unwrap_or(tail.len());
        let pair = &tail[..end];
        if let Some((key, value)) = pair.split_once('=')
            && {
                let name = crate::http::build::decode_query_part(key);
                sensitive(&name) || query_key == Some(&name)
            }
        {
            out.push_str(key);
            out.push('=');
            out.push_str(&replace(value));
        } else {
            out.push_str(pair);
        }
        tail = &tail[end..];
    }
    out.push_str(tail);
    out
}

/// Replace JSON string values without reformatting the user's body. Keeping
/// the original escape sequences makes interpolation reproduce the input.
pub fn map_json(text: &str, mut replace: impl FnMut(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    let mut sensitive_value = false;
    while let Some(i) = rest.find('"') {
        let before = &rest[..i];
        let mut strings = serde_json::Deserializer::from_str(&rest[i..]).into_iter::<String>();
        let Some(Ok(string)) = strings.next() else { break };
        let end = i + strings.byte_offset();
        let token = &rest[i..end];
        let is_key = rest[end..].trim_start().starts_with(':');
        out.push_str(before);
        if sensitive_value && before.trim() == ":" {
            out.push('"');
            out.push_str(&replace(&token[1..token.len() - 1]));
            out.push('"');
        } else {
            out.push_str(token);
        }
        sensitive_value = is_key && sensitive(&string);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

pub fn protect_request(request: &mut RequestNode, vars: &mut Vec<KeyValue>) {
    protect_auth(&mut request.auth, vars);
    protect_rows(&mut request.headers, vars);
    protect_rows(&mut request.params, vars);
    protect_rows(&mut request.body.fields, vars);
    let mut extract = |value: &str| {
        let mut value = value.to_string();
        protect(&mut value, "value", vars);
        value
    };
    request.url = map_url(&request.url, None, &mut extract);
    for text in [&mut request.body.text, &mut request.body.variables] {
        if text.trim_start().starts_with(['{', '[']) {
            *text = map_json(text, &mut extract);
        }
    }
}

fn auth_names(auth: &Auth, names: &mut BTreeSet<String>) {
    for value in [&auth.value, &auth.token, &auth.password] {
        names.extend(template::referenced_names(value));
    }
}

fn row_names(rows: &[KeyValue], names: &mut BTreeSet<String>) {
    for row in rows.iter().filter(|r| r.secret || sensitive(&r.name)) {
        names.extend(template::referenced_names(&row.value));
    }
}

pub fn request_names(r: &RequestNode, names: &mut BTreeSet<String>) {
    auth_names(&r.auth, names);
    row_names(&r.params, names);
    row_names(&r.headers, names);
    row_names(&r.body.fields, names);
    let mut collect = |raw: &str| {
        names.extend(template::referenced_names(raw));
        String::new()
    };
    if r.url.contains("{{") {
        map_url(&r.url, None, &mut collect);
    }
    for text in [&r.body.text, &r.body.variables] {
        if text.contains("{{") && text.trim_start().starts_with(['{', '[']) {
            map_json(text, &mut collect);
        }
    }
}

/// A Postman variable named e.g. "value1" can still be the password. Infer
/// this from its use even when the source export omitted the secret flag.
pub fn credential_names(collection: &Collection) -> BTreeSet<String> {
    fn walk(nodes: &[TreeNode], names: &mut BTreeSet<String>) {
        for node in nodes {
            match node {
                TreeNode::Folder(f) => {
                    auth_names(&f.auth, names);
                    walk(&f.children, names);
                }
                TreeNode::Request(r) => request_names(r, names),
            }
        }
    }
    let mut names = BTreeSet::new();
    auth_names(&collection.auth, &mut names);
    row_names(&collection.headers, &mut names);
    walk(&collection.children, &mut names);
    names
}

pub fn mark_references(vars: &mut [KeyValue], names: &BTreeSet<String>) {
    mark_variables(vars);
    for v in vars {
        v.secret |= names.contains(&v.name);
    }
}

pub fn protect_collection(collection: &mut Collection) {
    fn walk(nodes: &mut [TreeNode], vars: &mut Vec<KeyValue>) {
        for node in nodes {
            match node {
                TreeNode::Request(r) => protect_request(r, vars),
                TreeNode::Folder(f) => {
                    protect_auth(&mut f.auth, vars);
                    walk(&mut f.children, vars);
                }
            }
        }
    }
    let names = credential_names(collection);
    let vars = &mut collection.variables;
    mark_references(vars, &names);
    protect_auth(&mut collection.auth, vars);
    protect_rows(&mut collection.headers, vars);
    walk(&mut collection.children, vars);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{codegen, http, postman, rows_to_map, store};

    #[test]
    fn export_protects_references_in_json_and_urls() {
        let r = RequestNode {
            url: "https://api.test/path?api_key={{one}}&token=dummy?other".into(),
            body: crate::Body::text(crate::BodyType::Json, r#"{"password":"{{two}}"}"#),
            ..Default::default()
        };
        let c = Collection {
            variables: vec![KeyValue::new("one", "dummy-one"), KeyValue::new("two", "dummy-two")],
            children: vec![TreeNode::Request(r)],
            ..Default::default()
        };
        let export = postman::export_collection(&c);
        assert!(!export.contains("dummy") && !export.contains("?other"), "{export}");
    }

    #[test]
    fn standalone_snippets_hide_uploads_and_custom_secret_fields() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("photo"), b"dummy-upload\xff").unwrap();
        let c = Collection {
            root_dir: dir.path().into(),
            variables: vec![KeyValue::new("private", "dummy-value").secret()],
            ..Default::default()
        };
        let file = KeyValue { file: true, ..KeyValue::new("photo", "photo") };
        for body in [
            crate::Body::fields(crate::BodyType::Form, vec![file, KeyValue::new("password", "dummy-password")]),
            crate::Body::text(crate::BodyType::Text, "value={{private}}"),
        ] {
            let r = RequestNode {
                url: "https://api.test/{{private}}".into(),
                headers: vec![KeyValue::new("Custom", "{{private}}")],
                body,
                ..Default::default()
            };
            let sent = http::build_request(&r, &c, &rows_to_map(&c.variables), &Default::default()).unwrap();
            assert!(sent.body_text().unwrap().contains("dummy-"));
            for lang in codegen::SnippetLang::ALL {
                let snippet = codegen::snippet(lang, &sent);
                assert!(!snippet.contains("dummy-"), "{snippet}");
            }
        }
    }

    #[test]
    fn curl_to_disk_to_wire_and_export() {
        let dir = tempfile::tempdir().unwrap();
        store::init_collection(dir.path(), "Sample").unwrap();
        let mut r = codegen::parse_curl(r#"curl 'https://service.test/login?api_key=query-sample&n=2' -H 'AUTHORIZATION: Bearer bearer-sample' -b 'sid=cookie-sample' -H 'X-Api-Key: header-sample' --json '{"password":"body-sample","name":"Ada"}'"#).unwrap();
        r.set_path(dir.path().join("login.yaml"));
        r.name = "Login".into();
        store::save_request(&r).unwrap();
        let c = store::load_collection(dir.path()).unwrap();
        let export = postman::export_collection(&c);
        assert_eq!(c.variables.len(), 5);
        assert!(c.variables.iter().all(|v| v.secret));
        let files = ["collection.yaml", "collection.local.yaml", "login.yaml"]
            .map(|f| std::fs::read_to_string(dir.path().join(f)).unwrap());
        for text in files.iter().chain([&export]) {
            assert!(!text.contains("-sample"), "{text}");
        }
        let sent = http::build_request(c.requests()[0], &c, &rows_to_map(&c.variables), &Default::default()).unwrap();
        assert_eq!(sent.header("authorization"), Some("Bearer bearer-sample"));
        assert_eq!(sent.header("cookie"), Some("sid=cookie-sample"));
        assert_eq!(sent.header("x-api-key"), Some("header-sample"));
        assert_eq!(sent.url, "https://service.test/login?api_key=query-sample&n=2");
        assert_eq!(sent.body_text().unwrap(), r#"{"password":"body-sample","name":"Ada"}"#);
        for lang in codegen::SnippetLang::ALL {
            let code = codegen::snippet(lang, &sent);
            assert!(!code.contains("-sample"), "{code}");
            assert!(code.contains("Ada"));
        }
    }

    #[test]
    fn protects_userinfo_and_escaped_json_without_rewriting_templates() {
        let mut r = RequestNode {
            url: "https://bob:dummy@example.test/?%74oken=demo&limit=1".into(),
            headers: vec![KeyValue::new("Authorization", "Bearer {{existing}}")],
            body: crate::Body::text(crate::BodyType::Json, r#"{ "nested": [{"password": "a\"b"}] }"#),
            ..Default::default()
        };
        let original = r.clone();
        let mut vars = Vec::new();
        protect_request(&mut r, &mut vars);
        protect_request(&mut r, &mut vars);
        assert_eq!(vars.len(), 3);
        assert_eq!(original.headers, r.headers);
        let vars = rows_to_map(&vars);
        assert_eq!(template::interpolate(&r.url, &vars), original.url);
        assert_eq!(template::interpolate(&r.body.text, &vars), original.body.text);
    }

    #[test]
    fn export_protects_legacy_collection_and_nested_auth_without_mutating_source() {
        let mut c = Collection {
            auth: Auth::bearer("old-bearer"),
            headers: vec![KeyValue::new("Cookie", "old-cookie")],
            variables: vec![KeyValue::new("apiKey", "old-key")],
            ..Default::default()
        };
        c.children.push(TreeNode::Folder(crate::FolderNode {
            auth: Auth::basic("alice", "old-password"),
            children: vec![TreeNode::Request(RequestNode {
                auth: Auth::api_key("custom", "old-custom", crate::ApiKeyPlacement::Query),
                params: vec![KeyValue::new("session", "old-session").disabled()],
                ..Default::default()
            })],
            ..Default::default()
        }));
        let export = postman::export_collection(&c);
        assert!(!export.contains("old-"), "{export}");
        assert_eq!(c.auth.token, "old-bearer");
        let imported = postman::import_collection(&export).unwrap();
        assert_eq!(imported.collection.variables.len(), 6);
        assert!(imported.collection.variables.iter().all(|v| v.secret && v.value.is_empty()));
    }
}
