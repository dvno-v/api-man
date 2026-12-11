//! The network layer. Everything that touches a socket lives here.
//!
//! Redirects are followed by hand rather than by reqwest so the full hop chain
//! can be reported, and so the method/body rewrite on 301/302/303 is explicit.
//! Compression is decoded by hand too, so the response headers shown are the
//! ones the server actually sent.

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cookie_store::CookieStore;
use reqwest::header::{HeaderName, HeaderValue};
use url::Url;

use crate::model::{HttpResponse, RequestSettings, ResponseTiming, SentRequest};

/// Response bodies past this are truncated; the UI cannot usefully show more.
pub const MAX_BODY_BYTES: usize = 25 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RequestError(pub String);

/// A cookie held in the session jar, for display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookieInfo {
    pub domain: String,
    pub path: String,
    pub name: String,
    pub value: String,
    pub expires: Option<String>,
    pub secure: bool,
    pub http_only: bool,
}

/// Owns the HTTP clients (one validating TLS, one not) and the cookie jar.
/// Cheap to clone; clones share connections and cookies.
#[derive(Clone)]
pub struct Engine {
    strict: reqwest::Client,
    insecure: reqwest::Client,
    jar: Arc<Mutex<CookieStore>>,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

fn client(validate_tls: bool) -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .tls_danger_accept_invalid_certs(!validate_tls)
        .pool_idle_timeout(Duration::from_secs(30))
        .build()
        .expect("HTTP client configuration is static and valid")
}

/// The public suffix list (publicsuffix.org), so a response can't set a
/// cookie for all of `com` or `co.uk`. Snapshot in `assets/`; refresh it
/// from https://publicsuffix.org/list/public_suffix_list.dat.
fn suffix_list() -> publicsuffix::List {
    include_str!("../../assets/public_suffix_list.dat").parse().expect("the bundled public suffix list parses")
}

impl Engine {
    pub fn new() -> Self {
        Engine {
            strict: client(true),
            insecure: client(false),
            jar: Arc::new(Mutex::new(CookieStore::new().with_suffix_list(suffix_list()))),
        }
    }

    fn jar(&self) -> std::sync::MutexGuard<'_, CookieStore> {
        self.jar.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Every unexpired cookie in the session jar.
    pub fn cookies(&self) -> Vec<CookieInfo> {
        let jar = self.jar();
        let mut out: Vec<CookieInfo> = jar
            .iter_unexpired()
            .map(|c| CookieInfo {
                domain: c.domain().unwrap_or_default().to_string(),
                path: c.path().unwrap_or("/").to_string(),
                name: c.name().to_string(),
                value: c.value().to_string(),
                expires: c.expires_datetime().map(|t| t.to_string()),
                secure: c.secure().unwrap_or(false),
                http_only: c.http_only().unwrap_or(false),
            })
            .collect();
        out.sort_by(|a, b| a.domain.cmp(&b.domain).then(a.name.cmp(&b.name)));
        out
    }

    pub fn clear_cookies(&self) {
        self.jar().clear();
    }

    pub fn remove_cookie(&self, domain: &str, path: &str, name: &str) {
        self.jar().remove(domain, path, name);
    }

    fn cookie_header_for(&self, url: &Url) -> Option<String> {
        let jar = self.jar();
        let pairs: Vec<String> = jar.get_request_values(url).map(|(n, v)| format!("{n}={v}")).collect();
        (!pairs.is_empty()).then(|| pairs.join("; "))
    }

    fn store_cookies(&self, headers: &reqwest::header::HeaderMap, url: &Url) {
        let mut jar = self.jar();
        for value in headers.get_all(reqwest::header::SET_COOKIE) {
            if let Ok(text) = value.to_str() {
                let _ = jar.parse(text, url);
            }
        }
    }

