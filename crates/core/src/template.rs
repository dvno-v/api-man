//! `{{variable}}` interpolation.

use std::ops::Range;

use crate::model::VarMap;

/// A `{{name}}` occurrence: its byte range in the input and the trimmed name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub range: Range<usize>,
    pub name: String,
}

/// Finds every `{{name}}` token. A name may not contain braces; surrounding
/// whitespace inside the braces is ignored.
pub fn tokens(input: &str) -> Vec<Token> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            let start = i + 2;
            let mut k = start;
            while k < bytes.len() && bytes[k] != b'{' && bytes[k] != b'}' {
                k += 1;
            }
            if k > start && k + 1 < bytes.len() && bytes[k] == b'}' && bytes[k + 1] == b'}' {
                let name = input[start..k].trim();
                if !name.is_empty() {
                    out.push(Token { range: i..k + 2, name: name.to_string() });
                    i = k + 2;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Lists the variable names a string references, without resolving them.
pub fn referenced_names(input: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for token in tokens(input) {
        if !names.contains(&token.name) {
            names.push(token.name);
        }
    }
    names
}

const FIRST_NAMES: &[&str] = &[
    "Ada", "Alan", "Grace", "Linus", "Margaret", "Ken", "Barbara", "Dennis", "Radia", "Edsger",
    "Frances", "Tim", "Hedy", "John", "Katherine", "Guido",
];
const LAST_NAMES: &[&str] = &[
    "Lovelace", "Turing", "Hopper", "Torvalds", "Hamilton", "Thompson", "Liskov", "Ritchie",
    "Perlman", "Dijkstra", "Allen", "Berners-Lee", "Lamarr", "McCarthy", "Johnson", "van Rossum",
];
const WORDS: &[&str] = &[
    "alpha", "bravo", "cobalt", "delta", "ember", "falcon", "granite", "harbor", "indigo", "juniper",
    "kestrel", "lumen", "meadow", "nimbus", "orbit", "prism", "quartz", "river", "summit", "tundra",
];
const COLORS: &[&str] = &["red", "green", "blue", "orange", "purple", "teal", "yellow", "black", "white", "gray"];

fn pick(list: &[&str]) -> String {
    list[fastrand::usize(..list.len())].to_string()
}

fn alnum(len: usize) -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    (0..len).map(|_| CHARS[fastrand::usize(..CHARS.len())] as char).collect()
}

/// Values Postman exposes as `{{$name}}`, evaluated fresh per use.
pub fn dynamic_value(name: &str) -> Option<String> {
    let value = match name {
        "$guid" | "$randomUUID" => uuid::Uuid::new_v4().to_string(),
        "$timestamp" => time::OffsetDateTime::now_utc().unix_timestamp().to_string(),
        "$isoTimestamp" => time::OffsetDateTime::now_utc()
            .format(time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"))
            .ok()?,
        "$randomInt" => fastrand::u32(0..1000).to_string(),
        "$randomAlphaNumeric" => alnum(1),
        "$randomBoolean" => fastrand::bool().to_string(),
        "$randomFirstName" => pick(FIRST_NAMES),
        "$randomLastName" => pick(LAST_NAMES),
        "$randomFullName" => format!("{} {}", pick(FIRST_NAMES), pick(LAST_NAMES)),
        "$randomUserName" => format!("{}{}", pick(FIRST_NAMES).to_lowercase(), fastrand::u32(10..1000)),
        "$randomEmail" => format!(
            "{}.{}@example.com",
            pick(FIRST_NAMES).to_lowercase(),
            pick(LAST_NAMES).to_lowercase().replace(' ', "")
        ),
        "$randomWord" => pick(WORDS),
        "$randomColor" => pick(COLORS),
        "$randomIP" => format!(
            "{}.{}.{}.{}",
            fastrand::u8(1..255),
            fastrand::u8(0..255),
            fastrand::u8(0..255),
            fastrand::u8(1..255)
        ),
        "$randomPassword" => alnum(15),
        _ => return None,
    };
    Some(value)
}

/// The dynamic variable names, for autocomplete and docs.
pub const DYNAMIC_NAMES: &[&str] = &[
    "$guid",
    "$randomUUID",
    "$timestamp",
    "$isoTimestamp",
    "$randomInt",
    "$randomAlphaNumeric",
    "$randomBoolean",
    "$randomFirstName",
    "$randomLastName",
    "$randomFullName",
    "$randomUserName",
    "$randomEmail",
    "$randomWord",
    "$randomColor",
    "$randomIP",
    "$randomPassword",
];

pub fn is_dynamic(name: &str) -> bool {
    DYNAMIC_NAMES.contains(&name)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolveResult {
    pub text: String,
    /// Names that had no value in any scope.
    pub missing: Vec<String>,
    /// Names left unfilled because filling them kept growing the text
    /// (a variable that refers to itself, directly or not).
    pub runaway: Vec<String>,
}

/// Replaces `{{name}}` tokens using `vars`.
///
/// Substitution repeats so a variable may reference another
/// (`baseUrl: "{{scheme}}://{{host}}"`), bounded so a cycle cannot hang.
pub fn resolve(input: &str, vars: &VarMap) -> ResolveResult {
    resolve_with_passes(input, vars, 5)
}

pub fn resolve_with_passes(input: &str, vars: &VarMap, max_passes: usize) -> ResolveResult {
    let mut missing: Vec<String> = Vec::new();
    let mut runaway: Vec<String> = Vec::new();
    let mut text = input.to_string();
    // Each pass can multiply the text: `a = {{a}}{{a}}` doubles it, and 20
    // copies grow 100 bytes to gigabytes in five passes. Legitimate text
    // never outgrows the input plus a few copies of every value.
    let values: usize = vars.values().map(String::len).sum();
    let limit = input.len().saturating_add(values.saturating_mul(4)).saturating_add(1 << 20);

    for _ in 0..max_passes {
        let found = tokens(&text);
        if found.is_empty() {
            break;
        }
        let mut changed = false;
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for token in found {
            out.push_str(&text[last..token.range.start]);
            let rest = text.len() - token.range.end;
            if let Some(value) = dynamic_value(&token.name) {
                out.push_str(&value);
                changed = true;
            } else if let Some(value) = vars.get(&token.name) {
                if out.len() + value.len() + rest > limit {
                    if !runaway.contains(&token.name) {
                        runaway.push(token.name.clone());
                    }
                    out.push_str(&text[token.range.clone()]);
                } else {
                    out.push_str(value);
                    changed = true;
                }
            } else {
                if !missing.contains(&token.name) {
                    missing.push(token.name.clone());
                }
                out.push_str(&text[token.range.clone()]);
            }
            last = token.range.end;
        }
        out.push_str(&text[last..]);
        text = out;
        if !changed {
            break;
        }
    }

    // A token still present after the final pass is genuinely unresolvable.
    for token in tokens(&text) {
        if !is_dynamic(&token.name) && !missing.contains(&token.name) {
            missing.push(token.name);
        }
    }

    missing.retain(|n| !runaway.contains(n));
    ResolveResult { text, missing, runaway }
}

/// [`resolve`] without the `missing` report.
pub fn interpolate(input: &str, vars: &VarMap) -> String {
    resolve(input, vars).text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> VarMap {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn replaces_known_names() {
        let v = vars(&[("host", "example.com"), ("id", "42")]);
        assert_eq!(interpolate("https://{{host}}/users/{{ id }}", &v), "https://example.com/users/42");
    }

    #[test]
    fn reports_missing_names_and_leaves_them() {
        let r = resolve("{{a}}/{{b}}", &vars(&[("a", "x")]));
        assert_eq!(r.text, "x/{{b}}");
        assert_eq!(r.missing, vec!["b".to_string()]);
    }

    #[test]
    fn resolves_nested_references() {
        let v = vars(&[("baseUrl", "{{scheme}}://{{host}}"), ("scheme", "https"), ("host", "api.test")]);
        assert_eq!(interpolate("{{baseUrl}}/v1", &v), "https://api.test/v1");
    }

    #[test]
    fn a_cycle_terminates() {
        let v = vars(&[("a", "{{b}}"), ("b", "{{a}}")]);
        let r = resolve("{{a}}", &v);
        assert!(r.text == "{{a}}" || r.text == "{{b}}");
        assert!(!r.missing.is_empty());
    }

    #[test]
    fn dynamic_values_are_generated() {
        let r = resolve("{{$guid}}", &VarMap::new());
        assert_eq!(r.text.len(), 36);
        assert!(r.missing.is_empty());
        let ts: i64 = interpolate("{{$timestamp}}", &VarMap::new()).parse().unwrap();
        assert!(ts > 1_600_000_000);
        let n: u32 = interpolate("{{$randomInt}}", &VarMap::new()).parse().unwrap();
        assert!(n < 1000);
    }

    #[test]
    fn ignores_braces_that_are_not_tokens() {
        assert_eq!(interpolate("{\"a\": {}}", &VarMap::new()), "{\"a\": {}}");
        assert!(tokens("{{ }}").is_empty());
        assert_eq!(tokens("{{{a}}}")[0].name, "a");
    }

    #[test]
    fn lists_referenced_names_once() {
        assert_eq!(referenced_names("{{a}} {{b}} {{a}}"), vec!["a".to_string(), "b".to_string()]);
    }
}
