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
    fields
        .iter()
        .enumerate()
        .filter_map(|(i, f)| score(query, f).map(|s| if i == 0 { s + 50 } else { s.saturating_sub(i as u32 * 20) }))
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(best("discord", &["Discord", "com.discordapp.Discord"]).unwrap() > best("discord", &["Vesktop", "dev.vencord.Vesktop discord client"]).unwrap());
    }
}