    /// Sends `sent`, following redirects per `settings`.
    ///
    /// When the cookie jar is on and the request has no Cookie header of its
    /// own, matching cookies are added to `sent` so the caller can show what
    /// really went out.
    pub async fn execute(&self, sent: &mut SentRequest, settings: &RequestSettings) -> Result<HttpResponse, RequestError> {
        let started = Instant::now();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(settings.timeout_ms.max(1));
        move_userinfo(sent);
        let client = if settings.validate_tls { &self.strict } else { &self.insecure };

        let use_jar = settings.cookie_jar && sent.header("cookie").is_none();
        if use_jar
            && let Some(cookies) = Url::parse(&sent.url).ok().and_then(|u| self.cookie_header_for(&u)) {
                sent.set_header("Cookie", &cookies);
            }

        // Keep the gate on every redirect, including 307/308 body replays.
        let mut restricted = settings.access.require_origin || sent.private_url || sent.private_body || sent.credential_query.is_some()
            || !sent.credential_headers.is_empty();
        let mut current = sent.clone();
        let mut redirects = Vec::new();
        let mut hops = 0u32;

        loop {
            let url = Url::parse(&current.url).map_err(|_| RequestError("Not a valid URL".into()))?;
            restricted |= current.headers.iter().any(|(name, _)| crate::credentials::sensitive(name))
                || url.query_pairs().any(|(name, _)| crate::credentials::sensitive(&name))
                || !url.username().is_empty() || url.password().is_some();
            if restricted && let Some(origins) = &settings.access.origins
                && !origins.contains(&url.origin().ascii_serialization()) {
                return Err(RequestError("Destination blocked. Approve its exact origin in Security before sending credentials or script requests.".into()));
            }
            let host = url.host_str().unwrap_or(&current.url).to_string();
            let timeout = || RequestError(format!("Timed out after {} ms waiting for {host}", settings.timeout_ms));

            let request = to_reqwest(client, &current, &url)?;
            let response = match tokio::time::timeout_at(deadline, client.execute(request)).await {
                Err(_) => return Err(timeout()),
                Ok(Err(err)) => return Err(describe_error(err, &host, settings.timeout_ms)),
                Ok(Ok(response)) => response,
            };
            let first_byte_ms = started.elapsed().as_secs_f64() * 1000.0;

            if settings.cookie_jar {
                self.store_cookies(response.headers(), &url);
            }

            let status = response.status().as_u16();
            let location = response.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok());
            if (300..400).contains(&status) && settings.follow_redirects
                && let Some(location) = location {
                    if hops >= settings.max_redirects {
                        return Err(RequestError(format!("Too many redirects (stopped after {hops})")));
                    }
                    let next = url
                        .join(location)
                        .map_err(|_| RequestError(format!("Redirect to an invalid URL: {location}")))?;
                    redirects.push(next.to_string());
                    current = rewrite_for_redirect(&current, status, next.as_str());
                    if use_jar {
                        current.remove_header("cookie");
                        if let Some(cookies) = self.cookie_header_for(&next) {
                            current.set_header("Cookie", &cookies);
                        }
                    }
                    hops += 1;
                    continue;
                }

            let version = version_text(response.version());
            let headers: Vec<(String, String)> = response
                .headers()
                .iter()
                .map(|(n, v)| (n.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
                .collect();

            let (raw, mut truncated) = match tokio::time::timeout_at(deadline, read_body(response)).await {
                Err(_) => return Err(timeout()),
                Ok(Err(err)) => return Err(describe_error(err, &host, settings.timeout_ms)),
                Ok(Ok(read)) => read,
            };

            // Decompressing up to the size cap is CPU work: done on the blocking
            // pool, so other requests on this worker aren't held up.
            let encoding = headers.iter().find(|(n, _)| n == "content-encoding").map(|(_, v)| v.clone());
            let content_type = headers.iter().find(|(n, _)| n == "content-type").map(|(_, v)| v.clone());
            let (body, cut, is_text) = tokio::task::spawn_blocking(move || {
                let (body, cut) = decompress(raw, encoding.as_deref());
                let is_text = is_textual(content_type.as_deref(), &body);
                (body, cut, is_text)
            })
            .await
            .map_err(|e| RequestError(format!("Could not decode the response: {e}")))?;
            truncated |= cut;

            return Ok(HttpResponse {
                status,
                status_text: status_text(status),
                version,
                headers,
                body_size: body.len(),
                body: Arc::new(body),
                is_text,
                truncated,
                timing: ResponseTiming { total_ms: started.elapsed().as_secs_f64() * 1000.0, first_byte_ms },
                redirects,
            });
        }
    }
}

fn version_text(version: reqwest::Version) -> String {
    match version {
        reqwest::Version::HTTP_09 => "HTTP/0.9",
        reqwest::Version::HTTP_10 => "HTTP/1.0",
        reqwest::Version::HTTP_11 => "HTTP/1.1",
        reqwest::Version::HTTP_2 => "HTTP/2",
        reqwest::Version::HTTP_3 => "HTTP/3",
        _ => "HTTP",
    }
    .to_string()
}

fn to_reqwest(client: &reqwest::Client, sent: &SentRequest, url: &Url) -> Result<reqwest::Request, RequestError> {
    let method = reqwest::Method::from_bytes(sent.method.as_bytes())
        .map_err(|_| RequestError(format!("Invalid method {}", sent.method)))?;
    let mut builder = client.request(method, url.clone());
    let mut has_encoding = false;
    for (name, value) in &sent.headers {
        let header_name = HeaderName::from_bytes(name.trim().as_bytes())
            .map_err(|_| RequestError(format!("Invalid header name \u{201c}{name}\u{201d}")))?;
        // Bytes, not str: a value like "Zoë" is sent as UTF-8, as curl and
        // Postman do, rather than refused. Only line breaks are invalid.
        let header_value = HeaderValue::from_bytes(value.as_bytes())
            .map_err(|_| RequestError(format!("Invalid value for header {name}: it can't contain line breaks")))?;
        has_encoding |= header_name == reqwest::header::ACCEPT_ENCODING;
        builder = builder.header(header_name, header_value);
    }
    // Ask for compression unless the caller spoke for itself; it is decoded below.
    if !has_encoding {
        builder = builder.header(reqwest::header::ACCEPT_ENCODING, "gzip, deflate, br");
    }
    if let Some(body) = &sent.body {
        builder = builder.body(body.as_ref().clone());
    }
    builder.build().map_err(|e| RequestError(format!("Could not build the request: {e}")))
}

async fn read_body(mut response: reqwest::Response) -> Result<(Vec<u8>, bool), reqwest::Error> {
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        let room = MAX_BODY_BYTES - out.len();
        if chunk.len() > room {
            out.extend_from_slice(&chunk[..room]);
            return Ok((out, true));
        }
        out.extend_from_slice(&chunk);
    }
    Ok((out, false))
}

