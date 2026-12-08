//! Logs (SPEC §4.7): the journal, the Event Log and the unified log, this boot
//! and warnings/errors by default, filterable by app, service, level and text.

use control_sources::ScanCx;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Critical,
    Error,
    Warning,
    Info,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Critical => "Critical",
            Level::Error => "Error",
            Level::Warning => "Warning",
            Level::Info => "Info",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub at_ms: i64,
    pub level: Level,
    /// The program that wrote it.
    pub source: String,
    /// Service/unit, when there is one.
    pub unit: Option<String>,
    pub message: String,
    /// A crash (core dump, Application Error 1000, a Fault).
    pub crash: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Include info-level lines.
    pub all_levels: bool,
    /// Earlier boots too (journal) / last 24 h (others).
    pub older: bool,
    pub limit: usize,
}

pub fn read(cx: &ScanCx, q: &Query) -> Result<Vec<Line>, String> {
    let limit = if q.limit == 0 { 2000 } else { q.limit }.to_string();
    let mut v = match cx.os {
        "linux" => {
            let mut a = vec!["-o", "json", "--no-pager", "-r", "-n", &limit];
            if !q.older {
                a.push("-b");
            }
            if !q.all_levels {
                a.extend(["-p", "warning"]);
            }
            parse_journal(&cx.run_ok("journalctl", &a)?)
        }
        "windows" => {
            let levels = if q.all_levels { "1,2,3,4" } else { "1,2,3" };
            let since = if q.older { "(Get-Date).AddDays(-1)" } else { "(Get-CimInstance Win32_OperatingSystem).LastBootUpTime" };
            let script = format!(
                "$o=Get-WinEvent -FilterHashtable @{{LogName='Application','System';Level={levels};StartTime={since}}} -MaxEvents {limit} -ErrorAction SilentlyContinue|Select-Object @{{n='TimeCreated';e={{$_.TimeCreated.ToString('o')}}}},Id,Level,ProviderName,LogName,Message;ConvertTo-Json -InputObject @($o) -Compress"
            );
            parse_events(&control_sources::windows::ps(cx, "events", &script)?)
        }
        _ => {
            let pred = if q.all_levels { "messageType >= 0" } else { "messageType == error OR messageType == fault" };
            let last = if q.older { "24h" } else { "boot" };
            let a = ["show", "--style", "ndjson", "--last", last, "--predicate", pred];
            let mut v = parse_unified(&cx.run_ok("log", &a)?);
            v.reverse();
            v.truncate(limit.parse().unwrap_or(2000));
            v
        }
    };
    v.sort_by(|a, b| b.at_ms.cmp(&a.at_ms));
    Ok(v)
}

/// `journalctl -o json` (MESSAGE may be a byte array).
pub fn parse_journal(text: &str) -> Vec<Line> {
    text.lines()
        .filter_map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).ok()?;
            let msg = match &v["MESSAGE"] {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Array(a) => String::from_utf8_lossy(&a.iter().filter_map(|b| b.as_u64().map(|b| b as u8)).collect::<Vec<_>>()).to_string(),
                _ => return None,
            };
            let prio: u8 = v["PRIORITY"].as_str().and_then(|p| p.parse().ok()).unwrap_or(6);
            let at = v["__REALTIME_TIMESTAMP"].as_str().and_then(|t| t.parse::<i64>().ok()).unwrap_or(0) / 1000;
            let crash = v.get("COREDUMP_EXE").is_some();
            let source = v["COREDUMP_COMM"].as_str().or(v["SYSLOG_IDENTIFIER"].as_str()).or(v["_COMM"].as_str()).unwrap_or("").to_string();
            Some(Line {
                at_ms: at,
                level: match prio {
                    0..=2 => Level::Critical,
                    3 => Level::Error,
                    4 => Level::Warning,
                    _ => Level::Info,
                },
                source,
                unit: v["_SYSTEMD_UNIT"].as_str().map(String::from),
                message: msg,
                crash,
            })
        })
        .collect()
}

/// `Get-WinEvent` JSON. Level: 1 critical, 2 error, 3 warning, 4 info.
pub fn parse_events(json: &str) -> Vec<Line> {
    let v: serde_json::Value = serde_json::from_str(json.trim().trim_start_matches('\u{feff}')).unwrap_or_default();
    let arr = match v {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Null => Vec::new(),
        o => vec![o],
    };
    arr.into_iter()
        .map(|x| {
            let provider = x["ProviderName"].as_str().unwrap_or("").to_string();
            let msg = x["Message"].as_str().unwrap_or("").replace("\r\n", "\n");
            let crash = (provider == "Application Error" && x["Id"] == 1000) || provider == "Windows Error Reporting";
            let source = if crash {
                msg.lines().next().and_then(|l| l.split(": ").nth(1)).map(|s| s.split(',').next().unwrap_or(s).to_string()).unwrap_or(provider.clone())
            } else {
                provider.clone()
            };
            Line {
                at_ms: x["TimeCreated"].as_str().and_then(iso_ms).unwrap_or(0),
                level: match x["Level"].as_i64() {
                    Some(1) => Level::Critical,
                    Some(2) => Level::Error,
                    Some(3) => Level::Warning,
                    _ => Level::Info,
                },
                source,
                unit: (provider == "Service Control Manager").then(|| msg.split(" service").next().unwrap_or("").trim_start_matches("The ").to_string()),
                message: msg,
                crash,
            }
        })
        .collect()
}

