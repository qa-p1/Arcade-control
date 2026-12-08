//! Small text helpers shared by the parsers and the UI.

/// Quotes one argument for a POSIX shell. Every argument in an elevated
/// script goes through this (SPEC §6).
pub fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./=:+@%,".contains(&b)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Human size in the kit's style ("1.5 GB", "350 MB", "12 kB").
pub fn size(bytes: u64) -> String {
    const K: f64 = 1000.0;
    let b = bytes as f64;
    if b >= K * K * K {
        format!("{:.1} GB", b / (K * K * K))
    } else if b >= K * K {
        let mb = b / (K * K);
        if mb >= 100.0 {
            format!("{mb:.0} MB")
        } else {
            format!("{mb:.1} MB")
        }
    } else if b >= K {
        format!("{:.0} kB", b / K)
    } else {
        format!("{bytes} B")
    }
}

/// Parses sizes as printed by package tools: "12.5 MiB", "350 KiB", "1,2 GB", "800 B".
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().replace(',', ".");
    let (num, unit) = match s.find(|c: char| c.is_ascii_alphabetic()) {
        Some(i) => (s[..i].trim(), s[i..].trim()),
        None => (s.as_str(), "B"),
    };
    let n: f64 = num.parse().ok()?;
    let mul = match unit.to_ascii_lowercase().as_str() {
        "b" | "" => 1.0,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        "tib" => 1024.0f64.powi(4),
        "kb" | "k" => 1000.0,
        "mb" | "m" => 1e6,
        "gb" | "g" => 1e9,
        "tb" | "t" => 1e12,
        _ => return None,
    };
    Some((n * mul).round() as u64)
}

/// Lower case with every non-alphanumeric run collapsed to one '-': the key
/// used to compare names across sources ("Visual Studio Code" ~ "visual-studio-code").
pub fn slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut dash = false;
    for c in s.chars().flat_map(|c| c.to_lowercase()) {
        if c.is_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Kit error wording: "Couldn't <verb> <thing>. <Reason>. <What to do>." (PLAN §0.8)
pub fn couldnt(verb_thing: &str, reason: &str, todo: &str) -> String {
    let mut s = format!("Couldn't {verb_thing}.");
    for part in [reason, todo] {
        let p = part.trim().trim_end_matches('.');
        if !p.is_empty() {
            s.push(' ');
            s.push_str(p);
            s.push('.');
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("zen-browser-bin"), "zen-browser-bin");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("$(rm -rf /)"), "'$(rm -rf /)'");
        assert_eq!(shell_quote("a;b"), "'a;b'");
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("12.5 MiB"), Some(13_107_200));
        assert_eq!(parse_size("350 KiB"), Some(358_400));
        assert_eq!(parse_size("1,5 GiB"), Some(1_610_612_736));
        assert_eq!(parse_size("800 B"), Some(800));
        assert_eq!(parse_size("2 MB"), Some(2_000_000));
        assert_eq!(parse_size("x"), None);
        assert_eq!(size(1_500_000_000), "1.5 GB");
        assert_eq!(size(350_000_000), "350 MB");
        assert_eq!(size(9_800_000), "9.8 MB");
        assert_eq!(size(12_000), "12 kB");
    }

    #[test]
    fn slugs_and_wording() {
        assert_eq!(slug("Visual Studio Code"), "visual-studio-code");
        assert_eq!(slug("  OBS  Studio!! "), "obs-studio");
        assert_eq!(
            couldnt("uninstall Discord", "Flatpak said it is in use", "Quit it and try again"),
            "Couldn't uninstall Discord. Flatpak said it is in use. Quit it and try again."
        );
    }
}
