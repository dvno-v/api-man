//! Subsequence matching for the command palette: "guse" finds "Get User".

fn is_boundary(chars: &[char], at: usize) -> bool {
    at == 0 || matches!(chars[at - 1], ' ' | '/' | '_' | '.' | '-' | ':' | '{' | '(')
}

/// Scores `text` against `query`; higher is better, `None` is no match.
///
/// Matches rank in tiers: a whole substring starting a word ("pet" in
/// "Update pet"), then the query as word initials ("cu" for "Create User"),
/// then a substring inside a word, then any scattered subsequence. Within a
/// tier, shorter texts win.
pub fn score(text: &str, query: &str) -> Option<f32> {
    score_with(text, query, true)
}

/// Like [`score`], without the bonus for short texts, so equal matches tie.
pub fn score_any_length(text: &str, query: &str) -> Option<f32> {
    score_with(text, query, false)
}

/// Lowercases and collapses runs of whitespace to one space.
fn normalize(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    for c in text.trim().chars().flat_map(char::to_lowercase) {
        if c.is_whitespace() {
            if out.last() != Some(&' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn score_with(text: &str, query: &str, prefer_short: bool) -> Option<f32> {
    // "new request" must find "New request" as typed, so the substring tiers
    // keep the spaces; only the scattered match ignores them.
    let hay = normalize(text);
    let needle = normalize(query);
    if needle.is_empty() {
        return Some(0.0);
    }
    let brevity = if prefer_short { (40.0 - hay.len() as f32).max(0.0) / 10.0 } else { 0.0 };

    let starts: Vec<usize> = (0..hay.len()).filter(|&i| hay[i..].starts_with(&needle)).collect();
    if let Some(&at) = starts.iter().find(|&&i| is_boundary(&hay, i)) {
        return Some(300.0 + brevity - at as f32 * 0.05);
    }
    let letters: Vec<char> = needle.iter().copied().filter(|c| *c != ' ').collect();
    if acronym(&hay, &letters) {
        return Some(200.0 + brevity);
    }
    if let Some(&at) = starts.first() {
        return Some(100.0 + brevity - at as f32 * 0.05);
    }

    let mut total: f32 = 0.0;
    let mut from = 0;
    let mut previous: isize = -2;
    for &ch in &letters {
        let at = (from..hay.len()).find(|&i| hay[i] == ch)?;
        total += if at as isize == previous + 1 { 8.0 } else { 1.0 };
        if is_boundary(&hay, at) {
            total += 5.0;
        }
        previous = at as isize;
        from = at + 1;
    }
    Some(total.min(90.0) + brevity)
}

/// True when each query character starts a successive word: "cu" in "Create User".
fn acronym(hay: &[char], needle: &[char]) -> bool {
    let initials: Vec<char> = (0..hay.len()).filter(|&i| is_boundary(hay, i) && hay[i].is_alphanumeric()).map(|i| hay[i]).collect();
    let mut it = initials.iter();
    needle.iter().all(|c| it.any(|i| i == c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str, q: &str) -> f32 {
        score(text, q).unwrap_or(-1.0)
    }

    #[test]
    fn subsequence_case_insensitive() {
        assert!(s("Get User", "guse") > 0.0);
        assert!(s("Get User", "GET") > 0.0);
        assert!(score("Get User", "xyz").is_none());
        assert!(score("Get User", "resu").is_none());
    }

    #[test]
    fn ranking() {
        assert!(s("Create User", "create") > s("Create User", "cur"));
        assert!(s("Create User", "cu") > s("Accumulate", "cu"));
        assert!(s("Users", "users") > s("Users Administration", "users"));
        assert_eq!(score("anything", ""), Some(0.0));
        let names = ["List Users", "Create User", "Delete User", "Gzipped", "Huge Page"];
        let best = names.iter().max_by(|a, b| s(a, "gzip").total_cmp(&s(b, "gzip"))).unwrap();
        assert_eq!(*best, "Gzipped");
    }

    #[test]
    fn spaces_in_the_query_match_as_typed() {
        // Typed in full, a multi-word name is a whole-word match.
        assert!(s("New request", "new request") >= 300.0);
        assert!(s("New request", "new  req") >= 300.0);
        // Scattered matching still skips the spaces.
        assert!(s("Get User", "g u") > 0.0);
        assert!(score("Get User", "  ") == Some(0.0));
    }

    #[test]
    fn score_any_length_ties_equal_matches() {
        assert_eq!(score_any_length("New request", "new"), score_any_length("New folder", "new"));
        assert!(s("New folder", "new") > s("New request", "new"));
    }

    #[test]
    fn a_whole_word_beats_a_scattered_match() {
        assert!(s("Update pet", "pet") > s("Open collection folder", "pet"));
        assert!(s("Update pet", "pet") > s("Import Postman environment", "pet"));
    }
}
