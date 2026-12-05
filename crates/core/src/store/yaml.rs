//! A small YAML writer for the store's documents, and helpers for reading them.
//!
//! Writing is done by hand rather than through a serializer so the output is
//! exactly what a person would write: plain scalars where they are safe,
//! double quotes only when needed, multi-line strings as `|` literal blocks,
//! and sequences indented under their key. That keeps diffs readable and
//! matches files written by earlier versions of api-man byte for byte.

use serde_yaml_ng::Value;

/// A document node. Maps keep insertion order, which is the on-disk order.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Str(String),
    Int(i64),
    Bool(bool),
    Map(Vec<(String, Node)>),
    Seq(Vec<Node>),
}

impl Node {
    pub fn str(value: impl Into<String>) -> Node {
        Node::Str(value.into())
    }
}

/// Builds a map node fluently, skipping `None` values.
#[derive(Default)]
pub struct MapBuilder(Vec<(String, Node)>);

impl MapBuilder {
    pub fn new() -> Self {
        MapBuilder(Vec::new())
    }

    pub fn put(mut self, key: &str, value: Node) -> Self {
        self.0.push((key.to_string(), value));
        self
    }

    pub fn put_opt(mut self, key: &str, value: Option<Node>) -> Self {
        if let Some(value) = value {
            self.0.push((key.to_string(), value));
        }
        self
    }

    /// Adds `key: value` only when the string is non-empty.
    pub fn put_str(self, key: &str, value: &str) -> Self {
        if value.is_empty() { self } else { self.put(key, Node::str(value)) }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn build(self) -> Node {
        Node::Map(self.0)
    }
}

/// Serializes a document. The top level is normally a map.
pub fn emit(doc: &Node) -> String {
    let mut out = String::new();
    match doc {
        Node::Map(entries) if !entries.is_empty() => emit_map(entries, 0, &mut out),
        Node::Seq(items) if !items.is_empty() => emit_seq(items, 0, &mut out),
        other => {
            out.push_str(&inline_scalar(other));
            out.push('\n');
        }
    }
    out
}

fn pad(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push(' ');
    }
}

fn emit_map(entries: &[(String, Node)], indent: usize, out: &mut String) {
    for (i, (key, value)) in entries.iter().enumerate() {
        // The first entry of a map inside a sequence item shares the dash's line.
        if i > 0 || !out.ends_with("- ") {
            pad(out, indent);
        }
        out.push_str(&scalar_text(key));
        out.push(':');
        emit_value(value, indent, out);
    }
}

fn emit_seq(items: &[Node], indent: usize, out: &mut String) {
    for item in items {
        pad(out, indent);
        out.push_str("- ");
        match item {
            Node::Map(entries) if !entries.is_empty() => emit_map(entries, indent + 2, out),
            Node::Seq(inner) if !inner.is_empty() => {
                out.push('\n');
                emit_seq(inner, indent + 2, out);
            }
            Node::Str(s) if use_literal_block(s) => {
                out.pop(); // "- |" rather than "-  |"
                emit_value(item, indent, out);
                let _ = s;
            }
            other => {
                out.push_str(&inline_scalar(other));
                out.push('\n');
            }
        }
    }
}

/// Writes what follows `key:` (or `-`), including the line break.
fn emit_value(value: &Node, indent: usize, out: &mut String) {
    match value {
        Node::Map(entries) if !entries.is_empty() => {
            out.push('\n');
            emit_map(entries, indent + 2, out);
        }
        Node::Seq(items) if !items.is_empty() => {
            out.push('\n');
            emit_seq(items, indent + 2, out);
        }
        Node::Str(s) if use_literal_block(s) => {
            out.push_str(" |");
            out.push_str(&block_header(s));
            out.push('\n');
            let body = s.strip_suffix('\n').unwrap_or(s);
            let body = body.trim_end_matches('\n');
            for line in body.split('\n') {
                if !line.is_empty() {
                    pad(out, indent + 2);
                    out.push_str(line);
                }
                out.push('\n');
            }
            // Keep-chomping: the extra trailing newlines are empty lines.
            let trailing = s.len() - s.trim_end_matches('\n').len();
            for _ in 1..trailing {
                out.push('\n');
            }
        }
        other => {
            out.push(' ');
            out.push_str(&inline_scalar(other));
            out.push('\n');
        }
    }
}

