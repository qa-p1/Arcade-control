//! Developer package managers on every OS: cargo, pipx and npm (SPEC §4.1).

use std::collections::BTreeMap;
use std::path::PathBuf;

use control_core::model::{Kind, Record, SourceId, Update};
use control_core::plan::{Check, Cmd, Plan, Step};
use serde_json::Value;

use crate::{leftovers, Details, RemoveOpts, ScanCx, Source};

/// `~/.cargo/.crates2.json` → (crate, version, bins, from crates.io).
pub fn parse_crates2(text: &str) -> Vec<(String, String, Vec<String>, bool)> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let Some(m) = v.get("installs").and_then(Value::as_object) else { return Vec::new() };
    let mut out: Vec<_> = m
        .iter()
        .filter_map(|(k, info)| {
            let mut w = k.split(' ');
            let name = w.next()?.to_string();
            let ver = w.next().unwrap_or("").to_string();
            let registry = k.contains("(registry+");
            let bins = info.get("bins").and_then(Value::as_array).map(|a| a.iter().filter_map(|b| b.as_str().map(String::from)).collect()).unwrap_or_default();
            Some((name, ver, bins, registry))
        })
        .collect();
    out.sort();
    out
}

/// `pipx list --json` → (package, version, apps).
pub fn parse_pipx(text: &str) -> Vec<(String, String, Vec<String>)> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let Some(m) = v.get("venvs").and_then(Value::as_object) else { return Vec::new() };
    m.values()
        .filter_map(|venv| {
            let mp = venv.pointer("/metadata/main_package")?;
            Some((
                mp.get("package")?.as_str()?.to_string(),
                mp.get("package_version").and_then(Value::as_str).unwrap_or("").to_string(),
                mp.get("apps").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            ))
        })
        .collect()
}

/// `npm ls -g --json --depth=0` → (package, version).
pub fn parse_npm(text: &str) -> Vec<(String, String)> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let Some(m) = v.get("dependencies").and_then(Value::as_object) else { return Vec::new() };
    m.iter().map(|(k, d)| (k.clone(), d.get("version").and_then(Value::as_str).unwrap_or("").to_string())).collect()
}

fn cli(source: SourceId, id: &str, ver: &str, desc: String) -> Record {
    let mut r = Record::new(source, id, id).with_version(ver).with_kind(Kind::Cli);
    r.description = desc;
    r.scope = Some("user".into());
    r
}

fn simple_remove(cx: &ScanCx, source: SourceId, recs: &[Record], opts: RemoveOpts, cmd: impl Fn(&Record) -> Cmd, method: &str) -> Plan {
    let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} packages", recs.len()) });
    for r in recs {
        plan = plan.step(Step::Run { cmd: cmd(r) });
        plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
        if opts.data {
            let found = leftovers::find(cx, &[&r.id]);
            if !found.is_empty() {
                plan.steps.push(Step::Trash { paths: found.iter().map(|f| f.0.clone()).collect() });
                plan.effects.data.extend(found);
            }
        }
    }
    plan.review.method = method.into();
    plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source, id: r.id.clone() }).collect() });
    plan.rescan = vec![source];
    plan
}

fn newer(latest: &str, cur: &str) -> bool {
    !latest.is_empty() && crate::parse::version_cmp(latest, cur) == std::cmp::Ordering::Greater
}

pub struct Cargo;

impl Cargo {
    fn file(cx: &ScanCx) -> PathBuf {
        std::env::var_os("CARGO_HOME")
            .filter(|_| cx.root == std::path::Path::new("/"))
            .map(PathBuf::from)
            .unwrap_or_else(|| cx.home.join(".cargo"))
            .join(".crates2.json")
    }
}

impl Source for Cargo {
    fn id(&self) -> SourceId {
        SourceId::Cargo
    }
    fn available(&self, cx: &ScanCx) -> bool {
        Self::file(cx).is_file()
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let text = std::fs::read_to_string(Self::file(cx)).map_err(|e| e.to_string())?;
        Ok(parse_crates2(&text)
            .into_iter()
            .map(|(n, v, bins, reg)| {
                let mut r = cli(SourceId::Cargo, &n, &v, format!("Installs {}", bins.join(", ")));
                if !reg {
                    r.extra.insert("local".into(), "1".into());
                }
                r
            })
            .collect())
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        Ok(Details { data: leftovers::find(cx, &[&rec.id]), ..Default::default() })
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        Ok(simple_remove(cx, SourceId::Cargo, recs, opts, |r| Cmd::new("cargo", &["uninstall", &r.id]), "cargo uninstall"))
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        let mut out = Vec::new();
        for r in self.scan(cx)?.into_iter().filter(|r| r.extra("local").is_none()) {
            let Ok(body) = cx.http.get(&format!("https://crates.io/api/v1/crates/{}", r.id)) else { continue };
            let v: Value = serde_json::from_str(&body).unwrap_or_default();
            let latest = v.pointer("/crate/max_stable_version").and_then(Value::as_str).unwrap_or("");
            if newer(latest, &r.version) {
                out.push(Update {
                    source: SourceId::Cargo,
                    id: r.id.clone(),
                    name: r.name.clone(),
                    from: r.version.clone(),
                    to: latest.into(),
                    extra: BTreeMap::new(),
                });
            }
        }
        Ok(out)
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} crate(s)", ups.len()));
        for u in ups {
            plan = plan.step(Step::Run { cmd: Cmd::new("cargo", &["install", "--locked", &u.id]) });
        }
        plan.rescan = vec![SourceId::Cargo];
        Ok(plan)
    }
}

