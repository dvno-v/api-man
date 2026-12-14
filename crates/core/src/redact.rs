//! Mask request previews, restricted script inputs and diagnostic output.
use crate::credentials::{MASK, map_json, map_url, sensitive};
use crate::{ExecResult, HttpResponse, KeyValue, SentRequest, VarMap};
use aho_corasick::{AhoCorasick, MatchKind};
use std::sync::{Arc, OnceLock};

#[derive(Default)]
pub struct Redactor {
    values: std::collections::BTreeSet<String>,
    matcher: OnceLock<Option<AhoCorasick>>,
    bytes: usize,
    overflow: bool,
}

impl Redactor {
    pub fn add(&mut self, value: &str) {
        if value.is_empty() || value == MASK || self.values.contains(value) {
            return;
        }
        // The server controls response fields. Cap the size of the pattern
        // set and mask the entire output if it cannot be safely scanned.
        if self.overflow || self.bytes.saturating_add(value.len()) > 256 * 1024 || self.values.len() >= 4096 {
            self.overflow = true;
            return;
        }
        self.bytes += value.len();
        self.matcher.take();
        let encoded: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
        for v in [value.to_owned(), encoded.clone(), encoded.replace('+', "%20")] {
            self.values.insert(v);
        }
    }

    pub fn rows(&mut self, rows: &[KeyValue]) {
        for row in rows.iter().filter(|v| v.secret || sensitive(&v.name)) {
            self.add(&row.value);
        }
    }

    pub fn variables(&mut self, vars: &VarMap, secrets: &std::collections::BTreeSet<String>) {
        for (name, value) in vars {
            if secrets.contains(name) || sensitive(name) {
                self.add(value);
            }
        }
    }

    pub fn scopes(&mut self, scopes: &crate::VariableScopes) {
        // A script can read a lower-priority scope directly, even when a
        // different value wins during request interpolation.
        for map in [&scopes.collection, &scopes.environment, &scopes.runtime] {
            self.variables(map, &scopes.secrets);
        }
    }

    pub fn text(&self, input: &str) -> String {
        if self.overflow {
            return MASK.into();
        }
        if self.values.is_empty() || input.is_empty() {
            return input.to_string();
        }
        // One pass over the original text. Never re-expand a mask containing a
        // short secret, and prefer the longest of overlapping credentials.
        let matcher = self
            .matcher
            .get_or_init(|| AhoCorasick::builder().match_kind(MatchKind::LeftmostLongest).build(&self.values).ok());
        let Some(matcher) = matcher else { return MASK.into() };
        let mut text = String::new();
        let mut last = 0;
        for m in matcher.find_iter(input) {
            text.push_str(&input[last..m.start()]);
            text.push_str(MASK);
            if text.len() > input.len().saturating_add(1 << 20) {
                return MASK.into();
            }
            last = m.end();
        }
        text.push_str(&input[last..]);
        text
    }

    fn header_value(&mut self, name: &str, value: &str) {
        self.add(value);
        if name.eq_ignore_ascii_case("cookie") || name.eq_ignore_ascii_case("set-cookie") {
            for pair in value.split(';') {
                if let Some((_, v)) = pair.split_once('=') {
                    self.add(v.trim());
                }
                if name.eq_ignore_ascii_case("set-cookie") {
                    break;
                }
            }
        } else if let Some((_, token)) = value.split_once(' ') {
            self.add(token);
        }
    }

    pub fn learn_sent(&mut self, sent: &SentRequest) {
        for (name, value) in &sent.headers {
            if sensitive(name) || sent.credential_headers.iter().any(|k| k.eq_ignore_ascii_case(name)) {
                self.header_value(name, value);
            }
        }
        if let Ok(url) = url::Url::parse(&sent.url) {
            for (name, value) in url.query_pairs() {
                if sensitive(&name) || sent.credential_query.as_deref() == Some(&name) {
                    self.add(&value);
                }
            }
        }
    }

    fn url(&self, url: &str, query: Option<&str>) -> String {
        self.text(&map_url(url, query, |_| MASK.into()))
    }

    fn headers(&self, headers: &mut [(String, String)], custom: &[String]) {
        for (k, v) in headers {
            *v = if sensitive(k) || custom.iter().any(|key| key.eq_ignore_ascii_case(k)) {
                MASK.into()
            } else if k.eq_ignore_ascii_case("location") {
                self.url(v, None)
            } else {
                self.text(v)
            };
            *k = self.text(k);
        }
    }

    fn body(&self, bytes: &mut Arc<Vec<u8>>, content_type: &str) {
        // Match the UI's text decoding even when part of the body is invalid.
        let decoded = String::from_utf8_lossy(bytes);
        let raw = decoded.as_ref();
        let text = if raw.trim_start().starts_with(['{', '[']) {
            map_json(raw, |_| MASK.into())
        } else if content_type.starts_with("application/x-www-form-urlencoded") {
            map_url(&format!("?{raw}"), None, |_| MASK.into())[1..].to_string()
        } else {
            raw.to_string()
        };
        let text = self.text(&text);
        if raw != text {
            *bytes = Arc::new(text.into_bytes());
        }
    }

    pub fn sent(&self, sent: &mut SentRequest) {
        sent.url = if sent.private_url { MASK.into() } else { self.url(&sent.url, sent.credential_query.as_deref()) };
        self.headers(&mut sent.headers, &sent.credential_headers);
        let ct = sent.header("content-type").unwrap_or("").to_string();
        if let Some(body) = &mut sent.body {
            if sent.private_body {
                *body = Arc::new(MASK.as_bytes().to_vec());
            } else {
                self.body(body, &ct);
            }
        }
    }

    fn redirects(&self, response: &mut HttpResponse) {
        for url in &mut response.redirects {
            *url = self.url(url, None);
        }
    }

    pub fn response(&self, response: &mut HttpResponse) {
        self.headers(&mut response.headers, &[]);
        self.redirects(response);
        if response.is_text {
            let ct = response.content_type().unwrap_or("").to_owned();
            self.body(&mut response.body, &ct);
        }
    }

    pub fn script_response(&self, response: &mut HttpResponse) {
        self.response(response);
        if !response.is_text && !response.body.is_empty() {
            response.body = Arc::new(MASK.as_bytes().to_vec());
        }
    }

    pub fn result(&mut self, result: &mut ExecResult) {
        if let Some(sent) = &mut result.sent {
            self.learn_sent(sent);
            self.sent(sent);
        }
        if let Some(response) = &mut result.response {
            for (name, value) in &response.headers {
                if sensitive(name) {
                    self.header_value(name, value);
                }
            }
            if response.is_text
                && let Ok(text) = std::str::from_utf8(&response.body)
                && text.trim_start().starts_with(['{', '['])
            {
                // Capture common login response fields for logs and test output.
                map_json(text, |raw| {
                    self.add(raw);
                    if raw.contains('\\')
                        && let Ok(decoded) = serde_json::from_str::<String>(&format!("\"{raw}\""))
                    {
                        self.add(&decoded);
                    }
                    MASK.into()
                });
            }
            // Only mask redirect history here. The viewer, Copy and Save use
            // the original headers and body even for newly learned secrets.
            self.redirects(response);
        }
        for line in &mut result.console {
            line.text = self.text(&line.text);
        }
        for test in &mut result.tests {
            test.name = self.text(&test.name);
            test.error = test.error.as_ref().map(|s| self.text(s));
        }
        result.error = result.error.as_ref().map(|s| self.text(s));
    }
}