fn block_header(s: &str) -> String {
    let mut header = String::new();
    // An explicit indentation indicator is needed when content starts with a space.
    let first = s.split('\n').find(|l| !l.is_empty()).unwrap_or("");
    if first.starts_with(' ') || first.starts_with('\t') {
        header.push('2');
    }
    let trailing = s.len() - s.trim_end_matches('\n').len();
    match trailing {
        0 => header.push('-'),
        1 => {}
        _ => header.push('+'),
    }
    header
}

/// Multi-line strings become literal blocks when nothing would be lost.
fn use_literal_block(s: &str) -> bool {
    s.contains('\n')
        && s.split('\n').any(|l| !l.is_empty())
        && !s.chars().any(|c| c == '\r' || (c.is_control() && c != '\n' && c != '\t'))
}

fn inline_scalar(node: &Node) -> String {
    match node {
        Node::Str(s) => scalar_text(s),
        Node::Int(n) => n.to_string(),
        Node::Bool(b) => b.to_string(),
        Node::Map(_) => "{}".to_string(),
        Node::Seq(_) => "[]".to_string(),
    }
}

/// A string as a plain scalar when that reads back identically, else double-quoted.
pub fn scalar_text(s: &str) -> String {
    if is_plain_safe(s) { s.to_string() } else { double_quoted(s) }
}

fn double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_plain_safe(s: &str) -> bool {
    if s.is_empty() || s.trim() != s {
        return false;
    }
    if s.chars().any(|c| c.is_control()) {
        return false;
    }
    let mut chars = s.chars();
    let first = chars.next().unwrap_or(' ');
    let second = chars.next();
    if "[]{},#&*!|>'\"%@`".contains(first) {
        return false;
    }
    if "-?:".contains(first) && (second.is_none() || second == Some(' ')) {
        return false;
    }
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') {
        return false;
    }
    if s.starts_with("---") || s.starts_with("...") {
        return false;
    }
    !looks_like_non_string(s)
}

/// True for text a YAML parser would read as a bool, null, or number.
fn looks_like_non_string(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "yes" | "no" | "on" | "off" | "y" | "n" | "null" | "~"
    ) {
        return true;
    }
    if matches!(lower.as_str(), ".inf" | "-.inf" | "+.inf" | ".nan") {
        return true;
    }
    let body = s.strip_prefix(['-', '+']).unwrap_or(s);
    if let Some(hex) = body.strip_prefix("0x") {
        return !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    if let Some(oct) = body.strip_prefix("0o") {
        return !oct.is_empty() && oct.chars().all(|c| ('0'..='7').contains(&c));
    }
    // Decimal ints and floats, including `.5`, `1.`, and exponents; `_` separators too.
    let cleaned: String = body.chars().filter(|&c| c != '_').collect();
    let (mantissa, exponent) = match cleaned.find(['e', 'E']) {
        Some(at) => (&cleaned[..at], Some(&cleaned[at + 1..])),
        None => (cleaned.as_str(), None),
    };
    let mut digits = 0;
    let mut dots = 0;
    for c in mantissa.chars() {
        match c {
            '0'..='9' => digits += 1,
            '.' => dots += 1,
            _ => return false,
        }
    }
    if digits == 0 || dots > 1 {
        return false;
    }
    match exponent {
        None => true,
        Some(exp) => {
            let exp = exp.strip_prefix(['-', '+']).unwrap_or(exp);
            !exp.is_empty() && exp.chars().all(|c| c.is_ascii_digit())
        }
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Parses a YAML document; an empty document is `Null`.
pub fn parse(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_yaml_ng::from_str::<Value>(text).map_err(|e| e.to_string())
}

/// Looks up `key` in a mapping value.
pub fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Mapping(map) => map.get(key).filter(|v| !v.is_null()),
        _ => None,
    }
}