/// `log show --style ndjson`.
pub fn parse_unified(text: &str) -> Vec<Line> {
    text.lines()
        .filter_map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).ok()?;
            let ty = v["messageType"].as_str().unwrap_or("Default");
            Some(Line {
                at_ms: v["timestamp"].as_str().and_then(iso_ms).unwrap_or(0),
                level: match ty {
                    "Fault" => Level::Critical,
                    "Error" => Level::Error,
                    _ => Level::Info,
                },
                source: v["process"].as_str().unwrap_or("").into(),
                unit: v["subsystem"].as_str().filter(|s| !s.is_empty()).map(String::from),
                message: v["eventMessage"].as_str().unwrap_or("").into(),
                crash: ty == "Fault",
            })
        })
        .collect()
}

/// "2025-10-09T09:12:44.0000000+02:00" / "2025-10-09 09:12:44.123456+0200" → ms UTC.
pub fn iso_ms(s: &str) -> Option<i64> {
    let base = control_sources::parse::parse_date(&s.replace(' ', "T"))?;
    let frac_ms = s
        .get(19..)
        .and_then(|r| r.strip_prefix('.'))
        .map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
        .map(|d| format!("{d:0<3}")[..3].parse::<i64>().unwrap_or(0))
        .unwrap_or(0);
    let tz = s.get(19..).and_then(|r| r.find(['+', '-']).map(|i| &r[i..])).unwrap_or("");
    let off = if tz.len() >= 5 {
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let d: String = tz[1..].chars().filter(|c| c.is_ascii_digit()).collect();
        sign * (d.get(0..2)?.parse::<i64>().ok()? * 3600 + d.get(2..4)?.parse::<i64>().ok()? * 60)
    } else {
        0
    };
    Some((base - off) * 1000 + frac_ms)
}

/// Filters by app/service name, level and text (all case-insensitive).
pub fn filter<'a>(lines: &'a [Line], text: &str, min: Level) -> Vec<&'a Line> {
    let t = text.to_lowercase();
    lines
        .iter()
        .filter(|l| l.level <= min)
        .filter(|l| {
            t.is_empty()
                || l.source.to_lowercase().contains(&t)
                || l.message.to_lowercase().contains(&t)
                || l.unit.as_deref().map(|u| u.to_lowercase().contains(&t)).unwrap_or(false)
        })
        .collect()
}

/// Recent errors and crashes for one app (its details pane), by its names.
pub fn for_app<'a>(lines: &'a [Line], names: &[&str]) -> Vec<&'a Line> {
    let ns: Vec<String> = names.iter().filter(|n| n.len() >= 3).map(|n| n.to_lowercase()).collect();
    lines
        .iter()
        .filter(|l| l.level <= Level::Error)
        .filter(|l| ns.iter().any(|n| l.source.to_lowercase() == *n || l.unit.as_deref().map(|u| u.to_lowercase().contains(n.as_str())).unwrap_or(false)))
        .take(20)
        .collect()
}

/// "Copy for an issue": a short Markdown block.
pub fn for_issue(app: &str, version: &str, os: &str, lines: &[&Line]) -> String {
    let mut s = format!("**{app} {version}** on {os}\n\n```\n");
    for l in lines {
        s.push_str(&format!("{} {} {}: {}\n", l.at_ms, l.level.label(), l.source, l.message.lines().next().unwrap_or("")));
    }
    s.push_str("```\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_sources::fixture;

    #[test]
    fn journal() {
        let v = parse_journal(&fixture("journal/256/boot-warnings.ndjson"));
        assert_eq!(v.len(), 4);
        assert_eq!(v[0].level, Level::Error);
        assert!(v[2].crash && v[2].source == "obsidian");
        assert_eq!(v[3].message, "failed to start");
        assert_eq!(for_app(&v, &["obsidian"]).len(), 1);
        assert_eq!(filter(&v, "docker", Level::Warning).len(), 1);
    }

    #[test]
    fn event_log_and_unified() {
        let e = parse_events(&fixture("windows/events/Get-WinEvent.json"));
        assert_eq!(e.len(), 3);
        assert!(e[0].crash && e[0].source == "Discord.exe");
        assert_eq!(e[1].unit.as_deref(), Some("Steam Client Service"));
        assert_eq!(e[0].at_ms, iso_ms("2025-10-09T07:12:44Z").unwrap());
        let u = parse_unified(&fixture("log/macos15/errors.ndjson"));
        assert_eq!(u[0].source, "Discord");
        assert_eq!(u[1].level, Level::Critical);
        assert_eq!(u[0].at_ms % 1000, 123);
    }
}
