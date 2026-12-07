//! Parsers for every tool's output. Machine formats where they exist (JSON,
//! TSV columns, D-Bus/REST); `LC_ALL=C` text otherwise, each with a fixture per
//! tool version in `fixtures/` (PLAN §1).

pub mod linux;
pub mod macos;
pub mod windows;

/// "Sun Sep 14 10:12:01 2025" (C-locale `%c`) or "2025-10-09T09:12:44+02:00" → Unix seconds (UTC, offset ignored for `%c`).
pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let y: i64 = s[0..4].parse().ok()?;
        let m: u32 = s[5..7].parse().ok()?;
        let d: u32 = s[8..10].parse().ok()?;
        let (hh, mm, ss) = if s.len() >= 19 { (s[11..13].parse().ok()?, s[14..16].parse().ok()?, s[17..19].parse().ok()?) } else { (0, 0, 0) };
        return Some(days_from_civil(y, m, d) * 86400 + hh * 3600 + mm * 60 + ss);
    }
    let w: Vec<&str> = s.split_whitespace().collect();
    // Www Mmm dd hh:mm:ss yyyy
    if w.len() >= 5 {
        let m = month(w[1])?;
        let d: u32 = w[2].parse().ok()?;
        let t: Vec<i64> = w[3].split(':').filter_map(|x| x.parse().ok()).collect();
        let y: i64 = w[4].parse().ok()?;
        if t.len() == 3 {
            return Some(days_from_civil(y, m, d) * 86400 + t[0] * 3600 + t[1] * 60 + t[2]);
        }
    }
    None
}

fn month(s: &str) -> Option<u32> {
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == s).map(|i| i as u32 + 1)
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Compares versions the way package tools mostly agree on: numeric runs as
/// numbers, everything else as text, epochs (`1:`) first.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let split_epoch = |v: &str| match v.split_once(':') {
        Some((e, r)) if e.bytes().all(|b| b.is_ascii_digit()) => (e.parse::<u64>().unwrap_or(0), r.to_string()),
        _ => (0, v.to_string()),
    };
    let (ea, ra) = split_epoch(a);
    let (eb, rb) = split_epoch(b);
    if ea != eb {
        return ea.cmp(&eb);
    }
    let parts = |s: &str| -> Vec<(bool, String)> {
        let mut v = Vec::new();
        let mut cur = String::new();
        let mut num = false;
        for c in s.chars() {
            let isn = c.is_ascii_digit();
            if !c.is_ascii_alphanumeric() {
                if !cur.is_empty() {
                    v.push((num, std::mem::take(&mut cur)));
                }
                continue;
            }
            if !cur.is_empty() && isn != num {
                v.push((num, std::mem::take(&mut cur)));
            }
            num = isn;
            cur.push(c);
        }
        if !cur.is_empty() {
            v.push((num, cur));
        }
        v
    };
    let (pa, pb) = (parts(&ra), parts(&rb));
    for i in 0..pa.len().max(pb.len()) {
        match (pa.get(i), pb.get(i)) {
            (Some((true, x)), Some((true, y))) => {
                let o = x.trim_start_matches('0').len().cmp(&y.trim_start_matches('0').len()).then(x.trim_start_matches('0').cmp(y.trim_start_matches('0')));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some((_, x)), Some((_, y))) => {
                let o = x.cmp(y);
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => break,
        }
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;

    #[test]
    fn dates() {
        assert_eq!(parse_date("Thu Jan  1 00:00:00 1970"), Some(0));
        assert_eq!(parse_date("Sun Sep 14 10:12:01 2025"), Some(1_757_844_721));
        assert_eq!(parse_date("2025-10-09T09:12:44.12+02:00"), Some(1_760_001_164));
        assert_eq!(parse_date("nope"), None);
    }

    #[test]
    fn versions() {
        assert_eq!(version_cmp("1.23.4b-1", "1.23.5b-1"), Less);
        assert_eq!(version_cmp("0.215.2", "0.214.6"), Greater);
        assert_eq!(version_cmp("1:25.2.6-1", "25.9-1"), Greater);
        assert_eq!(version_cmp("2025.12.02", "2025.11.12"), Greater);
        assert_eq!(version_cmp("1.0", "1.0.0"), Less);
        assert_eq!(version_cmp("1.0", "1.0"), Equal);
    }
}