/// A 303, or a 301/302 on POST, becomes a bodyless GET, matching browsers.
fn rewrite_for_redirect(sent: &SentRequest, status: u16, location: &str) -> SentRequest {
    let drops_body = status == 303 || ((status == 301 || status == 302) && sent.method == "POST");
    let mut next = SentRequest { url: location.to_string(), ..sent.clone() };
    if drops_body {
        next.method = "GET".into();
        next.body = None;
        next.remove_header("content-type");
        next.remove_header("content-length");
    }
    // Credentials go only to the origin they were meant for: a different
    // scheme (an https -> http downgrade included), host, or port drops them.
    // Cookies from the jar are added back per its own domain rules.
    // So do headers the auth put a key in, and any whose name says it holds
    // one (X-Api-Key, X-Auth-Token, X-Session-Id, ...).
    let same_origin = origin(&sent.url).is_some_and(|from| origin(location) == Some(from));
    if !same_origin {
        for name in ["authorization", "proxy-authorization", "cookie"].iter().map(|n| n.to_string()).chain(sent.credential_headers.clone()) {
            next.remove_header(&name);
        }
        next.headers.retain(|(name, _)| !names_a_credential(name));
        next.credential_headers.clear();
    }
    next
}

/// True for a header name that says it carries a credential.
fn names_a_credential(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["auth", "token", "secret", "password", "passwd", "session", "api-key", "apikey", "api_key", "x-key", "signature", "credential"]
        .iter()
        .any(|word| name.contains(word))
        || name.ends_with("-key")
}

/// A URL's `user:password@` moves into a Basic `Authorization` header (unless
/// there is one), so it's sent once and shows in what was sent. Left in the
/// URL, the client added a second, hidden Authorization header.
fn move_userinfo(sent: &mut SentRequest) {
    let Ok(mut url) = Url::parse(&sent.url) else { return };
    if url.username().is_empty() && url.password().is_none() {
        return;
    }
    let decode = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned();
    let pair = format!("{}:{}", decode(url.username()), decode(url.password().unwrap_or("")));
    if sent.header("authorization").is_none() {
        use base64::Engine as _;
        sent.set_header("Authorization", &format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(pair)));
    }
    let _ = url.set_username("");
    let _ = url.set_password(None);
    sent.url = url.to_string();
}

