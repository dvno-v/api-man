//! A tiny HTTP/1.1 origin for tests, covering the response shapes the engine
//! has to handle. One thread per connection, `Connection: close` always.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

pub struct TestServer {
    pub base: String,
}

impl TestServer {
    pub fn start() -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let base = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                thread::spawn(move || {
                    let _ = handle(stream);
                });
            }
        });
        TestServer { base }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }
}

struct Incoming {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Incoming> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();

    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let length = headers.iter().find(|(n, _)| n == "content-length").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Incoming { method, target, headers, body })
}

fn compress(kind: &str, data: &[u8]) -> Vec<u8> {
    use flate2::Compression;
    match kind {
        "gzip" => {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        }
        "deflate" => {
            let mut e = flate2::write::ZlibEncoder::new(Vec::new(), Compression::default());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        }
        _ => {
            let mut out = Vec::new();
            {
                let mut w = brotli::CompressorWriter::new(&mut out, 4096, 5, 22);
                w.write_all(data).unwrap();
            }
            out
        }
    }
}

fn handle(mut stream: TcpStream) -> std::io::Result<()> {
    let req = read_request(&mut stream)?;
    let (path, query) = req.target.split_once('?').unwrap_or((&req.target, ""));
    let json = "application/json";

    let (status, mut headers, body): (u16, Vec<(&str, String)>, Vec<u8>) = match path {
        "/json" => {
            let q = url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "q").map(|(_, v)| v.into_owned());
            let body = serde_json::json!({ "ok": true, "token": "tok-123", "query": q, "users": [{"id": 1}, {"id": 2}] });
            (200, vec![("content-type", json.into())], body.to_string().into_bytes())
        }
        "/echo" => {
            let headers: serde_json::Map<String, serde_json::Value> =
                req.headers.iter().map(|(n, v)| (n.clone(), serde_json::Value::String(v.clone()))).collect();
            let body = serde_json::json!({
                "method": req.method,
                "url": req.target,
                "headers": headers,
                "all_headers": req.headers,
                "body": String::from_utf8_lossy(&req.body),
            });
            (200, vec![("content-type", json.into())], body.to_string().into_bytes())
        }
        "/redirect-other-port" => (307, vec![("location", "http://127.0.0.1:1/echo".into())], vec![]),
        "/redirect" => (302, vec![("location", "/json".into())], vec![]),
        "/redirect-post" => (302, vec![("location", "/echo".into())], vec![]),
        "/loop" => (302, vec![("location", "/loop".into())], vec![]),
        "/binary" => (200, vec![("content-type", "image/png".into())], vec![0x89, 0x50, 0x4e, 0x47]),
        "/slow" => {
            thread::sleep(Duration::from_millis(500));
            (200, vec![], b"late".to_vec())
        }
        "/boom" => (500, vec![("content-type", "text/plain".into())], b"kaboom".to_vec()),
        "/gzip" | "/deflate" | "/br" => {
            let kind = &path[1..];
            let data = serde_json::json!({ "compressed": true, "padding": "x".repeat(200) }).to_string();
            (200, vec![("content-type", json.into()), ("content-encoding", kind.into())], compress(kind, data.as_bytes()))
        }
        "/set-cookie" => (200, vec![("set-cookie", "session=abc123; Path=/".into())], b"ok".to_vec()),
        "/status/401" => (401, vec![("content-type", json.into())], b"{\"error\":\"nope\"}".to_vec()),
        _ => (404, vec![("content-type", "text/plain".into())], b"not found".to_vec()),
    };

    headers.push(("content-length", body.len().to_string()));
    headers.push(("connection", "close".into()));
    let mut out = format!("HTTP/1.1 {status} {}\r\n", crate::http::engine::status_text(status));
    for (name, value) in headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    stream.write_all(out.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()
}
