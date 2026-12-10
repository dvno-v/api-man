//! A code editor and viewer: syntax highlighting for JSON, JavaScript, and
//! XML/HTML, line numbers in the gutter, and a cache so a large body is only
//! tokenized once.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use std::ops::Range;

use egui::text::{ByteIndex, CCursor, LayoutJob, LayoutSection, TextFormat};
use egui::{Color32, CornerRadius, Galley, Id, Pos2, Rect, Stroke, TextBuffer, TextEdit, Ui, vec2};

use crate::theme::{self, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Json,
    JavaScript,
    Xml,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Plain,
    Key,
    Str,
    Num,
    Keyword,
    Builtin,
    Punct,
    Comment,
    Tag,
    Attr,
}

fn color(tok: Tok, p: &Palette) -> Color32 {
    match tok {
        Tok::Plain => p.text,
        Tok::Key => p.blue,
        Tok::Str => p.green,
        Tok::Num => p.amber,
        Tok::Keyword => p.violet,
        Tok::Builtin => p.blue,
        Tok::Punct => p.text_dim,
        Tok::Comment => p.text_faint,
        Tok::Tag => p.rose,
        Tok::Attr => p.amber,
    }
}

/// Splits `text` into coloured spans. Spans cover the text exactly, in order.
pub fn tokenize(text: &str, lang: Lang) -> Vec<(std::ops::Range<usize>, Tok)> {
    match lang {
        Lang::Json => tokenize_json(text),
        Lang::JavaScript => tokenize_js(text),
        Lang::Xml => tokenize_xml(text),
        Lang::Plain => vec![(0..text.len(), Tok::Plain)],
    }
}

fn push(out: &mut Vec<(std::ops::Range<usize>, Tok)>, range: std::ops::Range<usize>, tok: Tok) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.1 == tok && last.0.end == range.start {
            last.0.end = range.end;
            return;
        }
    out.push((range, tok));
}

/// Index just past a quoted string starting at `start` (which holds the quote).
fn string_end(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b if b == quote => return i + 1,
            b'\n' if quote != b'`' => return i,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn tokenize_json(text: &str) -> Vec<(std::ops::Range<usize>, Tok)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let start = i;
        match b {
            b'"' => {
                i = string_end(bytes, i, b'"');
                let mut j = i;
                while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    j += 1;
                }
                let tok = if j < bytes.len() && bytes[j] == b':' { Tok::Key } else { Tok::Str };
                push(&mut out, start..i, tok);
            }
            b'-' | b'0'..=b'9' => {
                i += 1;
                while i < bytes.len() && matches!(bytes[i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                    i += 1;
                }
                push(&mut out, start..i, Tok::Num);
            }
            b'{' | b'}' | b'[' | b']' | b',' | b':' => {
                i += 1;
                push(&mut out, start..i, Tok::Punct);
            }
            b'a'..=b'z' | b'A'..=b'Z' => {
                while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let tok = if matches!(&text[start..i], "true" | "false" | "null") { Tok::Keyword } else { Tok::Plain };
                push(&mut out, start..i, tok);
            }
            _ => {
                // Advance one whole UTF-8 character.
                i += text[i..].chars().next().map_or(1, char::len_utf8);
                push(&mut out, start..i, Tok::Plain);
            }
        }
    }
    out
}

const JS_KEYWORDS: &[&str] = &[
    "const", "let", "var", "function", "return", "if", "else", "for", "while", "do", "break", "continue", "new",
    "typeof", "instanceof", "in", "of", "async", "await", "try", "catch", "finally", "throw", "class", "extends",
    "this", "null", "undefined", "true", "false", "switch", "case", "default", "delete", "void", "yield", "import",
    "export", "from", "static", "super",
];
const JS_BUILTINS: &[&str] = &[
    "pm", "am", "console", "JSON", "Math", "Date", "Object", "Array", "String", "Number", "Boolean", "Promise", "res",
    "req", "expect", "postman", "CryptoJS", "require", "tests", "responseBody", "responseCode",
];

