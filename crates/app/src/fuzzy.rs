//! Subsequence matching for the command palette: "guse" finds "Get User".

/// Scores `text` against `query`; higher is better, `None` is no match.
pub fn score(text: &str, query: &str) -> Option<f32> {
    if query.is_empty() {
        return Some(0.0);
    }
    let hay: Vec<char> = text.to_lowercase().chars().collect();
    let mut total = 0.0;
    let mut from = 0;
    let mut previous: isize = -2;
    for ch in query.to_lowercase().chars() {
        let at = (from..hay.len()).find(|&i| hay[i] == ch)?;
        // Consecutive characters and word-boundary hits score more.
        total += if at as isize == previous + 1 { 8.0 } else { 1.0 };
        if at == 0 || matches!(hay[at - 1], ' ' | '/' | '_' | '.' | '-') {
            total += 5.0;
        }
        previous = at as isize;
        from = at + 1;
    }
    // Shorter names win ties.
    Some(total + (20.0 - text.chars().count() as f32).max(0.0) / 10.0)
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
}
