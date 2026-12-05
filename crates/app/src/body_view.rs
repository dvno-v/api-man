//! How a response body is displayed: pretty and highlighted when that is
//! cheap, progressively plainer as the payload grows. Pure, so the limits that
//! keep a big response from freezing the window are tested directly.

use crate::code_editor::Lang;
use crate::widgets::format_size;

const MAX_PRETTY_BYTES: usize = 2_000_000;
const MAX_HIGHLIGHT_BYTES: usize = 300_000;
pub const MAX_RENDER_BYTES: usize = 5_000_000;
const MAX_LINE_LENGTH: usize = 5_000;

fn longest_line(text: &str) -> usize {
    text.split('\n').map(str::len).max().unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyView {
    pub text: String,
    pub lang: Lang,
    pub wrap: bool,
    /// Set when something was turned off or cut short, with the reason.
    pub notice: Option<String>,
}

fn join(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    }
}

fn floor_char_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Pretty-prints `value`, or `None` once that passes `limit` bytes.
/// Indentation grows with depth, so 2 MB of deeply nested JSON became
/// 257 MB, past every other limit here.
fn pretty_within(value: &serde_json::Value, limit: usize) -> Option<String> {
    struct Capped {
        out: Vec<u8>,
        limit: usize,
    }
    impl std::io::Write for Capped {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.out.len() + buf.len() > self.limit {
                return Err(std::io::Error::other("too large"));
            }
            self.out.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut capped = Capped { out: Vec::new(), limit };
    serde_json::to_writer_pretty(&mut capped, value).ok()?;
    String::from_utf8(capped.out).ok()
}

/// Breaks lines longer than [`MAX_LINE_LENGTH`] for display. A row of text
/// is drawn whole, however little of it is on screen, so one 3.5 MB line
/// made a mesh past the GPU's buffer limit and crashed the app.
fn break_long_lines(mut view: BodyView) -> BodyView {
    if longest_line(&view.text) <= MAX_LINE_LENGTH {
        return view;
    }
    let mut out = String::with_capacity(view.text.len() + view.text.len() / MAX_LINE_LENGTH + 1);
    for (i, line) in view.text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut rest = line;
        while rest.len() > MAX_LINE_LENGTH {
            let at = floor_char_boundary(rest, MAX_LINE_LENGTH).max(rest.chars().next().map_or(1, char::len_utf8));
            out.push_str(&rest[..at]);
            out.push('\n');
            rest = &rest[at..];
        }
        out.push_str(rest);
    }
    view.text = out;
    let note = format!("Lines over {} characters are broken up to be shown; Save keeps them whole.", MAX_LINE_LENGTH);
    view.notice = join(view.notice, Some(note));
    view
}

/// Decides how to display `body` of the given content type.
pub fn view_body(body: &str, content_type: Option<&str>, raw: bool) -> BodyView {
    break_long_lines(choose_view(body, content_type, raw))
}

