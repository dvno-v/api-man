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

/// Decides how to display `body` of the given content type.
pub fn view_body(body: &str, content_type: Option<&str>, raw: bool) -> BodyView {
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
            let pretty = serde_json::to_string_pretty(&value).unwrap_or_else(|_| text.to_string());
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
        assert_eq!(v.text.len(), html.len());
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
        assert!(v.text.len() <= MAX_RENDER_BYTES);
        assert!(v.notice.unwrap().starts_with("Showing the first"));
    }

    #[test]
    fn does_not_pretty_print_enormous_json() {
        let big = format!("[{}0]", "1,".repeat(1_100_000));
        let v = view_body(&big, Some("application/json"), false);
        assert_eq!(v.text, big);
        assert_eq!(v.lang, Lang::Plain);
    }

    #[test]
    fn rewraps_after_pretty_printing() {
        let one_line = format!("[{}0]", "1,".repeat(10_000));
        let v = view_body(&one_line, Some("application/json"), false);
        assert!(v.wrap);
    }
}
