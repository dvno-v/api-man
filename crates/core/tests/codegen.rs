use std::sync::Arc;

use apiman_core::codegen::{looks_like_curl, parse_curl, snippet, SnippetLang};
use apiman_core::{Auth, AuthType, BodyType, HttpMethod, KeyValue, SentRequest};

fn get() -> SentRequest {
    SentRequest {
        method: "GET".into(),
        url: "https://api.test/users?limit=2".into(),
        headers: vec![("Accept".into(), "*/*".into())],
        body: None,
        ..SentRequest::default()
    }
}

fn post_json() -> SentRequest {
    SentRequest {
        method: "POST".into(),
        url: "https://api.test/users".into(),
        headers: vec![
            ("Content-Type".into(), "application/json".into()),
            ("Authorization".into(), "Bearer abc".into()),
        ],
        body: Some(Arc::new(br#"{"name":"O'Brien","quote":"say \"hi\""}"#.to_vec())),
        ..SentRequest::default()
    }
}

mod snippets {
    use super::*;

    #[test]
    fn curl_get_without_a_body() {
        assert_eq!(snippet(SnippetLang::Curl, &get()), "curl 'https://api.test/users?limit=2' \\\n  -H 'Accept: */*'");
    }

    #[test]
    fn curl_post_escapes_single_quotes() {
        let text = snippet(SnippetLang::Curl, &post_json());
        assert!(text.starts_with("curl -X POST 'https://api.test/users' \\\n"), "{text}");
        assert!(text.contains("  -H 'Content-Type: application/json' \\\n"));
        // Backslashes go outside the quotes too, for fish.
        assert!(text.ends_with(r#"--data-raw '{"name":"O'\''Brien","quote":"say '\\'"hi'\\'""}'"#), "{text}");
    }

    #[test]
    fn curl_head_uses_the_head_flag() {
        let sent = SentRequest { method: "HEAD".into(), ..get() };
        assert!(snippet(SnippetLang::Curl, &sent).starts_with("curl --head 'https://api.test"));
    }

    #[test]
    fn fetch_uses_safe_string_literals() {
        let text = snippet(SnippetLang::Fetch, &post_json());
        assert!(text.starts_with("const response = await fetch(\"https://api.test/users\", {\n  method: \"POST\""));
        assert!(text.contains("    \"Content-Type\": \"application/json\",\n"));
        assert!(text.contains(r#"body: "{\"name\":\"O'Brien\",\"quote\":\"say \\\"hi\\\"\"}""#), "{text}");
        let without = snippet(SnippetLang::Fetch, &get());
        assert!(!without.contains("body:"));
    }

    #[test]
    fn python_requests() {
        let text = snippet(SnippetLang::PythonRequests, &post_json());
        assert!(text.starts_with("import requests\n\nresponse = requests.request(\n    \"POST\",\n    \"https://api.test/users\",\n"));
        assert!(text.contains("        \"Authorization\": \"[REDACTED]\",\n"));
        assert!(text.contains("    data=\"{\\\"name\\\""));
        assert!(!snippet(SnippetLang::PythonRequests, &get()).contains("data="));
    }

    #[test]
    fn httpie_and_wget() {
        let http = snippet(SnippetLang::HttPie, &post_json());
        assert!(http.starts_with("http POST 'https://api.test/users' \\\n  'Content-Type:application/json'"), "{http}");
        assert!(http.contains("--raw '{\"name\":\"O'\\''Brien\""));

        let empty = SentRequest { headers: vec![("X-Empty".into(), String::new())], ..get() };
        assert!(snippet(SnippetLang::HttPie, &empty).contains("'X-Empty;'"));

        let wget = snippet(SnippetLang::Wget, &post_json());
        assert!(wget.starts_with("wget --quiet --method=POST \\\n  --header='Content-Type: application/json'"), "{wget}");
        assert!(wget.contains("--body-data='{\"name\""));
        assert!(wget.ends_with("--output-document=- 'https://api.test/users'"));
    }

    #[test]
    fn non_utf8_bodies_are_rendered_lossily() {
        let sent = SentRequest { body: Some(Arc::new(vec![b'a', 0xff, b'b'])), ..post_json() };
        assert!(snippet(SnippetLang::Curl, &sent).contains("--data-raw 'a\u{fffd}b'"));
    }
}

mod quoting {
    use super::*;
    use apiman_core::codegen::sh;

    const NASTY: &[&str] = &[
        r"\'; echo INJECTED; echo \'",
        r"ends with a backslash\",
        r"\\'$(echo INJECTED)`echo INJECTED`",
        "two\nlines and a tab\t",
        "$HOME %s {{var}} \"double\" 'single'",
    ];

    /// Each installed shell must print the value back, byte for byte.
    #[test]
    fn quoted_values_are_literal_in_bash_zsh_and_fish() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut tried = 0;
        for shell in ["bash", "zsh", "fish", "sh"] {
            let Ok(probe) = Command::new(shell).arg("-c").arg("true").output() else { continue };
            if !probe.status.success() {
                continue;
            }
            tried += 1;
            for value in NASTY {
                // Pipe the exact clipboard bytes. A Windows command line adds
                // a second round of backslash parsing before Git Bash runs.
                let mut child = Command::new(shell).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
                writeln!(child.stdin.take().unwrap(), "printf '%s' {}", sh(value)).unwrap();
                let out = child.wait_with_output().unwrap();
                assert!(out.status.success(), "{shell} rejected {}", sh(value));
                assert_eq!(String::from_utf8_lossy(&out.stdout), *value, "{shell} read {} wrongly", sh(value));
            }
        }
        assert!(tried > 0, "no shell to test with");
    }

    #[test]
    fn a_crafted_header_survives_a_round_trip() {
        let sent = SentRequest {
            method: "POST".into(),
            url: "https://x.test/a".into(),
            headers: vec![("X-Note".into(), NASTY[0].into())],
            body: Some(Arc::new(NASTY[2].as_bytes().to_vec())),
            ..SentRequest::default()
        };
        let parsed = parse_curl(&snippet(SnippetLang::Curl, &sent)).unwrap();
        assert_eq!(parsed.headers, vec![KeyValue::new("X-Note", NASTY[0])]);
        assert_eq!(parsed.body.text, NASTY[2]);
    }
}

mod parsing {
    use super::*;

    #[test]
    fn recognises_curl_commands() {
        assert!(looks_like_curl("curl https://x"));
        assert!(looks_like_curl("  CURL 'https://x'"));
        assert!(looks_like_curl("curl"));
        assert!(looks_like_curl("curl \\\n  'https://x'"));
        assert!(!looks_like_curl("curly https://x"));
        assert!(!looks_like_curl("https://example.com/curl"));
    }

    #[test]
    fn a_chrome_copy_as_curl_command() {
        let command = r#"curl 'https://api.example.com/v1/items?page=2&sort=desc' \
  -H 'accept: application/json, text/plain, */*' \
  -H 'accept-language: en-US,en;q=0.9' \
  -H 'authorization: Bearer eyJhbGciOi' \
  -H 'content-type: application/json' \
  -H 'origin: https://app.example.com' \
  --data-raw '{"name":"widget","tags":["a","b"]}' \
  --compressed"#;
        let r = parse_curl(command).unwrap();
        assert_eq!(r.method, HttpMethod::Post);
        assert_eq!(r.url, "https://api.example.com/v1/items");
        assert_eq!(r.params, vec![KeyValue::new("page", "2"), KeyValue::new("sort", "desc")]);
        assert_eq!(r.headers.len(), 5);
        assert_eq!(r.headers[2], KeyValue::new("authorization", "Bearer eyJhbGciOi"));
        assert_eq!(r.body.kind, BodyType::Json);
        assert_eq!(r.body.text, r#"{"name":"widget","tags":["a","b"]}"#);
        assert_eq!(r.auth.kind, AuthType::Inherit);
        assert!(r.name.is_empty());
    }

    #[test]
    fn bash_ansi_c_quoted_bodies() {
        let command = "curl 'https://x.test/a' -H 'content-type: application/json' --data-raw $'{\"note\":\"it\\'s\\nfine\"}'";
        let r = parse_curl(command).unwrap();
        assert_eq!(r.body.text, "{\"note\":\"it's\nfine\"}");
    }

    #[test]
    fn basic_auth() {
        let r = parse_curl("curl -u alice:s3cr:et https://x.test/me").unwrap();
        assert_eq!(r.auth, Auth::basic("alice", "s3cr:et"));
        assert_eq!(r.method, HttpMethod::Get);
        let r = parse_curl("curl --user bob https://x.test/me").unwrap();
        assert_eq!(r.auth, Auth::basic("bob", ""));
    }

    #[test]
    fn multipart_form_with_a_file() {
        let r = parse_curl("curl -F 'note=hello world' -F file=@/tmp/photo.png;type=image/png --form-string 'raw=@literal' https://x.test/upload")
            .unwrap();
        assert_eq!(r.method, HttpMethod::Post);
        assert_eq!(r.body.kind, BodyType::Form);
        assert_eq!(
            r.body.fields,
            vec![
                KeyValue::new("note", "hello world"),
                KeyValue { file: true, ..KeyValue::new("file", "/tmp/photo.png") },
                KeyValue::new("raw", "@literal"),
            ]
        );
    }

    #[test]
    fn multipart_drops_a_declared_boundary() {
        let r = parse_curl("curl -H 'Content-Type: multipart/form-data; boundary=x' -F a=1 https://x.test").unwrap();
        assert!(r.headers.is_empty());
    }

    #[test]
    fn data_urlencode() {
        let r = parse_curl("curl --data-urlencode 'q=hello world' --data-urlencode 'lang=en' --data-urlencode bare https://x.test/search")
            .unwrap();
        assert_eq!(r.method, HttpMethod::Post);
        assert_eq!(r.body.kind, BodyType::UrlEncoded);
        assert_eq!(r.body.fields, vec![KeyValue::new("q", "hello world"), KeyValue::new("lang", "en")]);
    }

    #[test]
    fn get_moves_data_into_the_query() {
        let r = parse_curl("curl -G -d 'limit=5' -d 'q=a%20b' --data-urlencode 'tag=x y' https://x.test/search?page=1").unwrap();
        assert_eq!(r.method, HttpMethod::Get);
        assert_eq!(r.body.kind, BodyType::None);
        assert_eq!(
            r.params,
            vec![
                KeyValue::new("page", "1"),
                KeyValue::new("limit", "5"),
                KeyValue::new("q", "a b"),
                KeyValue::new("tag", "x y"),
            ]
        );
    }

    /// Encoded text in a pasted command goes out encoded once, not twice.
    #[test]
    fn encoded_query_and_form_data_are_sent_as_written() {
        use apiman_core::http::{build_request, BuildOptions};
        use apiman_core::{Collection, VarMap};
        let send = |command: &str| {
            let r = parse_curl(command).unwrap();
            let vars: VarMap = [("id".to_string(), "7".to_string())].into_iter().collect();
            build_request(&r, &Collection::new("c", "/c".into()), &vars, &BuildOptions::default()).unwrap()
        };
        let sent = send("curl 'https://x.test/s?q=a%20b&plus=1%2B1&sp=a+b&v={{id}}'");
        assert_eq!(sent.url, "https://x.test/s?q=a+b&plus=1%2B1&sp=a+b&v=7");
        let sent = send("curl -d 'note=50%25%20off&x=1' https://x.test/f");
        assert_eq!(sent.body_text().as_deref(), Some("note=50%25+off&x=1"));
    }

    #[test]
    fn attached_short_option_values_and_combined_flags() {
        let r = parse_curl("curl -sSL -XPUT -H'X-Id: 7' -d'{\"a\":1}' https://x.test/a").unwrap();
        assert_eq!(r.method, HttpMethod::Put);
        assert_eq!(r.headers, vec![KeyValue::new("X-Id", "7")]);
        assert_eq!(r.body.kind, BodyType::Json);
        let r = parse_curl("curl -sX DELETE https://x.test/a").unwrap();
        assert_eq!(r.method, HttpMethod::Delete);
    }

    #[test]
    fn url_with_a_query_and_long_option_forms() {
        let r = parse_curl("curl --request=PATCH --url 'https://x.test/a?x=1&y=%7B%7D#frag' --header 'Accept: text/html'").unwrap();
        assert_eq!(r.method, HttpMethod::Patch);
        assert_eq!(r.url, "https://x.test/a");
        assert_eq!(r.params, vec![KeyValue::new("x", "1"), KeyValue::new("y", "{}")]);
        assert_eq!(r.headers, vec![KeyValue::new("Accept", "text/html")]);
    }

    #[test]
    fn header_shorthands_and_ignored_options() {
        let r = parse_curl(
            "curl -k -L -i -o out.json --max-time 10 -m 5 --connect-timeout 3 -A 'agent/1' -b 'sid=1' -e https://ref.test -H 'X-Empty;' https://x.test",
        )
        .unwrap();
        assert_eq!(r.url, "https://x.test");
        assert_eq!(
            r.headers,
            vec![
                KeyValue::new("User-Agent", "agent/1"),
                KeyValue::new("Cookie", "sid=1"),
                KeyValue::new("Referer", "https://ref.test"),
                KeyValue::new("X-Empty", ""),
            ]
        );
    }

    #[test]
    fn head_json_and_bearer_options() {
        assert_eq!(parse_curl("curl -I https://x.test").unwrap().method, HttpMethod::Head);
        let r = parse_curl("curl --json '{\"a\":1}' --oauth2-bearer tok https://x.test").unwrap();
        assert_eq!(r.method, HttpMethod::Post);
        assert_eq!(r.body.kind, BodyType::Json);
        assert_eq!(
            r.headers,
            vec![KeyValue::new("Content-Type", "application/json"), KeyValue::new("Accept", "application/json")]
        );
        assert_eq!(r.auth, Auth::bearer("tok"));
    }

    #[test]
    fn body_type_detection() {
        let form = parse_curl("curl -d 'a=1&b=2' https://x.test").unwrap();
        assert_eq!(form.body.kind, BodyType::UrlEncoded);
        assert_eq!(form.body.fields, vec![KeyValue::new("a", "1"), KeyValue::new("b", "2")]);

        let text = parse_curl("curl -d 'just some text' https://x.test").unwrap();
        assert_eq!(text.body.kind, BodyType::Text);

        let xml = parse_curl("curl -H 'Content-Type: application/xml' -d '<a/>' https://x.test").unwrap();
        assert_eq!(xml.body.kind, BodyType::Xml);

        let joined = parse_curl("curl -H 'Content-Type: text/plain' -d one -d two https://x.test").unwrap();
        assert_eq!(joined.body.text, "one&two");

        let file = parse_curl("curl -d @payload.json -H 'Content-Type: application/json' https://x.test").unwrap();
        assert_eq!(file.body.text, "@payload.json");
    }

    #[test]
    fn windows_caret_continuations() {
        let r = parse_curl("curl https://x.test/a ^\n  -H \"Accept: text/plain\"").unwrap();
        assert_eq!(r.headers, vec![KeyValue::new("Accept", "text/plain")]);
    }

    #[test]
    fn errors_are_reported() {
        assert_eq!(parse_curl("curl -H 'A: b'").unwrap_err(), "No URL found in the cURL command");
        assert!(parse_curl("curl -X FROB https://x.test").unwrap_err().contains("FROB"));
        assert!(parse_curl("wget https://x.test").is_err());
        assert!(parse_curl("curl 'unterminated").is_err());
    }

    #[test]
    fn round_trips_through_the_curl_snippet() {
        let sent = post_json();
        let r = parse_curl(&snippet(SnippetLang::Curl, &sent)).unwrap();
        assert_eq!(r.method.as_str(), sent.method);
        assert_eq!(r.url, sent.url);
        let headers: Vec<(String, String)> = r.headers.iter().map(|h| (h.name.clone(), h.value.clone())).collect();
        assert_eq!(headers[0], sent.headers[0]);
        assert_eq!(headers[1], ("Authorization".into(), "[REDACTED]".into()));
        assert_eq!(Some(r.body.text.into_bytes()), sent.body.map(|b| b.to_vec()));
        assert_eq!(r.body.kind, BodyType::Json);

        let plain = get();
        let r = parse_curl(&snippet(SnippetLang::Curl, &plain)).unwrap();
        assert_eq!(r.method, HttpMethod::Get);
        assert_eq!(r.url, "https://api.test/users");
        assert_eq!(r.params, vec![KeyValue::new("limit", "2")]);
        assert_eq!(r.headers, vec![KeyValue::new("Accept", "*/*")]);
    }
}

mod sign_in {
    use super::*;

    /// Digest and the rest never send the password; Basic does. Importing
    /// them as Basic would leak it, so the import refuses and says why.
    #[test]
    fn other_schemes_are_refused_not_turned_into_basic() {
        for flags in ["--digest", "--ntlm", "--negotiate", "--anyauth", "--aws-sigv4 aws:amz:us-east-1:s3"] {
            let err = parse_curl(&format!("curl {flags} -u admin:pw http://192.168.1.1/api")).unwrap_err();
            assert!(err.contains("doesn't support"), "{flags}: {err}");
        }
        let r = parse_curl("curl --digest --basic -u admin:pw http://x.test/").unwrap();
        assert_eq!(r.auth.kind, AuthType::Basic, "a later --basic wins, as in curl");
        assert_eq!(parse_curl("curl -u admin:pw http://x.test/").unwrap().auth.kind, AuthType::Basic);
    }

    #[test]
    fn a_get_with_a_body_stays_a_get() {
        let sent = SentRequest { method: "GET".into(), url: "https://x.test/search".into(), headers: vec![], body: Some(Arc::new(b"{}".to_vec())), ..SentRequest::default() };
        let text = snippet(SnippetLang::Curl, &sent);
        assert!(text.starts_with("curl -X GET "), "{text}");
        assert_eq!(parse_curl(&text).unwrap().method, HttpMethod::Get);
    }
}