fn tokenize_js(text: &str) -> Vec<(std::ops::Range<usize>, Tok)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let start = i;
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            push(&mut out, start..i, Tok::Comment);
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            push(&mut out, start..i, Tok::Comment);
        } else if matches!(b, b'"' | b'\'' | b'`') {
            i = string_end(bytes, i, b);
            push(&mut out, start..i, Tok::Str);
        } else if b.is_ascii_digit() {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                i += 1;
            }
            push(&mut out, start..i, Tok::Num);
        } else if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$') {
                i += 1;
            }
            let word = &text[start..i];
            let after_dot = start > 0 && bytes[start - 1] == b'.';
            let tok = if !after_dot && JS_KEYWORDS.contains(&word) {
                Tok::Keyword
            } else if !after_dot && JS_BUILTINS.contains(&word) {
                Tok::Builtin
            } else {
                Tok::Plain
            };
            push(&mut out, start..i, tok);
        } else if b"{}[]().,;:=+-*/%<>!&|?".contains(&b) {
            i += 1;
            push(&mut out, start..i, Tok::Punct);
        } else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            push(&mut out, start..i, Tok::Plain);
        }
    }
    out
}

fn tokenize_xml(text: &str) -> Vec<(std::ops::Range<usize>, Tok)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        if text[i..].starts_with("<!--") {
            i = text[i..].find("-->").map_or(bytes.len(), |at| i + at + 3);
            push(&mut out, start..i, Tok::Comment);
        } else if bytes[i] == b'<' {
            // `<`, optional `/` or `?` or `!`, then the tag name.
            i += 1;
            while i < bytes.len() && matches!(bytes[i], b'/' | b'?' | b'!') {
                i += 1;
            }
            push(&mut out, start..i, Tok::Punct);
            let name = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'>' | b'/') {
                i += 1;
            }
            push(&mut out, name..i, Tok::Tag);
            // Attributes until `>`.
            while i < bytes.len() && bytes[i] != b'>' {
                let s = i;
                match bytes[i] {
                    b'"' | b'\'' => {
                        i = string_end(bytes, i, bytes[i]);
                        push(&mut out, s..i, Tok::Str);
                    }
                    b'=' | b'/' | b'?' => {
                        i += 1;
                        push(&mut out, s..i, Tok::Punct);
                    }
                    c if c.is_ascii_whitespace() => {
                        i += 1;
                        push(&mut out, s..i, Tok::Plain);
                    }
                    _ => {
                        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'>' | b'/') {
                            i += 1;
                        }
                        push(&mut out, s..i, Tok::Attr);
                    }
                }
            }
            if i < bytes.len() {
                i += 1;
                push(&mut out, i - 1..i, Tok::Punct);
            }
        } else if bytes[i] == b'&' {
            // An entity is short: look no further than it could reach.
            // Searching the rest of the text for `;` was quadratic in `&`s.
            let reach = &bytes[i..(i + 12).min(bytes.len())];
            let end = reach.iter().position(|&b| b == b';').map_or(i + 1, |n| i + n + 1);
            i = end;
            push(&mut out, start..i, Tok::Num);
        } else {
            while i < bytes.len() && bytes[i] != b'<' && bytes[i] != b'&' {
                i += 1;
            }
            push(&mut out, start..i, Tok::Plain);
        }
    }
    out
}

/// Builds the coloured layout for `text`.
pub fn layout_job(text: &str, lang: Lang, p: &Palette, size: f32) -> LayoutJob {
    let font = theme::mono(size);
    let mut job = LayoutJob::default();
    for (range, tok) in tokenize(text, lang) {
        job.append(&text[range], 0.0, TextFormat { font_id: font.clone(), color: color(tok, p), ..Default::default() });
    }
    if text.is_empty() {
        job.append("", 0.0, TextFormat { font_id: font, color: p.text, ..Default::default() });
    }
    job
}

/// Splits `sections` so the byte ranges in `marks` (sorted, not
/// overlapping) get a `fill` behind them. Ranges that don't fit `text` are
/// skipped rather than trusted.
pub fn mark_sections(text: &str, sections: Vec<LayoutSection>, marks: &[Range<usize>], fill: Color32) -> Vec<LayoutSection> {
    let mut out = Vec::with_capacity(sections.len() + 2 * marks.len());
    let fits = |r: &&Range<usize>| r.start < r.end && r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end);
    let mut marks = marks.iter().filter(fits).peekable();
    for section in sections {
        let (start, end) = (section.byte_range.start.0, section.byte_range.end.0);
        let mut at = start;
        while at < end {
            while marks.next_if(|r| r.end <= at).is_some() {}
            let (to, marked) = match marks.peek() {
                Some(r) if r.start <= at => (r.end.min(end), true),
                Some(r) => (r.start.min(end), false),
                None => (end, false),
            };
            let mut format = section.format.clone();
            if marked {
                format.background = fill;
            }
            out.push(LayoutSection {
                leading_space: if at == start { section.leading_space } else { 0.0 },
                wrap_indent: section.wrap_indent,
                byte_range: ByteIndex(at)..ByteIndex(to),
                format,
            });
            at = to;
        }
    }
    out
}