/// Scheme, host, and port (the scheme's default if none is written).
fn origin(url: &str) -> Option<(String, String, u16)> {
    let url = Url::parse(url).ok()?;
    Some((url.scheme().to_string(), url.host_str()?.to_ascii_lowercase(), url.port_or_known_default()?))
}

/// Decodes `content-encoding`, outermost first. Returns the body and whether
/// it was cut at the size cap. Unknown or malformed encodings hand back the raw bytes.
fn decompress(raw: Vec<u8>, encoding: Option<&str>) -> (Vec<u8>, bool) {
    let Some(encoding) = encoding else { return (raw, false) };
    let steps: Vec<String> = encoding
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "identity")
        .collect();

    let mut out = raw.clone();
    let mut truncated = false;
    for step in steps.iter().rev() {
        let limit = MAX_BODY_BYTES as u64 + 1;
        let mut decoded = Vec::new();
        let ok = match step.as_str() {
            "gzip" | "x-gzip" => flate2::read::MultiGzDecoder::new(&out[..]).take(limit).read_to_end(&mut decoded).is_ok(),
            "br" => brotli::Decompressor::new(&out[..], 64 * 1024).take(limit).read_to_end(&mut decoded).is_ok(),
            "deflate" => {
                // Some servers send raw deflate despite the name; try both.
                flate2::read::ZlibDecoder::new(&out[..]).take(limit).read_to_end(&mut decoded).is_ok() || {
                    decoded.clear();
                    flate2::read::DeflateDecoder::new(&out[..]).take(limit).read_to_end(&mut decoded).is_ok()
                }
            }
            _ => return (out, truncated),
        };
        if !ok {
            return (raw, false);
        }
        if decoded.len() > MAX_BODY_BYTES {
            decoded.truncate(MAX_BODY_BYTES);
            truncated = true;
        }
        out = decoded;
    }
    (out, truncated)
}

/// Content types shown as text. No type at all: text if the bytes are UTF-8.
pub fn is_textual(content_type: Option<&str>, body: &[u8]) -> bool {
    let Some(ct) = content_type else { return std::str::from_utf8(body).is_ok() };
    let ct = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    ct.starts_with("text/")
        || ct.ends_with("+json")
        || ct.ends_with("+xml")
        || matches!(
            ct.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/ecmascript"
                | "application/x-www-form-urlencoded"
                | "application/graphql"
                | "application/x-ndjson"
                | "application/yaml"
                | "application/x-yaml"
                | "application/toml"
                | "application/csv"
                | "image/svg+xml"
        )
        || (ct.is_empty() && std::str::from_utf8(body).is_ok())
}

/// Turns low-level failures into something a person can act on.
fn describe_error(err: reqwest::Error, host: &str, timeout_ms: u64) -> RequestError {
    use std::io::ErrorKind;
    let err = err.without_url();
    if err.is_timeout() {
        return RequestError(format!("Timed out after {timeout_ms} ms waiting for {host}"));
    }
    let mut chain = Vec::new();
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(&err);
    let mut socket_error = None;
    while let Some(e) = source {
        if let Some(io) = e.downcast_ref::<std::io::Error>() {
            socket_error = Some(io.kind());
        }
        chain.push(e.to_string());
        source = e.source();
    }
    let all = chain.join(": ").to_ascii_lowercase();

    let message = if all.contains("dns error") || all.contains("failed to lookup") || all.contains("name or service not known") || all.contains("no such host") {
        format!("Could not resolve host {host}")
    } else if socket_error == Some(ErrorKind::ConnectionRefused) || all.contains("connection refused") || all.contains("actively refused") {
        format!("Connection refused by {host}")
    } else if socket_error == Some(ErrorKind::ConnectionReset) || all.contains("connection reset") {
        format!("Connection reset by {host}")
    } else if all.contains("certificate") || all.contains("unknownissuer") || all.contains("invalid peer") {
        format!("TLS certificate for {host} is not trusted. Check the hostname and the server's certificate chain.")
    } else if all.contains("tls") || all.contains("handshake") {
        format!("TLS handshake with {host} failed: {}", chain.last().cloned().unwrap_or_default())
    } else {
        // The outermost reqwest message is generic; the innermost cause is the useful part.
        let detail = chain.last().cloned().unwrap_or_else(|| err.to_string());
        format!("Request to {host} failed: {detail}")
    };
    RequestError(message)
}

