//! Subsequence matching for the command palette: "guse" finds "Get User".

fn is_boundary(chars: &[char], at: usize) -> bool {
    at == 0 || matches!(chars[at - 1], ' ' | '/' | '_' | '.' | '-' | ':' | '{' | '(')
}

/// Scores `text` against `query`; higher is better, `None` is no match.
///
/// Matches rank in tiers: a whole substring starting a word ("pet" in
/// "Update pet"), then the query as word initials ("cu" for "Create User"),
/// then a substring inside a word, then any scattered subsequence.
pub fn score(text: &str, query: &str) -> Option<f32> {
    if query.is_empty() {
        return Some(0.0);
    }
    let hay: Vec<char> = text.to_lowercase().chars().collect();
    let needle: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if needle.is_empty() {
        return Some(0.0);
    }
    // Shorter names win ties.
    let brevity = (40.0 - hay.len() as f32).max(0.0) / 10.0;

    let starts: Vec<usize> = (0..hay.len()).filter(|&i| hay[i..].starts_with(&needle)).collect();
    if let Some(&at) = starts.iter().find(|&&i| is_boundary(&hay, i)) {
        return Some(300.0 + brevity - at as f32 * 0.05);
    }
    if acronym(&hay, &needle) {
        return Some(200.0 + brevity);
    }
    if let Some(&at) = starts.first() {
        return Some(100.0 + brevity - at as f32 * 0.05);
    }

    let mut total: f32 = 0.0;
    let mut from = 0;
    let mut previous: isize = -2;
    for &ch in &needle {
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
    fn a_whole_word_beats_a_scattered_match() {
        assert!(s("Update pet", "pet") > s("Open collection folder", "pet"));
        assert!(s("Update pet", "pet") > s("Import Postman environment", "pet"));
    }
}