/// Remembers recent layouts so a body is tokenized once, not every frame.
#[derive(Default, Clone)]
struct HighlightCache {
    jobs: HashMap<u64, Arc<LayoutJob>>,
    order: VecDeque<u64>,
}

const CACHE_SIZE: usize = 48;

fn cached_job(ui: &Ui, text: &str, lang: Lang, p: &Palette, size: f32) -> Arc<LayoutJob> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    lang.hash(&mut hasher);
    p.dark.hash(&mut hasher);
    size.to_bits().hash(&mut hasher);
    let key = hasher.finish();

    let cache_id = Id::unique("apiman-highlight-cache");
    if let Some(job) = ui.ctx().memory_mut(|m| m.data.get_temp_mut_or_default::<HighlightCache>(cache_id).jobs.get(&key).cloned()) {
        return job;
    }
    let job = Arc::new(layout_job(text, lang, p, size));
    ui.ctx().memory_mut(|m| {
        let cache = m.data.get_temp_mut_or_default::<HighlightCache>(cache_id);
        cache.jobs.insert(key, job.clone());
        cache.order.push_back(key);
        while cache.order.len() > CACHE_SIZE {
            if let Some(old) = cache.order.pop_front() {
                cache.jobs.remove(&old);
            }
        }
    });
    job
}

/// Options for [`show`].
pub struct EditorOptions<'h> {
    pub lang: Lang,
    pub wrap: bool,
    /// Syntax colouring; off for very large bodies.
    pub highlight: bool,
    pub line_numbers: bool,
    /// Fixed height, or fill the space available.
    pub height: Option<f32>,
    pub hint: &'h str,
    pub font_size: f32,
    /// Byte ranges to mark, sorted and not overlapping: search matches.
    pub marks: &'h [Range<usize>],
    /// One match to outline, in characters.
    pub current: Option<Range<usize>>,
    /// Scroll so `current` is in view.
    pub reveal: bool,
}

impl Default for EditorOptions<'_> {
    fn default() -> Self {
        EditorOptions {
            lang: Lang::Plain,
            wrap: true,
            highlight: true,
            line_numbers: true,
            height: None,
            hint: "",
            font_size: 12.5,
            marks: &[],
            current: None,
            reveal: false,
        }
    }
}

/// Where the characters `chars` are drawn, relative to the galley: one
/// rectangle, cut at the end of its first row if it wraps.
fn span_rect(galley: &Galley, chars: &Range<usize>) -> Rect {
    let start = galley.pos_from_cursor(CCursor::new(chars.start));
    let end = galley.pos_from_cursor(CCursor::new(chars.end));
    if (end.center().y - start.center().y).abs() < start.height() / 2.0 {
        Rect::from_min_max(start.min, end.max)
    } else {
        let row_end = galley.rows.iter().map(|r| r.rect()).find(|r| r.contains(start.center())).map_or(start.max.x, |r| r.max.x);
        Rect::from_min_max(start.min, Pos2::new(row_end.max(start.max.x), start.max.y))
    }
}

fn gutter_width(lines: usize, size: f32) -> f32 {
    let digits = lines.max(1).to_string().len().max(2) as f32;
    digits * size * 0.62 + 18.0
}

fn paint_line_numbers(ui: &Ui, galley: &Galley, galley_pos: Pos2, left: f32, width: f32, size: f32, p: &Palette) {
    let font = theme::mono(size - 1.0);
    let clip = ui.clip_rect();
    let mut line = 1;
    let mut starts_line = true;
    for row in &galley.rows {
        let y = galley_pos.y + row.pos.y;
        if starts_line && y + row.rect().height() >= clip.top() && y <= clip.bottom() {
            ui.painter().text(
                Pos2::new(left + width - 10.0, y + row.rect().height() / 2.0),
                egui::Align2::RIGHT_CENTER,
                line.to_string(),
                font.clone(),
                p.text_faint,
            );
        }
        if row.ends_with_newline {
            line += 1;
            starts_line = true;
        } else {
            starts_line = false;
        }
    }
}