fn choose_view(body: &str, content_type: Option<&str>, raw: bool) -> BodyView {
    let ct = content_type.unwrap_or("").to_ascii_lowercase();
    let bytes = body.len();
    let too_big = bytes > MAX_RENDER_BYTES;
    let text = if too_big { &body[..floor_char_boundary(body, MAX_RENDER_BYTES)] } else { body };
    let notice = too_big.then(|| format!("Showing the first {} of {}.", format_size(MAX_RENDER_BYTES), format_size(bytes)));

    // Long lines are the expensive case, so they decide wrapping, and a
    // document too pathological to wrap is too pathological to highlight.
    let wrap = longest_line(text) <= MAX_LINE_LENGTH;
    let highlight = bytes <= MAX_HIGHLIGHT_BYTES && wrap;

    let plain = |extra: Option<String>| BodyView { text: text.to_string(), lang: Lang::Plain, wrap, notice: join(notice.clone(), extra) };
    if raw {
        return plain(None);
    }

    let big_notice = if highlight {
        None
    } else if wrap {
        Some(format!("Syntax highlighting is off above {}.", format_size(MAX_HIGHLIGHT_BYTES)))
    } else {
        Some("Long lines: syntax highlighting and soft wrap are off to keep this responsive.".to_string())
    };

    let looks_json = ct.contains("json") || text.trim_start().starts_with(['{', '[']);
    if looks_json {
        if bytes > MAX_PRETTY_BYTES {
            return plain(big_notice);
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
            let Some(pretty) = pretty_within(&value, MAX_RENDER_BYTES) else {
                return plain(join(big_notice, Some(format!("Not formatted: indented, it would pass {}.", format_size(MAX_RENDER_BYTES)))));
            };
            // Indenting usually turns one long line into many short ones,
            // so decide again on the formatted text.
            let pretty_wraps = longest_line(&pretty) <= MAX_LINE_LENGTH;
            let pretty_highlight = bytes <= MAX_HIGHLIGHT_BYTES && pretty_wraps;
            let extra = (!pretty_highlight).then(|| format!("Syntax highlighting is off above {}.", format_size(MAX_HIGHLIGHT_BYTES)));
            return BodyView {
                text: pretty,
                lang: if pretty_highlight { Lang::Json } else { Lang::Plain },
                wrap: pretty_wraps,
                notice: join(notice, extra),
            };
        }
    }

    if ct.contains("xml") || ct.contains("html") {
        return BodyView { text: text.to_string(), lang: if highlight { Lang::Xml } else { Lang::Plain }, wrap, notice: join(notice, big_notice) };
    }
    if ct.contains("javascript") && highlight {
        return BodyView { text: text.to_string(), lang: Lang::JavaScript, wrap, notice };
    }
    plain(big_notice)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = "{\"a\":1,\"b\":[1,2,3]}";

    #[test]
    fn pretty_prints_and_highlights_json() {
        let v = view_body(JSON, Some("application/json"), false);
        assert_eq!(v.lang, Lang::Json);
        assert!(v.text.contains("\n  \"a\": 1"));
        assert!(v.wrap);
        assert!(v.notice.is_none());
    }

    #[test]
    fn detects_json_without_a_type() {
        assert_eq!(view_body(JSON, None, false).lang, Lang::Json);
    }

    #[test]
    fn leaves_invalid_json_alone() {
        assert_eq!(view_body("{\"a\": ", Some("application/json"), false).text, "{\"a\": ");
    }

    #[test]
    fn html_highlights_as_xml() {
        assert_eq!(view_body("<p>hi</p>", Some("text/html"), false).lang, Lang::Xml);
    }

    #[test]
    fn raw_is_verbatim_and_plain() {
        let v = view_body(JSON, Some("application/json"), true);
        assert_eq!(v.text, JSON);
        assert_eq!(v.lang, Lang::Plain);
    }

    #[test]
    fn a_minified_single_line_page_turns_off_wrap_and_highlighting() {
        let html = format!("<!doctype html><html>{}</html>", "<div class=\"x\">y</div>".repeat(4000));
        assert!(html.len() > 80_000 && !html.contains('\n'));
        let v = view_body(&html, Some("text/html"), false);
        assert!(!v.wrap);
        assert_eq!(v.lang, Lang::Plain);
        assert!(v.notice.unwrap().contains("Long lines"));
        assert_eq!(v.text.replace('\n', ""), html);
    }

    #[test]
    fn short_lines_keep_wrap_even_when_large() {
        let lines = format!("{}\n", "a".repeat(80)).repeat(6000);
        assert!(view_body(&lines, Some("text/plain"), false).wrap);
    }

    #[test]
    fn truncates_past_the_render_limit_on_a_char_boundary() {
        let huge = "é".repeat(3_000_000);
        let v = view_body(&huge, Some("text/plain"), false);
        assert!(v.text.replace('\n', "").len() <= MAX_RENDER_BYTES);
        assert!(v.text.lines().all(|l| l.chars().all(|c| c == 'é')), "broken between characters, not inside one");
        assert!(v.notice.unwrap().starts_with("Showing the first"));
    }

    #[test]
    fn does_not_pretty_print_enormous_json() {
        let big = format!("[{}0]", "1,".repeat(1_100_000));
        let v = view_body(&big, Some("application/json"), false);
        assert_eq!(v.text.replace('\n', ""), big);
        assert_eq!(v.lang, Lang::Plain);
    }

    /// One row is drawn whole: a 3.5 MB line made a mesh past the GPU's
    /// buffer limit and crashed the app.
    #[test]
    fn no_line_shown_is_longer_than_the_limit() {
        let minified = format!("[{}]", "{\"k\":\"vvvvvvvvvv\"},".repeat(250_000) + "0");
        assert!(minified.len() > 4_000_000);
        for (ct, raw) in [("application/json", false), ("application/json", true), ("text/plain", false), ("text/html", false)] {
            let v = view_body(&minified, Some(ct), raw);
            assert!(longest_line(&v.text) <= MAX_LINE_LENGTH, "{ct} raw={raw}");
            assert!(v.notice.as_deref().unwrap_or_default().contains("broken up"), "{ct}: {:?}", v.notice);
        }
        let ok = view_body("{\"a\": 1}", Some("application/json"), false);
        assert!(!ok.notice.unwrap_or_default().contains("broken up"));
    }

    /// Indentation grows with depth: 2 MB of nested arrays pretty-printed
    /// to about 257 MB.
    #[test]
    fn formatting_cannot_outgrow_the_display_limit() {
        let depth = 120;
        let inner = vec!["1"; 600_000].join(",");
        let nested = format!("{}{inner}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(nested.len() < 2_000_000);
        let started = std::time::Instant::now();
        let v = view_body(&nested, Some("application/json"), false);
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
        assert!(v.text.len() <= MAX_RENDER_BYTES + MAX_RENDER_BYTES / MAX_LINE_LENGTH);
        assert!(v.notice.unwrap().contains("Not formatted"));
    }

    #[test]
    fn rewraps_after_pretty_printing() {
        let one_line = format!("[{}0]", "1,".repeat(10_000));
        let v = view_body(&one_line, Some("application/json"), false);
        assert!(v.wrap);
    }
}