/// Scalars as text (numbers and bools stringified), anything else `None`.
pub fn as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Tagged(t) => as_string(&t.value),
        _ => None,
    }
}

pub fn get_string(value: &Value, key: &str) -> Option<String> {
    get(value, key).and_then(as_string)
}

pub fn get_i64(value: &Value, key: &str) -> Option<i64> {
    match get(value, key)? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(s: &str) {
        let doc = Node::Map(vec![("k".into(), Node::str(s))]);
        let text = emit(&doc);
        let parsed = parse(&text).unwrap_or_else(|e| panic!("{e}\n---\n{text}"));
        assert_eq!(get_string(&parsed, "k").as_deref(), Some(s), "emitted:\n{text}");
    }

    #[test]
    fn scalars_survive_a_round_trip() {
        for s in [
            "plain",
            "{{baseUrl}}/users",
            "2",
            "1.5",
            "1e3",
            "0x1f",
            "true",
            "No",
            "null",
            "~",
            "",
            " padded ",
            "a: b",
            "a #b",
            "trailing:",
            "- item",
            "-flag",
            "?",
            "'quoted'",
            "\"double\"",
            "back\\slash",
            "tab\there",
            "res.code === 200",
            "res.json().users.length === 2",
            "pm.test(\"x\", () => {})",
            "@at",
            "%pct",
            "*star",
            "&amp",
            "!bang",
            "|pipe",
            ">gt",
            "`tick`",
            "ünïcödé ✓",
            "---",
            "a\r\nb",
            "line1\nline2",
            "line1\nline2\n",
            "line1\nline2\n\n\n",
            "  indented first\nsecond",
            "\nleading blank\nx",
            "trailing spaces  \nnext",
            "with\ttab\nline",
            "a\n\nb",
        ] {
            roundtrip(s);
        }
    }

    #[test]
    fn writes_the_familiar_shape() {
        let doc = MapBuilder::new()
            .put("name", Node::str("List Users"))
            .put("seq", Node::Int(0))
            .put("url", Node::str("{{baseUrl}}/users"))
            .put("params", Node::Map(vec![("limit".into(), Node::str("2"))]))
            .put(
                "headers",
                Node::Seq(vec![Node::Map(vec![
                    ("name".into(), Node::str("Accept")),
                    ("value".into(), Node::str("application/json")),
                    ("enabled".into(), Node::Bool(false)),
                ])]),
            )
            .put("asserts", Node::Seq(vec![Node::str("res.code === 200")]))
            .put("scripts", Node::Map(vec![("post".into(), Node::str("a()\nb()\n"))]))
            .build();
        let text = emit(&doc);
        assert_eq!(
            text,
            "name: List Users\nseq: 0\nurl: \"{{baseUrl}}/users\"\nparams:\n  limit: \"2\"\nheaders:\n  - name: Accept\n    value: application/json\n    enabled: false\nasserts:\n  - res.code === 200\nscripts:\n  post: |\n    a()\n    b()\n"
        );
    }

    #[test]
    fn literal_blocks_inside_sequences() {
        let doc = Node::Map(vec![(
            "list".into(),
            Node::Seq(vec![
                Node::str("one\ntwo"),
                Node::Map(vec![("a".into(), Node::str("x\ny\n")), ("b".into(), Node::Int(1))]),
            ]),
        )]);
        let text = emit(&doc);
        let parsed = parse(&text).unwrap();
        let list = get(&parsed, "list").unwrap().as_sequence().unwrap();
        assert_eq!(as_string(&list[0]).unwrap(), "one\ntwo");
        assert_eq!(get_string(&list[1], "a").unwrap(), "x\ny\n");
        assert_eq!(get_i64(&list[1], "b"), Some(1));
    }
}
