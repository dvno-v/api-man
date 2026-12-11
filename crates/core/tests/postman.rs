use apiman_core::postman::{
    export_collection, export_environment, import_collection, import_environment, looks_like_environment,
};
use apiman_core::{
    ApiKeyPlacement, Auth, AuthType, BodyType, Environment, FolderNode, HttpMethod, KeyValue, RequestNode, TreeNode,
};
use serde_json::{json, Value};

/// A collection shaped like a real Postman export, exercising the awkward parts.
fn postman_export() -> String {
    json!({
        "info": {
            "_postman_id": "1234",
            "name": "Sample API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "auth": { "type": "bearer", "bearer": [{ "key": "token", "value": "{{authToken}}" }] },
        "event": [{ "listen": "prerequest", "script": { "exec": ["console.log(\"start\")"] } }],
        "variable": [{ "key": "baseUrl", "value": "https://api.sample.test" }],
        "item": [
            {
                "name": "Auth",
                "item": [
                    {
                        "name": "Login",
                        "event": [{
                            "listen": "test",
                            "script": {
                                "exec": ["pm.test(\"got a token\", function () {", "  pm.response.to.have.status(200);", "});"]
                            }
                        }],
                        "request": {
                            "method": "POST",
                            "header": [{ "key": "Content-Type", "value": "application/json" }],
                            "body": {
                                "mode": "raw",
                                "raw": "{\n  \"user\": \"{{user}}\"\n}",
                                "options": { "raw": { "language": "json" } }
                            },
                            "url": {
                                "raw": "{{baseUrl}}/login?debug=true",
                                "host": ["{{baseUrl}}"],
                                "path": ["login"],
                                "query": [
                                    { "key": "debug", "value": "true" },
                                    { "key": "trace", "value": "1", "disabled": true }
                                ]
                            },
                            "description": "Exchanges credentials for a token."
                        }
                    }
                ]
            },
            {
                "name": "Get User",
                "request": {
                    "method": "GET",
                    "header": [],
                    "auth": {
                        "type": "apikey",
                        "apikey": [
                            { "key": "key", "value": "X-Key" },
                            { "key": "value", "value": "k" },
                            { "key": "in", "value": "header" }
                        ]
                    },
                    "url": { "raw": "{{baseUrl}}/users/1", "host": ["{{baseUrl}}"], "path": ["users", "1"] }
                }
            },
            {
                "name": "Upload",
                "request": {
                    "method": "POST",
                    "url": "{{baseUrl}}/upload",
                    "body": { "mode": "formdata", "formdata": [{ "key": "file", "type": "file", "src": "/tmp/x.png" }] }
                }
            }
        ]
    })
    .to_string()
}

fn folder(node: &TreeNode) -> &FolderNode {
    match node {
        TreeNode::Folder(f) => f,
        TreeNode::Request(r) => panic!("expected a folder, got request {}", r.name),
    }
}

fn request(node: &TreeNode) -> &RequestNode {
    match node {
        TreeNode::Request(r) => r,
        TreeNode::Folder(f) => panic!("expected a request, got folder {}", f.name),
    }
}

fn request_mut(node: &mut TreeNode) -> &mut RequestNode {
    match node {
        TreeNode::Request(r) => r,
        TreeNode::Folder(f) => panic!("expected a request, got folder {}", f.name),
    }
}

mod import {
    use super::*;

    #[test]
    fn reads_the_collection_name_and_variables() {
        let result = import_collection(&postman_export()).unwrap();
        assert_eq!(result.collection.name, "Sample API");
        assert_eq!(result.collection.variables[0], KeyValue::new("baseUrl", "https://api.sample.test"));
        assert!(result.collection.variables[1].secret);
    }

    #[test]
    fn counts_every_request_across_nested_folders() {
        assert_eq!(import_collection(&postman_export()).unwrap().request_count, 3);
    }

    #[test]
    fn preserves_folder_nesting() {
        let result = import_collection(&postman_export()).unwrap();
        let auth = folder(&result.collection.children[0]);
        assert_eq!(auth.name, "Auth");
        assert_eq!(auth.children.len(), 1);
        assert_eq!(auth.auth.kind, AuthType::Inherit);
    }

    #[test]
    fn keeps_variables_in_the_url_untouched() {
        let result = import_collection(&postman_export()).unwrap();
        let login = request(&folder(&result.collection.children[0]).children[0]);
        assert_eq!(login.url, "{{baseUrl}}/login");
    }

    #[test]
    fn splits_query_params_out_of_the_url_keeping_disabled_state() {
        let result = import_collection(&postman_export()).unwrap();
        let login = request(&folder(&result.collection.children[0]).children[0]);
        assert_eq!(login.params, vec![KeyValue::new("debug", "true"), KeyValue::new("trace", "1").disabled()]);
    }

    #[test]
    fn maps_a_raw_json_body_to_the_json_type() {
        let result = import_collection(&postman_export()).unwrap();
        let login = request(&folder(&result.collection.children[0]).children[0]);
        assert_eq!(login.body.kind, BodyType::Json);
        assert!(login.body.text.contains("\"user\": \"{{user}}\""));
    }

    #[test]
    fn joins_multi_line_scripts_back_into_source() {
        let result = import_collection(&postman_export()).unwrap();
        let login = request(&folder(&result.collection.children[0]).children[0]);
        assert_eq!(login.scripts.post, "pm.test(\"got a token\", function () {\n  pm.response.to.have.status(200);\n});");
        assert_eq!(result.collection.scripts.pre, "console.log(\"start\")");
    }

    #[test]
    fn converts_collection_level_bearer_auth() {
        let result = import_collection(&postman_export()).unwrap();
        assert_eq!(result.collection.auth, Auth::bearer("{{authToken}}"));
    }

    #[test]
    fn converts_request_level_api_key_auth() {
        let result = import_collection(&postman_export()).unwrap();
        let get_user = request(&result.collection.children[1]);
        let var = &result.collection.variables[1];
        assert!(var.secret);
        assert_eq!(var.value, "k");
        assert_eq!(get_user.auth, Auth::api_key("X-Key", format!("{{{{{}}}}}", var.name), ApiKeyPlacement::Header));
    }

    #[test]
    fn leaves_a_request_with_no_auth_block_inheriting() {
        let result = import_collection(&postman_export()).unwrap();
        let login = request(&folder(&result.collection.children[0]).children[0]);
        assert_eq!(login.auth.kind, AuthType::Inherit);
    }

    #[test]
    fn carries_the_description_across_as_docs() {
        let result = import_collection(&postman_export()).unwrap();
        let login = request(&folder(&result.collection.children[0]).children[0]);
        assert_eq!(login.docs, "Exchanges credentials for a token.");
    }

    #[test]
    fn keeps_file_upload_fields_and_warns_about_their_paths() {
        let result = import_collection(&postman_export()).unwrap();
        assert_eq!(result.warnings.iter().filter(|w| w.contains("file upload")).count(), 1);
        let upload = request(&result.collection.children[2]);
        assert_eq!(upload.body.kind, BodyType::Form);
        assert_eq!(upload.body.fields, vec![KeyValue { file: true, ..KeyValue::new("file", "/tmp/x.png") }]);
    }

    #[test]
    fn rebuilds_a_url_given_only_exploded_parts() {
        let json = json!({
            "info": { "name": "X", "schema": "v2.1.0" },
            "item": [{ "name": "R", "request": { "method": "GET", "url": { "protocol": "https", "host": ["api", "test"], "path": ["a", "b"] } } }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        assert_eq!(request(&result.collection.children[0]).url, "https://api.test/a/b");
    }

    #[test]
    fn accepts_the_string_shorthand_for_a_request() {
        let json = json!({ "info": { "name": "X" }, "item": [{ "name": "R", "request": "https://api.test" }] });
        let result = import_collection(&json.to_string()).unwrap();
        let r = request(&result.collection.children[0]);
        assert_eq!(r.url, "https://api.test");
        assert_eq!(r.method, HttpMethod::Get);
    }

    #[test]
    fn names_a_v1_collection_as_the_problem() {
        let err = import_collection(&json!({ "id": "x", "requests": [] }).to_string()).unwrap_err();
        assert!(err.to_string().contains("v1 collection"), "{err}");
    }

    #[test]
    fn rejects_json_that_is_not_a_collection() {
        assert!(import_collection("{\"hello\": true}").is_err());
        assert!(import_collection("[1, 2]").is_err());
    }

    #[test]
    fn rejects_malformed_json() {
        let err = import_collection("{oops").unwrap_err();
        assert!(err.to_string().contains("valid JSON"), "{err}");
    }

    #[test]
    fn warns_about_an_unrecognised_schema() {
        let json = json!({ "info": { "name": "X", "schema": "https://example.com/v9.0.0/collection.json" }, "item": [] });
        let result = import_collection(&json.to_string()).unwrap();
        assert!(result.warnings.iter().any(|w| w.contains("Unrecognised schema")));
    }

    #[test]
    fn extracts_inline_query_params_exactly_once() {
        let json = json!({
            "info": { "name": "X", "schema": "v2.0.0" },
            "item": [{ "name": "R", "request": { "method": "GET", "url": "https://api.test/get?source=abc&page=2" } }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        let r = request(&result.collection.children[0]);
        // The query must not survive in both places, or it is sent twice.
        assert_eq!(r.url, "https://api.test/get");
        assert_eq!(r.params, vec![KeyValue::new("source", "abc"), KeyValue::new("page", "2")]);
        assert!(result.warnings.is_empty());
    }

    /// Postman keeps the URL's text; we keep what the server reads, since the
    /// builder encodes on send. Kept encoded, `a%20b` went out as `a%2520b`.
    #[test]
    fn decodes_query_params_from_raw_urls_and_query_rows() {
        let json = json!({
            "info": { "name": "X", "schema": "v2.1.0" },
            "item": [
                { "name": "Raw", "request": { "method": "GET", "url": "https://api.test/s?q=a%20b&sum=1%2B1&sp=a+b&id={{id}}" } },
                { "name": "Rows", "request": { "method": "GET", "url": {
                    "raw": "https://api.test/s?q=hello%20world&off=50%25",
                    "query": [{ "key": "q", "value": "hello%20world" }, { "key": "off", "value": "50%25", "disabled": true }]
                } } }
            ]
        });
        let result = import_collection(&json.to_string()).unwrap();
        let raw = request(&result.collection.children[0]);
        assert_eq!(
            raw.params,
            vec![KeyValue::new("q", "a b"), KeyValue::new("sum", "1+1"), KeyValue::new("sp", "a b"), KeyValue::new("id", "{{id}}")]
        );
        let rows = request(&result.collection.children[1]);
        assert_eq!(rows.params, vec![KeyValue::new("q", "hello world"), KeyValue::new("off", "50%").disabled()]);
    }

    #[test]
    fn reads_v2_0_object_style_auth() {
        let json = json!({
            "info": { "name": "X" },
            "item": [{ "name": "R", "request": {
                "url": "https://api.test",
                "auth": { "type": "basic", "basic": { "username": "u", "password": "p" } }
            } }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        let var = &result.collection.variables[0];
        assert!(var.secret);
        assert_eq!(var.value, "p");
        assert_eq!(request(&result.collection.children[0]).auth, Auth::basic("u", format!("{{{{{}}}}}", var.name)));
    }

    #[test]
    fn warns_about_unsupported_auth_and_methods() {
        let json = json!({
            "info": { "name": "X" },
            "item": [{ "name": "R", "request": {
                "method": "PROPFIND",
                "url": "https://api.test",
                "auth": { "type": "oauth2", "oauth2": [] }
            } }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        let r = request(&result.collection.children[0]);
        assert_eq!(r.method, HttpMethod::Get);
        assert_eq!(r.auth.kind, AuthType::None);
        assert!(result.warnings.iter().any(|w| w.contains("oauth2")));
        assert!(result.warnings.iter().any(|w| w.contains("PROPFIND")));
    }

    #[test]
    fn reads_folder_auth_scripts_and_docs() {
        let json = json!({
            "info": { "name": "X", "description": "The whole API." },
            "item": [{
                "name": "Admin",
                "description": { "content": "Admin-only endpoints." },
                "auth": { "type": "basic", "basic": [{ "key": "username", "value": "root" }, { "key": "password", "value": "{{rootPass}}" }] },
                "event": [
                    { "listen": "prerequest", "script": { "exec": ["pm.variables.set('admin', '1')"] } },
                    { "listen": "test", "script": { "exec": "pm.test('ok', () => pm.response.to.be.ok)" } }
                ],
                "item": [{ "name": "Stats", "request": { "url": "{{baseUrl}}/stats" } }]
            }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        let admin = folder(&result.collection.children[0]);
        assert_eq!(admin.auth, Auth::basic("root", "{{rootPass}}"));
        assert_eq!(admin.scripts.pre, "pm.variables.set('admin', '1')");
        assert_eq!(admin.scripts.post, "pm.test('ok', () => pm.response.to.be.ok)");
        assert_eq!(admin.docs, "Admin-only endpoints.");
        assert_eq!(result.collection.docs, "The whole API.");
    }

    #[test]
    fn reads_graphql_and_binary_bodies() {
        let json = json!({
            "info": { "name": "X" },
            "item": [
                { "name": "Query", "request": { "method": "POST", "url": "https://api.test/graphql", "body": {
                    "mode": "graphql",
                    "graphql": { "query": "query { me { id } }", "variables": "{\"a\": 1}" }
                } } },
                { "name": "Put file", "request": { "method": "PUT", "url": "https://api.test/blob", "body": {
                    "mode": "file", "file": { "src": "/home/me/photo.jpg" }
                } } }
            ]
        });
        let result = import_collection(&json.to_string()).unwrap();

        let query = request(&result.collection.children[0]);
        assert_eq!(query.body.kind, BodyType::GraphQl);
        assert_eq!(query.body.text, "query { me { id } }");
        assert_eq!(query.body.variables, "{\"a\": 1}");

        let put = request(&result.collection.children[1]);
        assert_eq!(put.body.kind, BodyType::Binary);
        assert_eq!(put.body.file, "/home/me/photo.jpg");
        assert!(result.warnings.iter().any(|w| w.contains("Put file") && w.contains("photo.jpg")));
    }

    #[test]
    fn fills_path_variables_that_have_values() {
        let json = json!({
            "info": { "name": "X" },
            "item": [{ "name": "R", "request": { "url": {
                "raw": "{{baseUrl}}/users/:id/posts/:postId",
                "host": ["{{baseUrl}}"],
                "path": ["users", ":id", "posts", ":postId"],
                "variable": [{ "key": "id", "value": "{{userId}}" }, { "key": "postId", "value": "" }]
            } } }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        assert_eq!(request(&result.collection.children[0]).url, "{{baseUrl}}/users/{{userId}}/posts/:postId");
        assert!(result.warnings.iter().any(|w| w.contains(":postId")));
    }

    #[test]
    fn parses_a_raw_header_block() {
        let json = json!({
            "info": { "name": "X" },
            "item": [{ "name": "R", "request": { "url": "https://api.test", "header": "Accept: application/json\nX-Id: 7\n" } }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        assert_eq!(
            request(&result.collection.children[0]).headers,
            vec![KeyValue::new("Accept", "application/json"), KeyValue::new("X-Id", "7")]
        );
    }

    #[test]
    fn reports_saved_examples_it_cannot_keep() {
        let json = json!({
            "info": { "name": "X" },
            "item": [{ "name": "R", "request": "https://api.test", "response": [{ "name": "200" }, { "name": "404" }] }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        assert!(result.warnings.iter().any(|w| w.starts_with("2 saved example")));
    }
}

mod environment {
    use super::*;

    fn dev() -> String {
        json!({
            "name": "Dev",
            "values": [
                { "key": "baseUrl", "value": "http://localhost:3000", "enabled": true, "type": "default" },
                { "key": "apiKey", "value": "sk-live-x", "enabled": true, "type": "secret" },
                { "key": "off", "value": "1", "enabled": false, "type": "default" }
            ],
            "_postman_variable_scope": "environment"
        })
        .to_string()
    }

    #[test]
    fn reads_values_and_marks_secrets() {
        let env = import_environment(&dev()).unwrap();
        assert_eq!(env.name, "Dev");
        assert!(env.local);
        assert_eq!(
            env.values,
            vec![
                KeyValue::new("baseUrl", "http://localhost:3000"),
                KeyValue::new("apiKey", "sk-live-x").secret(),
                KeyValue::new("off", "1").disabled(),
            ]
        );
    }

    #[test]
    fn is_distinguished_from_a_collection() {
        assert!(looks_like_environment(&dev()));
        assert!(!looks_like_environment(&postman_export()));
        assert!(!looks_like_environment("{oops"));
    }

    #[test]
    fn rejects_a_file_without_values() {
        let err = import_environment("{\"name\": \"x\"}").unwrap_err();
        assert!(err.to_string().contains("values"));
    }
}

mod round_trip {
    use super::*;

    #[test]
    fn survives_import_export_import() {
        let first = import_collection(&postman_export()).unwrap();
        let second = import_collection(&export_collection(&first.collection)).unwrap();

        assert_eq!(second.collection.name, first.collection.name);
        assert_eq!(second.request_count, first.request_count);
        assert_eq!(second.collection.auth, first.collection.auth);
        let mut expected = first.collection.variables.clone();
        for row in &mut expected {
            if row.secret { row.value.clear(); }
        }
        assert_eq!(second.collection.variables, expected);
        assert_eq!(second.collection.scripts, first.collection.scripts);

        let login = request(&folder(&second.collection.children[0]).children[0]);
        let original = request(&folder(&first.collection.children[0]).children[0]);
        assert_eq!(login, original);

        // Every request, including the file upload, comes back identical.
        assert_eq!(second.collection.children, first.collection.children);
    }

    #[test]
    fn emits_a_v2_1_schema_url_postman_will_accept() {
        let doc: Value = serde_json::from_str(&export_collection(&import_collection(&postman_export()).unwrap().collection)).unwrap();
        assert!(doc["info"]["schema"].as_str().unwrap().contains("v2.1.0"));
        assert!(doc["item"].is_array());
        let keys: Vec<&String> = doc.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["info", "item", "variable", "auth", "event"]);
    }

    #[test]
    fn ends_with_a_newline_and_uses_two_space_indent() {
        let text = export_collection(&import_collection(&postman_export()).unwrap().collection);
        assert!(text.ends_with("}\n"));
        assert!(text.starts_with("{\n  \"info\": {\n    \"_postman_id\""));
    }

    #[test]
    fn folds_collection_headers_into_each_request() {
        let mut source = import_collection(&postman_export()).unwrap().collection;
        source.headers = vec![KeyValue::new("X-Client", "api-man"), KeyValue::new("Content-Type", "text/plain")];
        let doc: Value = serde_json::from_str(&export_collection(&source)).unwrap();
        let nested = doc["item"][0]["item"][0]["request"]["header"].as_array().unwrap();
        assert!(nested.iter().any(|h| h["key"] == "X-Client"));
        // The request's own Content-Type wins over the collection's.
        let types: Vec<&Value> = nested.iter().filter(|h| h["key"] == "Content-Type").map(|h| &h["value"]).collect();
        assert_eq!(types, [&Value::String("application/json".into())]);
    }

    #[test]
    fn turns_declarative_asserts_into_a_test_script() {
        let mut source = import_collection(&postman_export()).unwrap().collection;
        request_mut(&mut source.children[1]).asserts = vec!["res.code === 200".into()];
        let doc: Value = serde_json::from_str(&export_collection(&source)).unwrap();
        let script: Vec<&str> =
            doc["item"][1]["event"][0]["script"]["exec"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
        let script = script.join("\n");
        assert!(script.contains("pm.test(\"res.code === 200\""), "{script}");
        assert!(script.contains("const res = pm.response;"), "{script}");
    }

    /// Postman has no `res`: the exported tests must define their own, and
    /// keep api-man's rule that an expression with no value passes.
    #[test]
    fn exported_asserts_run_without_a_global_res() {
        use apiman_core::scripting::{run_post_response, ScriptInfo};
        use apiman_core::{HttpResponse, SentRequest, VariableScopes};
        let mut source = import_collection(&postman_export()).unwrap().collection;
        request_mut(&mut source.children[1]).asserts = vec![
            "res.code === 200".into(),
            "res.code === 404".into(),
            "pm.expect(res.code).to.equal(200)".into(),
            "void res.code // nothing to check".into(),
        ];
        request_mut(&mut source.children[1]).scripts.post = String::new();
        let doc: Value = serde_json::from_str(&export_collection(&source)).unwrap();
        let exec: Vec<&str> = doc["item"][1]["event"][0]["script"]["exec"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
        // Shadow the engine's own `res`, as Postman would lack it.
        let code = format!("const res = undefined;\n{}", exec.join("\n"));
        let response = HttpResponse { status: 200, ..HttpResponse::default() };
        let outcome =
            run_post_response(&code, &[], &VariableScopes::default(), &SentRequest::default(), &response, &ScriptInfo::default(), None);
        assert_eq!(outcome.error, None);
        let passed: Vec<bool> = outcome.tests.iter().map(|t| t.passed).collect();
        assert_eq!(passed, [true, false, true, true], "{:?}", outcome.tests);
    }

    #[test]
    fn query_params_survive_a_round_trip() {
        let mut source = import_collection(&postman_export()).unwrap().collection;
        let params = vec![KeyValue::new("q", "a&b=c #1"), KeyValue::new("off", "50% + more"), KeyValue::new("k=y", "{{v}}")];
        request_mut(&mut source.children[1]).params = params.clone();
        let doc: Value = serde_json::from_str(&export_collection(&source)).unwrap();
        let raw = doc["item"][1]["request"]["url"]["raw"].as_str().unwrap();
        assert!(raw.ends_with("?q=a%26b=c %231&off=50%25 %2B more&k%3Dy={{v}}"), "{raw}");
        let again = import_collection(&export_collection(&source)).unwrap().collection;
        assert_eq!(request(&again.children[1]).params, params);
    }

    #[test]
    fn appends_asserts_after_an_existing_test_script() {
        let mut source = import_collection(&postman_export()).unwrap().collection;
        let TreeNode::Folder(auth) = &mut source.children[0] else { panic!() };
        request_mut(&mut auth.children[0]).asserts = vec!["res.code === 200".into()];
        let again = import_collection(&export_collection(&source)).unwrap();
        let login = request(&folder(&again.collection.children[0]).children[0]);
        assert!(login.scripts.post.starts_with("pm.test(\"got a token\""));
        assert!(login.scripts.post.contains("});\n\n// api-man asserts"), "{}", login.scripts.post);
    }

    #[test]
    fn round_trips_folder_auth_scripts_and_docs() {
        let json = json!({
            "info": { "name": "X", "description": "Top." },
            "item": [{
                "name": "Admin",
                "description": "Admin-only.",
                "auth": { "type": "noauth" },
                "event": [{ "listen": "prerequest", "script": { "exec": ["console.log(1)", "console.log(2)"] } }],
                "item": [
                    { "name": "Inner", "auth": { "type": "bearer", "bearer": [{ "key": "token", "value": "t" }] }, "item": [
                        { "name": "Deep", "request": { "url": "https://api.test/deep", "description": "Deep one." } }
                    ] },
                    { "name": "Stats", "request": { "url": "https://api.test/stats", "auth": { "type": "noauth" } } }
                ]
            }]
        });
        let first = import_collection(&json.to_string()).unwrap();
        let second = import_collection(&export_collection(&first.collection)).unwrap();
        assert_eq!(second.collection.children, first.collection.children);
        assert_eq!(second.collection.docs, "Top.");

        let admin = folder(&second.collection.children[0]);
        assert_eq!(admin.auth.kind, AuthType::None);
        assert_eq!(admin.scripts.pre, "console.log(1)\nconsole.log(2)");
        assert_eq!(first.collection.variables[0].value, "t");
        assert!(second.collection.variables[0].value.is_empty());
        assert_eq!(folder(&admin.children[0]).auth, Auth::bearer(format!("{{{{{}}}}}", second.collection.variables[0].name)));
    }

    #[test]
    fn round_trips_file_fields_graphql_and_binary_bodies() {
        let json = json!({
            "info": { "name": "X" },
            "item": [
                { "name": "Upload", "request": { "method": "POST", "url": "https://api.test/u", "body": { "mode": "formdata", "formdata": [
                    { "key": "note", "value": "hi", "type": "text" },
                    { "key": "file", "type": "file", "src": ["/tmp/a.png", "/tmp/b.png"] },
                    { "key": "off", "value": "x", "type": "text", "disabled": true }
                ] } } },
                { "name": "Query", "request": { "method": "POST", "url": "https://api.test/graphql", "body": {
                    "mode": "graphql", "graphql": { "query": "{ me { id } }", "variables": "{}" }
                } } },
                { "name": "Blob", "request": { "method": "PUT", "url": "https://api.test/blob", "body": { "mode": "file", "file": { "src": "data.bin" } } } }
            ]
        });
        let first = import_collection(&json.to_string()).unwrap();
        let upload = request(&first.collection.children[0]);
        assert_eq!(
            upload.body.fields,
            vec![
                KeyValue::new("note", "hi"),
                KeyValue { file: true, ..KeyValue::new("file", "/tmp/a.png") },
                KeyValue::new("off", "x").disabled(),
            ]
        );

        let exported = export_collection(&first.collection);
        let doc: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(doc["item"][0]["request"]["body"]["formdata"][1], json!({ "key": "file", "type": "file", "src": "/tmp/a.png" }));
        assert_eq!(doc["item"][1]["request"]["body"]["mode"], "graphql");
        assert_eq!(doc["item"][2]["request"]["body"], json!({ "mode": "file", "file": { "src": "data.bin" } }));

        let second = import_collection(&exported).unwrap();
        assert_eq!(second.collection.children, first.collection.children);
    }

    #[test]
    fn round_trips_an_environment() {
        let env = Environment {
            name: "Dev".into(),
            file_path: "/x".into(),
            local: true,
            values: vec![KeyValue::new("token", "t").secret(), KeyValue::new("off", "1").disabled()],
        };
        let text = export_environment(&env);
        assert!(looks_like_environment(&text));
        assert!(!text.contains("\"t\""), "the secret value stays home: {text}");
        let back = import_environment(&text).unwrap();
        assert_eq!(back.name, "Dev");
        assert!(back.local);
        assert_eq!(back.values, vec![KeyValue::new("token", "").secret(), KeyValue::new("off", "1").disabled()]);
    }
}

/// Checks against a collection published by the Postman team, rather than one
/// written to fit this importer: a v2.0.0 export using string URLs with inline
/// queries. Source: postmanlabs/newman, examples/sample-collection.json
mod newman_sample {
    use super::*;

    fn fixture() -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/newman-sample.postman_collection.json"))
            .unwrap()
    }

    #[test]
    fn imports_every_request_with_no_warnings() {
        let imported = import_collection(&fixture()).unwrap();
        assert_eq!(imported.collection.name, "Sample Postman Collection");
        assert_eq!(imported.request_count, 3);
        assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
        assert_eq!(
            imported.collection.docs,
            "A sample collection to demonstrate collections as a set of related requests"
        );
    }

    #[test]
    fn splits_an_inline_query_into_params_exactly_once() {
        let imported = import_collection(&fixture()).unwrap();
        let get = request(&imported.collection.children[0]);
        assert_eq!(get.url, "https://postman-echo.com/get");
        assert_eq!(get.params, vec![KeyValue::new("source", "newman-sample-github-collection")]);
    }

    #[test]
    fn keeps_raw_bodies_and_their_content_types() {
        let imported = import_collection(&fixture()).unwrap();
        let text_post = request(&imported.collection.children[1]);
        let json_post = request(&imported.collection.children[2]);
        assert_eq!(text_post.body.kind, BodyType::Text);
        assert!(text_post.headers.contains(&KeyValue::new("Content-Type", "text/plain")));
        assert!(json_post.body.text.contains("Duis posuere"));
    }

    #[test]
    fn survives_export_and_reimport() {
        let imported = import_collection(&fixture()).unwrap();
        let again = import_collection(&export_collection(&imported.collection)).unwrap();
        assert_eq!(again.request_count, 3);
        assert_eq!(again.collection.children, imported.collection.children);
    }
}

mod disabled {
    use super::*;

    #[test]
    fn disabled_scripts_and_bodies_are_not_imported_as_live() {
        let json = json!({
            "info": { "name": "X", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" },
            "item": [{
                "name": "R",
                "event": [
                    { "listen": "prerequest", "disabled": true, "script": { "exec": ["pm.sendRequest('https://x')", "x()"] } },
                    { "listen": "test", "script": { "exec": ["pm.test('ok', () => {})"] } }
                ],
                "request": { "method": "POST", "url": "https://api.test", "body": { "mode": "raw", "raw": "secret", "disabled": true } }
            }]
        });
        let result = import_collection(&json.to_string()).unwrap();
        let r = request(&result.collection.children[0]);
        assert_eq!(r.scripts.pre, "// Disabled in Postman, so not run:\n// pm.sendRequest('https://x')\n// x()");
        assert_eq!(r.scripts.post, "pm.test('ok', () => {})");
        assert_eq!(r.body.kind, BodyType::None);
        assert!(result.warnings.iter().any(|w| w.contains("disabled")), "{:?}", result.warnings);
    }
}