/// An editable (or, given a `&str` buffer, read-only but selectable) code area.
pub fn show(ui: &mut Ui, id_salt: impl std::hash::Hash + std::fmt::Debug, text: &mut dyn TextBuffer, opts: EditorOptions<'_>) -> egui::Response {
    let p = Palette::of(ui.ctx());
    let id = ui.make_persistent_id(id_salt);
    let lines = text.as_str().bytes().filter(|&b| b == b'\n').count() + 1;
    let gutter = if opts.line_numbers { gutter_width(lines, opts.font_size) } else { 10.0 };
    let size = opts.font_size;
    let lang = if opts.highlight { opts.lang } else { Lang::Plain };
    let wrap = opts.wrap;
    let marks = opts.marks;

    let mut layouter = |ui: &Ui, buf: &dyn TextBuffer, wrap_width: f32| {
        let text = buf.as_str();
        let job = if lang == Lang::Plain {
            Arc::new(LayoutJob::simple(text.to_string(), theme::mono(size), p.text, f32::INFINITY))
        } else {
            cached_job(ui, text, lang, &p, size)
        };
        let mut job = (*job).clone();
        job.wrap.max_width = if wrap { wrap_width } else { f32::INFINITY };
        if !marks.is_empty() {
            job.sections = mark_sections(text, std::mem::take(&mut job.sections), marks, p.mark);
        }
        ui.fonts_mut(|f| f.layout_job(job))
    };

    let height = opts.height.unwrap_or_else(|| ui.available_height()).max(60.0);
    let frame = egui::Frame::new()
        .fill(p.inset)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::R_MD));

    let mut response = None;
    frame.show(ui, |ui| {
        ui.set_min_height(height);
        ui.set_max_height(height);
        let scroll = if wrap { egui::ScrollArea::vertical() } else { egui::ScrollArea::both() };
        scroll.id_salt(id.with("scroll")).auto_shrink([false, false]).show(ui, |ui| {
            let width = if wrap { ui.available_width() } else { f32::INFINITY.min(1.0e6) };
            let output = TextEdit::multiline(text)
                .id(id)
                .code_editor()
                .font(theme::mono(size))
                .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: gutter as i8, right: 10, top: 8, bottom: 8 }))
                .desired_width(if wrap { width } else { f32::INFINITY })
                .desired_rows(1)
                .min_size(vec2(ui.available_width(), ui.available_height()))
                .hint_text(egui::RichText::new(opts.hint).color(p.text_faint).font(theme::mono(size)))
                .layouter(&mut layouter)
                .show(ui);
            if opts.line_numbers {
                let rect = output.response.response.rect;
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(rect.min, vec2(gutter - 4.0, rect.height())),
                    CornerRadius::ZERO,
                    p.inset,
                );
                paint_line_numbers(ui, &output.galley, output.galley_pos, rect.left(), gutter - 4.0, size, &p);
            }
            if let Some(chars) = &opts.current {
                let rect = span_rect(&output.galley, chars).translate(output.galley_pos.to_vec2()).expand(1.5);
                ui.painter().rect_stroke(rect, CornerRadius::same(3), Stroke::new(1.5, p.amber), egui::StrokeKind::Outside);
                if opts.reveal {
                    ui.scroll_to_rect(rect.expand(24.0), Some(egui::Align::Center));
                }
            }
            response = Some(output.response.response);
        });
    });
    response.unwrap_or_else(|| ui.label(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ampersands_without_semicolons_tokenize_in_linear_time() {
        let text = "&".repeat(300_000);
        let started = std::time::Instant::now();
        let toks = tokenize(&text, Lang::Xml);
        assert_eq!(toks.iter().map(|(r, _)| r.len()).sum::<usize>(), text.len());
        assert!(started.elapsed() < std::time::Duration::from_millis(500), "{:?}", started.elapsed());
        let entity = tokenize("a &amp; b &#x1F600; c & d", Lang::Xml);
        let spans: Vec<&str> = entity.iter().filter(|(_, t)| *t == Tok::Num).map(|(r, _)| &"a &amp; b &#x1F600; c & d"[r.clone()]).collect();
        assert_eq!(spans, ["&amp;", "&#x1F600;", "&"]);
    }

    fn kinds(text: &str, lang: Lang) -> Vec<(&str, Tok)> {
        tokenize(text, lang).into_iter().map(|(r, t)| (&text[r], t)).filter(|(s, _)| !s.trim().is_empty()).collect()
    }

    #[test]
    fn spans_cover_the_text_exactly() {
        for (text, lang) in [
            ("{\"a\": [1, -2.5e3, true, null, \"x\\\"y\"]}", Lang::Json),
            ("const x = pm.response.json(); // done\n/* c */ `t${1}`", Lang::JavaScript),
            ("<?xml v=\"1\"?><a b='c'>t &amp; u<!-- n --></a>", Lang::Xml),
            ("ünïcödé ✓ {\"k\": \"✓\"}", Lang::Json),
            ("unterminated \"string", Lang::JavaScript),
        ] {
            let spans = tokenize(text, lang);
            let mut at = 0;
            for (range, _) in &spans {
                assert_eq!(range.start, at, "{text}");
                at = range.end;
            }
            assert_eq!(at, text.len(), "{text}");
        }
    }

    #[test]
    fn json_keys_and_values_differ() {
        let k = kinds("{\"id\": 1, \"name\": \"Ada\", \"ok\": true}", Lang::Json);
        assert!(k.contains(&("\"id\"", Tok::Key)));
        assert!(k.contains(&("\"Ada\"", Tok::Str)));
        assert!(k.contains(&("1", Tok::Num)));
        assert!(k.contains(&("true", Tok::Keyword)));
    }

    #[test]
    fn js_keywords_builtins_comments() {
        let k = kinds("const a = pm.test('x') // hi", Lang::JavaScript);
        assert!(k.contains(&("const", Tok::Keyword)));
        assert!(k.contains(&("pm", Tok::Builtin)));
        assert!(k.contains(&("'x'", Tok::Str)));
        assert!(k.contains(&("// hi", Tok::Comment)));
        // A property named like a keyword is not a keyword.
        assert!(kinds("a.default", Lang::JavaScript).contains(&("default", Tok::Plain)));
    }

    #[test]
    fn xml_tags_and_attributes() {
        let k = kinds("<user id=\"1\">Ada</user>", Lang::Xml);
        assert!(k.contains(&("user", Tok::Tag)));
        assert!(k.contains(&("id", Tok::Attr)));
        assert!(k.contains(&("\"1\"", Tok::Str)));
        assert!(k.contains(&("Ada", Tok::Plain)));
    }
}

#[cfg(test)]
mod mark_tests {
    use super::*;

    fn spans(text: &str, sections: &[LayoutSection]) -> Vec<(String, bool)> {
        sections.iter().map(|s| (text[s.byte_range.start.0..s.byte_range.end.0].to_string(), s.format.background == Color32::RED)).collect()
    }

    fn section(range: Range<usize>, color: Color32) -> LayoutSection {
        LayoutSection::new(ByteIndex(range.start)..ByteIndex(range.end), TextFormat { color, ..Default::default() })
    }

    #[test]
    fn marks_split_sections_and_keep_their_colours() {
        let text = "{\"key\": \"value\"}";
        // Tokens as the highlighter would colour them: `{`, `"key"`, `: `, `"value"`, `}`.
        let sections = vec![section(0..1, Color32::GRAY), section(1..6, Color32::BLUE), section(6..8, Color32::GRAY), section(8..15, Color32::GREEN), section(15..16, Color32::GRAY)];
        // "ey" inside the key, and `": "` across three tokens.
        let out = mark_sections(text, sections, &[3..5, 5..9], Color32::RED);
        assert_eq!(
            spans(text, &out),
            [("{", false), ("\"k", false), ("ey", true), ("\"", true), (": ", true), ("\"", true), ("value\"", false), ("}", false)]
                .map(|(s, m)| (s.to_string(), m))
        );
        assert_eq!(out[6].format.color, Color32::GREEN, "the colour stays");
        assert_eq!(out.iter().map(|s| s.byte_range.end.0 - s.byte_range.start.0).sum::<usize>(), text.len(), "covers the text exactly");
    }

    #[test]
    fn marks_that_dont_fit_are_skipped() {
        let text = "é ok";
        let sections = vec![section(0..text.len(), Color32::GRAY)];
        let out = mark_sections(text, sections, &[1..2, 3..5, 4..99], Color32::RED);
        assert_eq!(spans(text, &out), [("é ", false), ("ok", true)].map(|(s, m)| (s.to_string(), m)));
        let past_the_end = 0..1;
        assert!(mark_sections("", vec![], std::slice::from_ref(&past_the_end), Color32::RED).is_empty());
    }
}