pub struct Pipx;

impl Source for Pipx {
    fn id(&self) -> SourceId {
        SourceId::Pipx
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("pipx")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        Ok(parse_pipx(&cx.run_ok("pipx", &["list", "--json"])?)
            .into_iter()
            .map(|(n, v, apps)| cli(SourceId::Pipx, &n, &v, format!("Installs {}", apps.join(", "))))
            .collect())
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        Ok(simple_remove(cx, SourceId::Pipx, recs, opts, |r| Cmd::new("pipx", &["uninstall", &r.id]), "pipx uninstall"))
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        let mut out = Vec::new();
        for r in self.scan(cx)? {
            let Ok(body) = cx.http.get(&format!("https://pypi.org/pypi/{}/json", r.id)) else { continue };
            let v: Value = serde_json::from_str(&body).unwrap_or_default();
            let latest = v.pointer("/info/version").and_then(Value::as_str).unwrap_or("");
            if newer(latest, &r.version) {
                out.push(Update {
                    source: SourceId::Pipx,
                    id: r.id.clone(),
                    name: r.name.clone(),
                    from: r.version.clone(),
                    to: latest.into(),
                    extra: BTreeMap::new(),
                });
            }
        }
        Ok(out)
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} pipx package(s)", ups.len()));
        for u in ups {
            plan = plan.step(Step::Run { cmd: Cmd::new("pipx", &["upgrade", &u.id]) });
        }
        plan.rescan = vec![SourceId::Pipx];
        Ok(plan)
    }
}

pub struct Npm;

impl Source for Npm {
    fn id(&self) -> SourceId {
        SourceId::Npm
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("npm")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        // `npm ls` exits 1 on peer problems but still prints the tree.
        let o = cx.run("npm", &["ls", "-g", "--json", "--depth=0"])?;
        Ok(parse_npm(&o.stdout)
            .into_iter()
            .map(|(n, v)| {
                let mut r = cli(SourceId::Npm, &n, &v, "Global npm package".into());
                if n == "npm" || n == "corepack" {
                    r.kind = Kind::System;
                }
                r
            })
            .collect())
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        Ok(simple_remove(cx, SourceId::Npm, recs, opts, |r| Cmd::new("npm", &["uninstall", "-g", &r.id]), "npm uninstall -g"))
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        let mut out = Vec::new();
        for r in self.scan(cx)? {
            let Ok(body) = cx.http.get(&format!("https://registry.npmjs.org/{}/latest", r.id.replace('/', "%2F"))) else { continue };
            let v: Value = serde_json::from_str(&body).unwrap_or_default();
            let latest = v.get("version").and_then(Value::as_str).unwrap_or("");
            if newer(latest, &r.version) {
                out.push(Update {
                    source: SourceId::Npm,
                    id: r.id.clone(),
                    name: r.name.clone(),
                    from: r.version.clone(),
                    to: latest.into(),
                    extra: BTreeMap::new(),
                });
            }
        }
        Ok(out)
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} npm package(s)", ups.len()));
        plan = plan.step(Step::Run { cmd: Cmd::new("npm", &["install", "-g"]).args(ups.iter().map(|u| format!("{}@latest", u.id))) });
        plan.rescan = vec![SourceId::Npm];
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::FakeHttp;
    use crate::{fixture, FakeRunner};
    use std::sync::Arc;

    #[test]
    fn parsers() {
        let c = parse_crates2(&fixture("cargo/crates2.json"));
        assert_eq!(c.len(), 3);
        assert_eq!(c[1], ("ripgrep".into(), "14.1.1".into(), vec!["rg".into()], true));
        assert!(!c[0].3, "path install");
        let p = parse_pipx(&fixture("pipx/1.7/list.json"));
        assert_eq!(p, vec![("yt-dlp".into(), "2025.11.12".into(), vec!["yt-dlp".into()])]);
        let n = parse_npm(&fixture("npm/10/ls-g.json"));
        assert_eq!(n.len(), 3);
        assert!(n.contains(&("@anthropic-ai/claude-code".into(), "2.0.50".into())));
    }

    #[test]
    fn cargo_scan_update_remove() {
        let root = crate::temp_root("cargo");
        std::fs::create_dir_all(root.join("home/u/.cargo")).unwrap();
        std::fs::write(root.join("home/u/.cargo/.crates2.json"), fixture("cargo/crates2.json")).unwrap();
        let http = FakeHttp::default().with("https://crates.io/api/v1/crates/ripgrep", &fixture("cargo/crates-io-ripgrep.json"));
        let cx = ScanCx::test("linux", &root, Arc::new(FakeRunner::new()), Arc::new(http));
        assert!(Cargo.available(&cx));
        let recs = Cargo.scan(&cx).unwrap();
        assert_eq!(recs.len(), 3);
        let ups = Cargo.updates(&cx).unwrap();
        assert_eq!(ups.len(), 1);
        assert_eq!(ups[0].to, "15.1.0");
        let plan = Cargo.plan_remove(&cx, &recs[1..2], RemoveOpts::default()).unwrap();
        assert!(matches!(&plan.steps[0], Step::Run { cmd } if cmd.display() == "cargo uninstall ripgrep"));
    }
}
