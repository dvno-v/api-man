//! A small YAML writer for the store's documents, and helpers for reading them.
//!
//! Writing is done by hand rather than through a serializer so the output is
//! exactly what a person would write: plain scalars where they are safe,
//! double quotes only when needed, multi-line strings as `|` literal blocks,
//! and sequences indented under their key. That keeps diffs readable and
//! matches files written by earlier versions of api-man byte for byte.

use serde_json::Value;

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

/// Characters a YAML reader won't take back as written outside a
/// double-quoted escape: controls, the Unicode line and paragraph
/// separators and NEL (line breaks to YAML 1.1), and the non-characters
/// YAML excludes from its printable set (a mid-file BOM, U+FFFE, U+FFFF).
fn needs_escape(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}')
}

/// Multi-line strings become literal blocks when nothing would be lost.
fn use_literal_block(s: &str) -> bool {
    s.contains('\n')
        && s.split('\n').any(|l| !l.is_empty())
        && !s.chars().any(|c| c == '\r' || (needs_escape(c) && c != '\n' && c != '\t'))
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
            '\u{85}' => out.push_str("\\N"),
            '\u{2028}' => out.push_str("\\L"),
            '\u{2029}' => out.push_str("\\P"),
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if needs_escape(c) => out.push_str(&format!("\\u{:04x}", c as u32)),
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
    if s.chars().any(needs_escape) {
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
///
/// Aliases (`*a`) repeat what their anchor (`&a`) holds, so a small file can
/// stand for an enormous document. The parser caps how often aliases are
/// followed, not how much they expand to, so the document is built under a
/// size budget instead: a few times the file's size, which no file api-man
/// writes comes near (it never writes aliases).
pub fn parse(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    let budget = text.len().saturating_mul(4).saturating_add(1 << 20);
    BUDGET.with(|b| b.set(budget));
    // Never reproduce a credential-bearing source line in an error toast.
    let options = serde_saphyr::options! { with_snippet: false };
    let parsed = serde_saphyr::from_str_with_options::<Bounded>(text, options)
        .map(|b| b.0).map_err(|e| e.to_string());
    BUDGET.with(|b| b.set(usize::MAX));
    parsed
}

thread_local! {
    /// Bytes the document being parsed may still grow by.
    static BUDGET: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

/// Spends `n` of the budget, or fails the parse.
fn spend<E: serde::de::Error>(n: usize) -> Result<(), E> {
    BUDGET.with(|b| match b.get().checked_sub(n) {
        Some(left) => {
            b.set(left);
            Ok(())
        }
        None => Err(E::custom("the document expands far beyond its size (aliases?)")),
    })
}

/// A [`Value`] built while counting what it costs. Tags are dropped: the
/// store's documents never use them.
struct Bounded(Value);

impl<'de> serde::Deserialize<'de> for Bounded {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(BoundedVisitor).map(Bounded)
    }
}

struct BoundedVisitor;

impl<'de> serde::de::Visitor<'de> for BoundedVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a YAML value")
    }

    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Value, E> {
        spend(16)?;
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Value, E> {
        spend(16)?;
        Ok(Value::Number(v.into()))
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Value, E> {
        spend(16)?;
        Ok(Value::Number(v.into()))
    }

    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Value, E> {
        spend(16)?;
        Ok(Value::from(v))
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Value, E> {
        spend(16 + v.len())?;
        Ok(Value::String(v.to_string()))
    }

    fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Value, E> {
        spend(16 + v.len())?;
        Ok(Value::String(v))
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
        spend(16)?;
        Ok(Value::Null)
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<Value, E> {
        self.visit_unit()
    }

    fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(BoundedVisitor)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Bounded(item)) = seq.next_element()? {
            spend::<A::Error>(16)?;
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = serde_json::Map::new();
        while let Some((Bounded(k), Bounded(v))) = map.next_entry()? {
            spend::<A::Error>(32)?;
            let key = as_string(&k).ok_or_else(|| serde::de::Error::custom("expected a scalar key"))?;
            out.insert(key, v);
        }
        Ok(Value::Object(out))
    }

    fn visit_enum<A: serde::de::EnumAccess<'de>>(self, data: A) -> Result<Value, A::Error> {
        // A tagged value (`!tag x`): keep the value, drop the tag.
        use serde::de::VariantAccess;
        let (_tag, variant): (String, _) = data.variant()?;
        variant.newtype_variant::<Bounded>().map(|b| b.0)
    }
}

/// Looks up `key` in a mapping value.
pub fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map.get(key).filter(|v| !v.is_null()),
        _ => None,
    }
}

/// Scalars as text (numbers and bools stringified), anything else `None`.
pub fn as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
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
    fn line_separators_and_non_characters_survive_a_round_trip() {
        for s in ["a\u{2028}b", "a\u{2029}b", "a\u{85}b", "mid\u{feff}bom", "\u{fffe}\u{ffff}", "two\nlines\u{2028}here\n"] {
            roundtrip(s);
        }
    }

    #[test]
    fn alias_bombs_are_refused() {
        let mut text = format!("docs: &a \"{}\"\nheaders:\n", "A".repeat(256 * 1024));
        for i in 0..2000 {
            text.push_str(&format!("  h{i}: *a\n"));
        }
        let err = parse(&text).unwrap_err();
        assert!(err.contains("expands"), "{err}");
        // A modest alias still reads.
        let ok = parse("base: &b {x: 1}\nother: *b\n").unwrap();
        assert_eq!(get(&ok, "other"), get(&ok, "base"));
        // And the budget doesn't leak into the next parse.
        assert!(parse(&"- k: v\n".repeat(10)).is_ok());
        assert!(parse("key: first\nkey: second").is_err());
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
        let list = get(&parsed, "list").unwrap().as_array().unwrap();
        assert_eq!(as_string(&list[0]).unwrap(), "one\ntwo");
        assert_eq!(get_string(&list[1], "a").unwrap(), "x\ny\n");
        assert_eq!(get_i64(&list[1], "b"), Some(1));
    }
}
