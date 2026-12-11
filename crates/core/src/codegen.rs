//! Code snippets for a built request, and importing a pasted cURL command.

use crate::model::{Auth, AuthType, Body, BodyType, HttpMethod, KeyValue, RequestNode, SentRequest};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SnippetLang {
    Curl,
    Fetch,
    PythonRequests,
    HttPie,
    Wget,
}

impl SnippetLang {
    pub const ALL: [SnippetLang; 5] = [
        SnippetLang::Curl,
        SnippetLang::Fetch,
        SnippetLang::PythonRequests,
        SnippetLang::HttPie,
        SnippetLang::Wget,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SnippetLang::Curl => "cURL",
            SnippetLang::Fetch => "JavaScript fetch",
            SnippetLang::PythonRequests => "Python requests",
            SnippetLang::HttPie => "HTTPie",
            SnippetLang::Wget => "wget",
        }
    }
}

// ---------------------------------------------------------------------------
// Snippets
// ---------------------------------------------------------------------------

/// Single-quoting that every common shell reads the same way. In bash, zsh,
/// and sh a single-quoted string is all literal, but fish treats `\'` and
/// `\\` inside one as escapes, so a value with a backslash could end the
/// string early and run the rest. Both `'` and `\` are written outside the
/// quotes instead: `'\''` and `'\\'`, which all of them read as the
/// character itself.
pub fn sh(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for c in text.chars() {
        match c {
            '\'' => out.push_str("'\\''"),
            '\\' => out.push_str("'\\\\'"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// A double-quoted string literal valid in both JavaScript and Python.
fn literal(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
}

/// Joins shell words as one command, one option per continuation line.
fn shell_lines(first: String, rest: Vec<String>) -> String {
    let mut out = first;
    for line in rest {
        out.push_str(" \\\n  ");
        out.push_str(&line);
    }
    out
}

fn curl(sent: &SentRequest) -> String {
    let method = sent.method.to_ascii_uppercase();
    let first = match method.as_str() {
        // With data and no -X, curl would send a POST.
        "GET" if sent.body.is_none() => format!("curl {}", sh(&sent.url)),
        // `-X HEAD` makes curl wait for a body that never comes.
        "HEAD" => format!("curl --head {}", sh(&sent.url)),
        _ => format!("curl -X {method} {}", sh(&sent.url)),
    };
    let mut rest: Vec<String> =
        sent.headers.iter().map(|(name, value)| format!("-H {}", sh(&format!("{name}: {value}")))).collect();
    if let Some(body) = sent.body_text() {
        rest.push(format!("--data-raw {}", sh(&body)));
    }
    shell_lines(first, rest)
}

fn fetch(sent: &SentRequest) -> String {
    let mut out = format!("const response = await fetch({}, {{\n", literal(&sent.url));
    out.push_str(&format!("  method: {}", literal(&sent.method.to_ascii_uppercase())));
    if !sent.headers.is_empty() {
        out.push_str(",\n  headers: {\n");
        let rows: Vec<String> = sent
            .headers
            .iter()
            .map(|(name, value)| format!("    {}: {}", literal(name), literal(value)))
            .collect();
        out.push_str(&rows.join(",\n"));
        out.push_str("\n  }");
    }
    if let Some(body) = sent.body_text() {
        out.push_str(&format!(",\n  body: {}", literal(&body)));
    }
    out.push_str("\n});\n\nconsole.log(response.status, await response.text());\n");
    out
}

fn python(sent: &SentRequest) -> String {
    let mut out = String::from("import requests\n\nresponse = requests.request(\n");
    out.push_str(&format!("    {},\n", literal(&sent.method.to_ascii_uppercase())));
    out.push_str(&format!("    {},\n", literal(&sent.url)));
    if !sent.headers.is_empty() {
        out.push_str("    headers={\n");
        for (name, value) in &sent.headers {
            out.push_str(&format!("        {}: {},\n", literal(name), literal(value)));
        }
        out.push_str("    },\n");
    }
    if let Some(body) = sent.body_text() {
        out.push_str(&format!("    data={},\n", literal(&body)));
    }
    out.push_str(")\n\nprint(response.status_code)\nprint(response.text)\n");
    out
}

fn httpie(sent: &SentRequest) -> String {
    let first = format!("http {} {}", sent.method.to_ascii_uppercase(), sh(&sent.url));
    let mut rest: Vec<String> = sent
        .headers
        .iter()
        .map(|(name, value)| {
            // HTTPie spells "header with an empty value" as `Name;`.
            if value.is_empty() { sh(&format!("{name};")) } else { sh(&format!("{name}:{value}")) }
        })
        .collect();
    if let Some(body) = sent.body_text() {
        rest.push(format!("--raw {}", sh(&body)));
    }
    shell_lines(first, rest)
}

fn wget(sent: &SentRequest) -> String {
    let first = format!("wget --quiet --method={}", sent.method.to_ascii_uppercase());
    let mut rest: Vec<String> = sent
        .headers
        .iter()
        .map(|(name, value)| format!("--header={}", sh(&format!("{name}: {value}"))))
        .collect();
    if let Some(body) = sent.body_text() {
        rest.push(format!("--body-data={}", sh(&body)));
    }
    rest.push(format!("--output-document=- {}", sh(&sent.url)));
    shell_lines(first, rest)
}

/// Renders a shareable snippet with credential fields masked.
pub fn snippet(lang: SnippetLang, sent: &SentRequest) -> String {
    let mut safe = sent.clone();
    crate::redact::Redactor::default().sent(&mut safe);
    let sent = &safe;
    match lang {
        SnippetLang::Curl => curl(sent),
        SnippetLang::Fetch => fetch(sent),
        SnippetLang::PythonRequests => python(sent),
        SnippetLang::HttPie => httpie(sent),
        SnippetLang::Wget => wget(sent),
    }
}

// ---------------------------------------------------------------------------
// cURL import
// ---------------------------------------------------------------------------

/// True when `text` looks like a pasted cURL command (`curl ...`).
pub fn looks_like_curl(text: &str) -> bool {
    text.split_whitespace().next().is_some_and(|word| word.eq_ignore_ascii_case("curl"))
}

/// Decodes the body of a bash `$'...'` (ANSI-C quoted) string, starting just
/// after the opening quote. Returns the text and the index after the closing quote.
fn ansi_c(chars: &[char], mut i: usize) -> (String, usize) {
    let mut out = String::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            return (out, i + 1);
        }
        if c != '\\' || i + 1 >= chars.len() {
            out.push(c);
            i += 1;
            continue;
        }
        let next = chars[i + 1];
        i += 2;
        let hex = |from: usize, max: usize| -> (Option<char>, usize) {
            let digits: String =
                chars[from..].iter().take(max).take_while(|c| c.is_ascii_hexdigit()).collect();
            let len = digits.len();
            (u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32), len)
        };
        match next {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'a' => out.push('\u{7}'),
            'b' => out.push('\u{8}'),
            'e' | 'E' => out.push('\u{1b}'),
            'f' => out.push('\u{c}'),
            'v' => out.push('\u{b}'),
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            '?' => out.push('?'),
            'x' => {
                let (ch, len) = hex(i, 2);
                match ch {
                    Some(ch) if len > 0 => out.push(ch),
                    _ => out.push_str("\\x"),
                }
                i += len;
            }
            'u' | 'U' => {
                let (ch, len) = hex(i, if next == 'u' { 4 } else { 8 });
                match ch {
                    Some(ch) if len > 0 => out.push(ch),
                    _ => {
                        out.push('\\');
                        out.push(next);
                    }
                }
                i += len;
            }
            '0'..='7' => {
                let mut value = next.to_digit(8).unwrap_or(0);
                let mut used = 0;
                while used < 2 && i < chars.len() && chars[i].is_digit(8) {
                    value = value * 8 + chars[i].to_digit(8).unwrap_or(0);
                    i += 1;
                    used += 1;
                }
                if let Some(ch) = char::from_u32(value) {
                    out.push(ch);
                }
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    (out, i)
}

/// Joins continuation lines and rewrites bash `$'...'` strings (which
/// browsers emit for bodies with newlines or quotes) as plain single-quoted
/// strings, so the result can be split by a POSIX tokenizer.
fn normalize(command: &str) -> String {
    let joined = command
        .replace("\\\r\n", " ")
        .replace("\\\n", " ")
        .replace("^\r\n", " ")
        .replace("^\n", " ");

    let chars: Vec<char> = joined.chars().collect();
    let mut out = String::with_capacity(joined.len());
    let mut i = 0;
    let mut quote: Option<char> = None;

    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some('\'') => {
                out.push(c);
                if c == '\'' {
                    quote = None;
                }
                i += 1;
            }
            Some(_) => {
                out.push(c);
                if c == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                if c == '"' {
                    quote = None;
                }
                i += 1;
            }
            None => {
                if c == '$' && chars.get(i + 1) == Some(&'\'') {
                    let (text, next) = ansi_c(&chars, i + 2);
                    out.push_str(&sh(&text));
                    i = next;
                    continue;
                }
                if c == '\\' && i + 1 < chars.len() {
                    out.push(c);
                    out.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                if c == '\'' || c == '"' {
                    quote = Some(c);
                }
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Short options that take a value, attached (`-XPOST`) or as the next word.
const SHORT_WITH_VALUE: &str = "XHdFuAbeomxcwrETKUYyztQPC";

/// Long options that take a value but mean nothing for an imported request.
const LONG_IGNORED_WITH_VALUE: &[&str] = &[
    "output",
    "max-time",
    "connect-timeout",
    "retry",
    "retry-delay",
    "retry-max-time",
    "write-out",
    "proxy",
    "proxy-user",
    "cookie-jar",
    "cacert",
    "capath",
    "cert",
    "cert-type",
    "key",
    "key-type",
    "pass",
    "range",
    "resolve",
    "connect-to",
    "limit-rate",
    "max-redirs",
    "max-filesize",
    "interface",
    "dns-servers",
    "config",
    "upload-file",
    "continue-at",
    "speed-limit",
    "speed-time",
    "unix-socket",
    "abstract-unix-socket",
    "trace",
    "trace-ascii",
    "stderr",
    "ciphers",
    "tls-max",
    "local-port",
    "keepalive-time",
    "expect100-timeout",
    "happy-eyeballs-timeout-ms",
    "netrc-file",
    "output-dir",
    "variable",
    "data-urlencode-file",
];

enum DataPart {
    /// From -d / --data-raw / --json: already in wire form.
    Raw(String),
    /// From --data-urlencode `name=value`: the value is not yet encoded.
    Field(String, String),
}

#[derive(Default)]
struct Parsed {
    url: Option<String>,
    method: Option<String>,
    headers: Vec<KeyValue>,
    data: Vec<DataPart>,
    form: Vec<KeyValue>,
    auth: Option<Auth>,
    /// A sign-in scheme other than Basic (`--digest`, ...), which api-man
    /// can't do. Its `-u` credentials must not quietly become Basic auth,
    /// which sends the password itself.
    other_scheme: Option<String>,
    get: bool,
    head: bool,
}

fn add_header(parsed: &mut Parsed, raw: &str) {
    if let Some((name, value)) = raw.split_once(':') {
        let name = name.trim();
        let value = value.trim_start();
        // `Name:` with nothing after tells curl to drop an internal header;
        // there is nothing to import for it.
        if !name.is_empty() && !value.is_empty() {
            parsed.headers.push(KeyValue::new(name, value));
        }
    } else if let Some(name) = raw.trim().strip_suffix(';') {
        // `Name;` sends the header with an empty value.
        if !name.trim().is_empty() {
            parsed.headers.push(KeyValue::new(name.trim(), ""));
        }
    }
}

fn add_form(parsed: &mut Parsed, raw: &str, literal_value: bool) {
    let Some((name, value)) = raw.split_once('=') else { return };
    if name.is_empty() {
        return;
    }
    if !literal_value && let Some(path) = value.strip_prefix('@') {
        // `name=@path;type=image/png` — the parameters after `;` are curl's, not the path's.
        let path = path.split(';').next().unwrap_or(path);
        parsed.form.push(KeyValue { file: true, ..KeyValue::new(name, path) });
        return;
    }
    parsed.form.push(KeyValue::new(name, value));
}

fn add_urlencoded(parsed: &mut Parsed, raw: &str) {
    match raw.split_once('=') {
        Some((name, value)) if !name.is_empty() => {
            parsed.data.push(DataPart::Field(name.to_string(), value.to_string()))
        }
        // A bare value (or `=value`) has no field name to import.
        _ => {}
    }
}

fn set_basic(parsed: &mut Parsed, raw: &str) {
    let (user, pass) = raw.split_once(':').unwrap_or((raw, ""));
    parsed.auth = Some(Auth::basic(user, pass));
}

/// Applies a long option. Returns true when it consumed `value`.
fn long_option(parsed: &mut Parsed, name: &str, value: Option<&str>) -> Result<bool, String> {
    let need = |value: Option<&str>| -> Result<String, String> {
        value.map(str::to_string).ok_or_else(|| format!("--{name} needs a value"))
    };
    match name {
        "url" => parsed.url = Some(need(value)?),
        "request" => parsed.method = Some(need(value)?),
        "header" => add_header(parsed, &need(value)?),
        "data" | "data-raw" | "data-binary" | "data-ascii" => parsed.data.push(DataPart::Raw(need(value)?)),
        "data-urlencode" => add_urlencoded(parsed, &need(value)?),
        "json" => {
            parsed.data.push(DataPart::Raw(need(value)?));
            for (header, mime) in [("Content-Type", "application/json"), ("Accept", "application/json")] {
                if !parsed.headers.iter().any(|h| h.name.eq_ignore_ascii_case(header)) {
                    parsed.headers.push(KeyValue::new(header, mime));
                }
            }
        }
        "form" => add_form(parsed, &need(value)?, false),
        "form-string" => add_form(parsed, &need(value)?, true),
        "user" => set_basic(parsed, &need(value)?),
        "oauth2-bearer" => parsed.auth = Some(Auth::bearer(need(value)?)),
        "basic" => {
            parsed.other_scheme = None;
            return Ok(false);
        }
        "digest" | "ntlm" | "ntlm-wb" | "negotiate" | "anyauth" => {
            parsed.other_scheme = Some(format!("--{name}"));
            return Ok(false);
        }
        "aws-sigv4" => {
            need(value)?;
            parsed.other_scheme = Some("--aws-sigv4".into());
        }
        "user-agent" => parsed.headers.push(KeyValue::new("User-Agent", need(value)?)),
        "cookie" => parsed.headers.push(KeyValue::new("Cookie", need(value)?)),
        "referer" => parsed.headers.push(KeyValue::new("Referer", need(value)?)),
        "get" => {
            parsed.get = true;
            return Ok(false);
        }
        "head" => {
            parsed.head = true;
            return Ok(false);
        }
        other if LONG_IGNORED_WITH_VALUE.contains(&other) => {
            need(value)?;
        }
        // Flags (--compressed, --location, --insecure, ...) and anything unknown.
        _ => return Ok(false),
    }
    Ok(true)
}

fn short_option(parsed: &mut Parsed, flag: char, value: Option<&str>) -> Result<(), String> {
    let long = match flag {
        'X' => "request",
        'H' => "header",
        'd' => "data",
        'F' => "form",
        'u' => "user",
        'A' => "user-agent",
        'b' => "cookie",
        'e' => "referer",
        'G' => "get",
        'I' => "head",
        _ => {
            if SHORT_WITH_VALUE.contains(flag) && value.is_none() {
                return Err(format!("-{flag} needs a value"));
            }
            return Ok(());
        }
    };
    long_option(parsed, long, value).map(|_| ())
}

fn split_query(url: &str) -> (String, Vec<KeyValue>) {
    let url = url.split_once('#').map_or(url, |(before, _)| before);
    let Some((base, query)) = url.split_once('?') else { return (url.to_string(), Vec::new()) };
    (base.to_string(), pairs(query))
}

/// `a=b&c=d` as rows, decoded: the builder encodes them again on send.
fn pairs(text: &str) -> Vec<KeyValue> {
    crate::http::build::query_rows(text)
}

fn looks_like_form_pairs(text: &str) -> bool {
    !text.is_empty()
        && text.split('&').all(|pair| {
            pair.split_once('=').is_some_and(|(name, _)| {
                !name.is_empty() && !name.chars().any(|c| c.is_whitespace() || "{}[]\"'<>".contains(c))
            })
        })
}

/// Percent-encodes a value the way a urlencoded form would.
fn form_encode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

/// Parses a cURL command into a request. `id`, `name`, and `file_path` are left
/// for the caller; everything else (method, url, params, headers, body, auth)
/// is filled in.
pub fn parse_curl(command: &str) -> Result<RequestNode, String> {
    let words = shell_words::split(&normalize(command.trim()))
        .map_err(|err| format!("Could not read the cURL command: {err}"))?;
    let mut words = words.into_iter();

    match words.next() {
        Some(first) if first.eq_ignore_ascii_case("curl") => {}
        _ => return Err("Not a cURL command: it should start with `curl`.".into()),
    }

    let mut parsed = Parsed::default();
    let words: Vec<String> = words.collect();
    let mut i = 0;

    while i < words.len() {
        let word = &words[i];
        i += 1;

        if let Some(option) = word.strip_prefix("--") {
            if option.is_empty() {
                continue;
            }
            if let Some((name, value)) = option.split_once('=') {
                long_option(&mut parsed, name, Some(value))?;
            } else {
                let value = words.get(i).map(String::as_str);
                if long_option(&mut parsed, option, value)? {
                    i += 1;
                }
            }
            continue;
        }

        if let Some(flags) = word.strip_prefix('-').filter(|f| !f.is_empty()) {
            // Combined short flags (`-sSL`); the first one that takes a value
            // takes the rest of the word, or the next word.
            for (at, flag) in flags.char_indices() {
                if SHORT_WITH_VALUE.contains(flag) {
                    let attached = &flags[at + flag.len_utf8()..];
                    let value = if attached.is_empty() {
                        let next = words.get(i).map(String::as_str);
                        i += 1;
                        next
                    } else {
                        Some(attached)
                    };
                    short_option(&mut parsed, flag, value)?;
                    break;
                }
                short_option(&mut parsed, flag, None)?;
            }
            continue;
        }

        if parsed.url.is_none() && word != "-" {
            parsed.url = Some(word.clone());
        }
    }

    let raw_url = parsed.url.take().ok_or_else(|| "No URL found in the cURL command".to_string())?;
    let (url, mut params) = split_query(raw_url.trim());

    let has_body = !parsed.data.is_empty() || !parsed.form.is_empty();
    let method_text = match &parsed.method {
        Some(method) => method.clone(),
        None if parsed.head => "HEAD".into(),
        None if parsed.get => "GET".into(),
        None if has_body => "POST".into(),
        None => "GET".into(),
    };
    let method =
        HttpMethod::parse(&method_text).ok_or_else(|| format!("Unsupported method {method_text}"))?;

    let content_type = parsed
        .headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("content-type"))
        .map(|h| h.value.to_ascii_lowercase());

    let mut body = Body::none();

    if parsed.get {
        // -G sends the data as the query string instead of a body.
        for part in parsed.data.drain(..) {
            match part {
                DataPart::Raw(text) => params.extend(pairs(&text)),
                DataPart::Field(name, value) => params.push(KeyValue::new(name, value)),
            }
        }
    } else if !parsed.form.is_empty() {
        body = Body::fields(BodyType::Form, std::mem::take(&mut parsed.form));
        // Our own boundary replaces any the command declared.
        parsed.headers.retain(|h| {
            !(h.name.eq_ignore_ascii_case("content-type")
                && h.value.to_ascii_lowercase().starts_with("multipart/form-data"))
        });
    } else if !parsed.data.is_empty() {
        let any_fields = parsed.data.iter().any(|p| matches!(p, DataPart::Field(..)));
        let urlencoded_type = content_type.as_deref().is_some_and(|t| t.contains("x-www-form-urlencoded"));

        if any_fields && (content_type.is_none() || urlencoded_type) {
            let mut fields = Vec::new();
            for part in parsed.data.drain(..) {
                match part {
                    DataPart::Raw(text) => fields.extend(pairs(&text)),
                    DataPart::Field(name, value) => fields.push(KeyValue::new(name, value)),
                }
            }
            body = Body::fields(BodyType::UrlEncoded, fields);
        } else {
            let text = parsed
                .data
                .drain(..)
                .map(|part| match part {
                    DataPart::Raw(text) => text,
                    DataPart::Field(name, value) => format!("{name}={}", form_encode(&value)),
                })
                .collect::<Vec<_>>()
                .join("&");

            body = match content_type.as_deref() {
                Some(t) if t.contains("json") => Body::text(BodyType::Json, text),
                Some(t) if t.contains("xml") => Body::text(BodyType::Xml, text),
                Some(t) if t.contains("x-www-form-urlencoded") => Body::fields(BodyType::UrlEncoded, pairs(&text)),
                Some(_) => Body::text(BodyType::Text, text),
                None => {
                    let trimmed = text.trim_start();
                    let is_json = (trimmed.starts_with('{') || trimmed.starts_with('['))
                        && serde_json::from_str::<serde_json::Value>(&text).is_ok();
                    if is_json {
                        Body::text(BodyType::Json, text)
                    } else if looks_like_form_pairs(&text) {
                        // curl sends -d data as a urlencoded form unless told otherwise.
                        Body::fields(BodyType::UrlEncoded, pairs(&text))
                    } else {
                        Body::text(BodyType::Text, text)
                    }
                }
            };
        }
    }

    if let Some(scheme) = &parsed.other_scheme
        && parsed.auth.as_ref().is_some_and(|a| a.kind == AuthType::Basic)
    {
        return Err(format!(
            "This command signs in with {scheme}, which api-man doesn't support. Importing it as Basic auth would send the password itself, so nothing was imported. Remove {scheme} and -u to import the rest."
        ));
    }

    Ok(RequestNode {
        method,
        url,
        params,
        headers: parsed.headers,
        body,
        auth: parsed.auth.unwrap_or_else(Auth::inherit),
        ..RequestNode::default()
    })
}
