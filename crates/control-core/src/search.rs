//! Ranking for the one search box (SPEC §4.2): exact and prefix matches first,
//! then word starts, then substrings, then in-order letters.

/// A score (higher is better) or `None` when `query` doesn't match `text`.
pub fn score(query: &str, text: &str) -> Option<u32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(1);
    }
    let t = text.to_lowercase();
    if t == q {
        return Some(1000);
    }
    if t.starts_with(&q) {
        return Some(900 - (t.len().min(100) as u32));
    }
    let word_start = t.match_indices(&q).any(|(i, _)| i == 0 || !t.as_bytes()[i - 1].is_ascii_alphanumeric());
    if word_start {
        return Some(700 - (t.len().min(100) as u32));
    }
    if t.contains(&q) {
        return Some(500 - (t.len().min(100) as u32));
    }
    // In-order letters (fzf-like), only for 3+ characters so short queries stay strict.
    if q.chars().count() >= 3 {
        let mut it = t.chars();
        if q.chars().filter(|c| !c.is_whitespace()).all(|c| it.any(|x| x == c)) {
            return Some(100);
        }
    }
    None
}

/// The best score over several fields (name first, then id, then description).
pub fn best(query: &str, fields: &[&str]) -> Option<u32> {
    fields.iter().enumerate().filter_map(|(i, f)| score(query, f).map(|s| if i == 0 { s + 50 } else { s.saturating_sub(i as u32 * 20) })).max()
}

/// An exact alias beats every other match (PLAN-10x "learn the user": alias, then title, then keywords).
pub const ALIAS: u32 = 5000;

/// `best` with the app's aliases first: an exact alias scores [`ALIAS`]; an alias that starts with the query counts
/// like a keyword.
pub fn with_aliases(query: &str, aliases: &[String], fields: &[&str]) -> Option<u32> {
    let q = crate::aliases::normalize(query);
    if let Some(q) = &q {
        if aliases.iter().any(|a| a == q) {
            return Some(ALIAS);
        }
    }
    let alias_prefix = q.as_ref().is_some_and(|q| aliases.iter().any(|a| a.starts_with(q.as_str()))).then_some(650);
    best(query, fields).max(alias_prefix).or(alias_prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exact_alias_comes_first() {
        let al = vec!["ff".to_string()];
        assert_eq!(with_aliases("FF", &al, &["Firefox"]), Some(ALIAS));
        assert!(with_aliases("ff", &[], &["ff"]).unwrap() < ALIAS, "a title called ff is below an alias");
        assert_eq!(with_aliases("f", &al, &["Zed"]), Some(650), "an alias prefix counts like a keyword");
        assert_eq!(with_aliases("zz", &al, &["Zed"]), None);
        assert_eq!(with_aliases("zed", &[], &["Zed"]), best("zed", &["Zed"]));
    }

    #[test]
    fn ranking() {
        let q = "disc";
        let a = score(q, "Discord").unwrap();
        let b = score(q, "Microsoft Discovery").unwrap();
        let c = score(q, "nodisc").unwrap();
        assert!(a > b && b > c);
        assert_eq!(score("zed", "Zed"), Some(1000));
        assert!(score("obss", "OBS Studio").is_some());
        assert!(score("zz", "Zen Browser").is_none());
        assert!(score("", "x").is_some());
        assert!(
            best("discord", &["Discord", "com.discordapp.Discord"]).unwrap() > best("discord", &["Vesktop", "dev.vencord.Vesktop discord client"]).unwrap()
        );
    }
}