pub fn status_text(status: u16) -> String {
    let known = match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        418 => "I'm a Teapot",
        422 => "Unprocessable Entity",
        423 => "Locked",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => match status {
            500.. => "Server Error",
            400.. => "Client Error",
            300.. => "Redirect",
            200.. => "Success",
            _ => "Informational",
        },
    };
    known.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testserver::TestServer;

    fn get(url: &str) -> SentRequest {
        SentRequest { method: "GET".into(), url: url.into(), ..SentRequest::default() }
    }

    async fn run(sent: SentRequest, settings: &RequestSettings) -> Result<HttpResponse, RequestError> {
        let mut sent = sent;
        Engine::new().execute(&mut sent, settings).await
    }

    fn json(response: &HttpResponse) -> serde_json::Value {
        serde_json::from_slice(&response.body).unwrap()
    }

    fn with_headers(url: &str, headers: &[(&str, &str)]) -> SentRequest {
        SentRequest { method: "GET".into(), url: url.into(), headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(), ..SentRequest::default() }
    }

    #[test]
    fn an_api_key_header_stays_with_its_origin() {
        let mut sent = with_headers("https://a.test/x", &[("Api-Token", "k1"), ("X-Api-Key", "k2"), ("X-Auth-Token", "k3"), ("X-Session-Id", "k4"), ("Accept", "*/*"), ("X-Request-Id", "r")]);
        sent.credential_headers = vec!["Api-Token".into()];
        let elsewhere = rewrite_for_redirect(&sent, 302, "https://evil.test/");
        let names: Vec<&str> = elsewhere.headers.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Accept", "X-Request-Id"]);
        assert!(elsewhere.credential_headers.is_empty());
        let same = rewrite_for_redirect(&sent, 302, "https://a.test/y");
        assert_eq!(same.headers.len(), 6);
    }

    #[tokio::test]
    async fn a_password_in_the_url_is_sent_once_and_shown() {
        let server = TestServer::start();
        let url = server.url("/echo").replace("http://", "http://al%40ice:p%3Ass@");
        let mut sent = get(&url);
        let r = Engine::new().execute(&mut sent, &RequestSettings::default()).await.unwrap();
        let echo = json(&r);
        let auths: Vec<_> = echo["all_headers"].as_array().unwrap().iter().filter(|h| h[0] == "authorization").collect();
        assert_eq!(auths.len(), 1, "{echo}");
        assert_eq!(auths[0][1], "Basic YWxAaWNlOnA6c3M=", "al@ice:p:ss");
        assert_eq!(sent.header("authorization"), Some("Basic YWxAaWNlOnA6c3M="), "what was sent shows it");
        assert!(!sent.url.contains('@'));

        // A header of the request's own wins, still sent once.
        let mut sent = with_headers(&url, &[("Authorization", "Bearer mine")]);
        let r = Engine::new().execute(&mut sent, &RequestSettings::default()).await.unwrap();
        let echo = json(&r);
        let auths: Vec<_> = echo["all_headers"].as_array().unwrap().iter().filter(|h| h[0] == "authorization").collect();
        assert_eq!(auths.len(), 1, "{echo}");
        assert_eq!(auths[0][1], "Bearer mine");
    }

    #[tokio::test]
    async fn a_header_value_outside_ascii_is_sent_as_utf8() {
        let server = TestServer::start();
        let r = run(with_headers(&server.url("/echo"), &[("X-Name", "Zoë 東京")]), &RequestSettings::default()).await.unwrap();
        assert_eq!(json(&r)["headers"]["x-name"], "Zoë 東京");
        let err = run(with_headers(&server.url("/echo"), &[("X-Name", "a\r\nX-Evil: 1")]), &RequestSettings::default()).await.unwrap_err();
        assert!(err.0.contains("line breaks"), "{}", err.0);
    }

    #[test]
    fn redirects_keep_credentials_only_within_the_origin() {
        let creds = [("Authorization", "Bearer t"), ("Proxy-Authorization", "Basic p"), ("Cookie", "sid=1"), ("X-Other", "kept")];
        let keeps = |from: &str, to: &str| {
            let next = rewrite_for_redirect(&with_headers(from, &creds), 302, to);
            (next.header("authorization").is_some(), next.header("cookie").is_some(), next.header("proxy-authorization").is_some(), next.header("x-other").is_some())
        };
        assert_eq!(keeps("https://a.test/x", "https://a.test/y"), (true, true, true, true));
        assert_eq!(keeps("http://a.test/x", "http://A.TEST:80/y"), (true, true, true, true), "default port, any case");
        assert_eq!(keeps("https://a.test/x", "https://a.test:8443/y"), (false, false, false, true), "another port");
        assert_eq!(keeps("https://a.test/x", "http://a.test/y"), (false, false, false, true), "a downgrade to http");
        assert_eq!(keeps("https://a.test/x", "https://b.test/y"), (false, false, false, true), "another host");
    }

    #[test]
    fn a_cookie_for_a_public_suffix_is_refused() {
        let engine = Engine::new();
        let from = Url::parse("https://shop.example.com/").unwrap();
        let mut headers = reqwest::header::HeaderMap::new();
        for value in ["wide=1; Domain=com", "uk=1; Domain=co.uk", "mine=1; Domain=example.com"] {
            headers.append(reqwest::header::SET_COOKIE, value.parse().unwrap());
        }
        engine.store_cookies(&headers, &from);
        let names: Vec<_> = engine.cookies().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["mine"]);
        assert_eq!(engine.cookie_header_for(&Url::parse("https://other.com/").unwrap()), None);
        assert_eq!(engine.cookie_header_for(&Url::parse("https://api.example.com/").unwrap()).as_deref(), Some("mine=1"));
    }

    #[tokio::test]
    async fn returns_status_headers_body_and_timing() {
        let server = TestServer::start();
        let r = run(get(&server.url("/json?q=hi")), &RequestSettings::default()).await.unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.status_text, "OK");
        assert_eq!(r.header("content-type"), Some("application/json"));
        assert_eq!(json(&r)["query"], "hi");
        assert!(r.is_text);
        assert!(r.timing.total_ms >= r.timing.first_byte_ms);
        assert_eq!(r.version, "HTTP/1.1");
    }

    #[tokio::test]
    async fn sends_body_and_headers() {
        let server = TestServer::start();
        let sent = SentRequest {
            method: "POST".into(),
            url: server.url("/echo"),
            headers: vec![("X-Test".into(), "yes".into()), ("Content-Type".into(), "text/plain".into())],
            body: Some(Arc::new(b"hello".to_vec())),
            ..SentRequest::default()
        };
        let r = run(sent, &RequestSettings::default()).await.unwrap();
        let echo = json(&r);
        assert_eq!(echo["method"], "POST");
        assert_eq!(echo["headers"]["x-test"], "yes");
        assert_eq!(echo["body"], "hello");
        assert_eq!(echo["headers"]["accept-encoding"], "gzip, deflate, br");
    }

    #[tokio::test]
    async fn protected_redirect_and_jar_use_the_destination_policy() {
        let server = TestServer::start();
        let engine = Engine::new();
        let mut settings = RequestSettings::default();
        settings.access.origins = Some(vec![server.base.clone()]);
        let mut r = get(&server.url("/redirect-other-port"));
        r.set_header("Authorization", "Bearer dummy");
        let err = engine.execute(&mut r, &settings).await.unwrap_err();
        assert!(err.0.contains("Destination blocked"));
        engine.execute(&mut get(&server.url("/set-cookie")), &settings).await.unwrap();
        settings.access.origins = Some(vec![]);
        let err = engine.execute(&mut get(&server.url("/echo")), &settings).await.unwrap_err();
        assert!(err.0.contains("Destination blocked"));
    }

    #[tokio::test]
    async fn follows_redirects_and_reports_hops() {
        let server = TestServer::start();
        let r = run(get(&server.url("/redirect")), &RequestSettings::default()).await.unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.redirects, vec![server.url("/json")]);
    }

    #[tokio::test]
    async fn redirected_post_becomes_bodyless_get() {
        let server = TestServer::start();
        let sent = SentRequest {
            method: "POST".into(),
            url: server.url("/redirect-post"),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: Some(Arc::new(b"{}".to_vec())),
            ..SentRequest::default()
        };
        let echo = json(&run(sent, &RequestSettings::default()).await.unwrap());
        assert_eq!(echo["method"], "GET");
        assert_eq!(echo["body"], "");
        assert!(echo["headers"].get("content-type").is_none());
    }

    #[tokio::test]
    async fn stays_put_without_following() {
        let server = TestServer::start();
        let settings = RequestSettings { follow_redirects: false, ..RequestSettings::default() };
        let r = run(get(&server.url("/redirect")), &settings).await.unwrap();
        assert_eq!(r.status, 302);
        assert!(r.redirects.is_empty());
    }

    #[tokio::test]
    async fn gives_up_on_a_loop() {
        let server = TestServer::start();
        let settings = RequestSettings { max_redirects: 3, ..RequestSettings::default() };
        let err = run(get(&server.url("/loop")), &settings).await.unwrap_err();
        assert_eq!(err.0, "Too many redirects (stopped after 3)");
    }

    #[tokio::test]
    async fn binary_bodies_are_flagged() {
        let server = TestServer::start();
        let r = run(get(&server.url("/binary")), &RequestSettings::default()).await.unwrap();
        assert!(!r.is_text);
        assert_eq!(r.body.as_slice(), &[0x89, 0x50, 0x4e, 0x47]);
    }

    #[tokio::test]
    async fn a_500_is_a_response_not_an_error() {
        let server = TestServer::start();
        let r = run(get(&server.url("/boom")), &RequestSettings::default()).await.unwrap();
        assert_eq!(r.status, 500);
        assert_eq!(r.text(), "kaboom");
    }

    #[tokio::test]
    async fn timeouts_are_plain_language() {
        let server = TestServer::start();
        let settings = RequestSettings { timeout_ms: 100, ..RequestSettings::default() };
        let err = run(get(&server.url("/slow")), &settings).await.unwrap_err();
        assert!(err.0.starts_with("Timed out after 100 ms waiting for 127.0.0.1"), "{}", err.0);
    }

    #[tokio::test]
    async fn refused_and_unresolvable_hosts() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let err = run(get(&format!("http://127.0.0.1:{port}/")), &RequestSettings::default()).await.unwrap_err();
        assert_eq!(err.0, "Connection refused by 127.0.0.1");
        let err = run(get("http://does-not-exist.invalid/"), &RequestSettings::default()).await.unwrap_err();
        assert_eq!(err.0, "Could not resolve host does-not-exist.invalid");
    }

    #[tokio::test]
    async fn decodes_compressed_bodies_and_reports_decoded_size() {
        let server = TestServer::start();
        for path in ["/gzip", "/deflate", "/br"] {
            let r = run(get(&server.url(path)), &RequestSettings::default()).await.unwrap();
            assert_eq!(json(&r)["compressed"], true, "{path}");
            assert_eq!(r.body_size, r.body.len());
            assert!(r.header("content-encoding").is_some());
        }
    }

    #[tokio::test]
    async fn the_cookie_jar_carries_cookies_between_requests() {
        let server = TestServer::start();
        let engine = Engine::new();
        let settings = RequestSettings::default();
        let mut first = get(&server.url("/set-cookie"));
        engine.execute(&mut first, &settings).await.unwrap();
        assert_eq!(engine.cookies().len(), 1);

        let mut second = get(&server.url("/echo"));
        let r = engine.execute(&mut second, &settings).await.unwrap();
        assert_eq!(json(&r)["headers"]["cookie"], "session=abc123");
        assert_eq!(second.header("cookie"), Some("session=abc123"), "sent request should show the cookie");

        engine.clear_cookies();
        let mut third = get(&server.url("/echo"));
        let r = engine.execute(&mut third, &settings).await.unwrap();
        assert!(json(&r)["headers"].get("cookie").is_none());
    }

    #[test]
    fn status_text_names_and_classifies() {
        assert_eq!(status_text(200), "OK");
        assert_eq!(status_text(418), "I'm a Teapot");
        assert_eq!(status_text(299), "Success");
        assert_eq!(status_text(599), "Server Error");
        assert_eq!(status_text(499), "Client Error");
    }

    #[test]
    fn textual_detection() {
        assert!(is_textual(Some("application/json; charset=utf-8"), b"{}"));
        assert!(is_textual(Some("application/problem+json"), b"{}"));
        assert!(is_textual(None, b"plain"));
        assert!(!is_textual(None, &[0xff, 0xfe, 0x00]));
        assert!(!is_textual(Some("image/png"), b"x"));
    }
}
