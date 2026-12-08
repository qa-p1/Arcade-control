//! macOS sources: Homebrew formulae and casks, the Mac App Store (`mas`),
//! app bundles in the Applications folders, and `.pkg` receipts.

use std::path::{Path, PathBuf};

use control_core::model::{Available, Kind, Record, SourceId, Update};
use control_core::ops::Op;
use control_core::plan::{Check, Cmd, Plan, Step};

use crate::parse::macos as p;
use crate::{leftovers, Details, RemoveOpts, ScanCx, Source};

fn title(verb: &str, recs: &[Record], what: &str) -> String {
    if recs.len() == 1 {
        format!("{verb} {}", recs[0].name)
    } else {
        format!("{verb} {} {what}", recs.len())
    }
}

/// The user who owns the home folder (for the elevated Trash).
fn user(cx: &ScanCx) -> String {
    cx.home.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

#[cfg(unix)]
fn root_owned(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(p).map(|m| m.uid() == 0).unwrap_or(false)
}

#[cfg(not(unix))]
fn root_owned(_p: &Path) -> bool {
    false
}

/// Trash a bundle as the user when they own it, otherwise one elevated step.
pub fn trash_bundle(cx: &ScanCx, path: &Path) -> Step {
    if root_owned(path) {
        Step::Elevated { ops: vec![Op::TrashBundle { path: path.display().to_string(), user: user(cx) }] }
    } else {
        Step::Trash { paths: vec![path.to_path_buf()] }
    }
}

fn data_for(cx: &ScanCx, r: &Record, plan: &mut Plan) {
    let mut names = vec![r.name.as_str()];
    if let Some(b) = r.extra("bundleId") {
        names.push(b);
    }
    let found = leftovers::find(cx, &names);
    if !found.is_empty() {
        plan.steps.push(Step::Trash { paths: found.iter().map(|f| f.0.clone()).collect() });
        plan.effects.freed += found.iter().map(|f| f.1 as i64).sum::<i64>();
        plan.effects.data.extend(found);
    }
}

pub struct Brew {
    pub cask: bool,
}

impl Brew {
    fn src(&self) -> SourceId {
        if self.cask {
            SourceId::Cask
        } else {
            SourceId::Brew
        }
    }
    fn flag(&self) -> &'static str {
        if self.cask {
            "--cask"
        } else {
            "--formula"
        }
    }
}

impl Source for Brew {
    fn id(&self) -> SourceId {
        self.src()
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("brew")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let all = p::brew_info(&cx.run_ok("brew", &["info", "--json=v2", "--installed"])?)?;
        Ok(all
            .into_iter()
            .filter(|r| r.source == self.src())
            .map(|mut r| {
                if let Some(p) = &r.install_path {
                    r.size = p.exists().then(|| crate::tree_size(p));
                }
                if r.extra("dependency").is_some() {
                    r.kind = Kind::System;
                }
                r
            })
            .collect())
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        let mut d = Details::default();
        d.depends = rec.extra("depends").map(|s| s.split(' ').map(String::from).collect()).unwrap_or_default();
        if !self.cask {
            d.required_by = cx.run_ok("brew", &["uses", "--installed", &rec.id]).map(|o| o.split_whitespace().map(String::from).collect()).unwrap_or_default();
        }
        d.data = match rec.extra("zap") {
            Some(z) => z
                .lines()
                .map(|l| PathBuf::from(l.replacen('~', &cx.home.display().to_string(), 1)))
                .filter(|p| p.exists())
                .map(|p| {
                    let s = crate::tree_size(&p);
                    (p, s)
                })
                .collect(),
            None => leftovers::find(cx, &[&rec.name]),
        };
        Ok(d)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(title("Uninstall", recs, "packages"));
        // Never --zap: it deletes the cask's data outright. Its zap paths in the home folder go to the Trash instead.
        let c = Cmd::new("brew", &["uninstall", self.flag()]);
        plan = plan.step(Step::Run { cmd: c.args(recs.iter().map(|r| r.id.clone())) });
        for r in recs {
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
            plan.effects.freed += r.size.unwrap_or(0) as i64;
            if opts.data {
                if self.cask && r.extra("zap").is_some() {
                    let zap: Vec<(PathBuf, u64)> = self.details(cx, r)?.data.into_iter().filter(|d| d.0.starts_with(&cx.home)).collect();
                    if !zap.is_empty() {
                        plan.steps.push(Step::Trash { paths: zap.iter().map(|d| d.0.clone()).collect() });
                        plan.effects.freed += zap.iter().map(|d| d.1 as i64).sum::<i64>();
                        plan.effects.data.extend(zap);
                    }
                } else {
                    data_for(cx, r, &mut plan);
                }
            }
        }
        let required: Vec<String> = if self.cask {
            Vec::new()
        } else {
            recs.iter().flat_map(|r| self.details(cx, r).map(|d| d.required_by).unwrap_or_default()).filter(|n| !recs.iter().any(|r| &r.id == n)).collect()
        };
        if !required.is_empty() {
            plan.review.warnings.push(format!("Other packages need this: {}. Homebrew will refuse until they're removed.", required.join(", ")));
        }
        plan.review.method = format!("brew uninstall{}", if opts.data && !plan.effects.data.is_empty() { "; its data goes to the Trash" } else { "" });
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source: self.src(), id: r.id.clone() }).collect() });
        plan.rescan = vec![self.src(), SourceId::Bundle];
        Ok(plan)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        let out = cx.run("brew", &["search", self.flag(), q])?;
        Ok(p::brew_search(&out.stdout)
            .into_iter()
            .map(|mut a| {
                a.source = self.src();
                a
            })
            .collect())
    }
    fn plan_install(&self, _cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Install {}", pkg.name)).step(Step::Run { cmd: Cmd::new("brew", &["install", self.flag(), &pkg.id]) });
        plan.effects.installs.push((pkg.name.clone(), pkg.size));
        plan.review.method = "brew install (no permission needed)".into();
        plan.rescan = vec![self.src(), SourceId::Bundle];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        Ok(p::brew_outdated(&cx.run_ok("brew", &["outdated", "--json=v2", self.flag()])?)?.into_iter().filter(|u| u.source == self.src()).collect())
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} Homebrew package(s)", ups.len()))
            .step(Step::Run { cmd: Cmd::new("brew", &["upgrade", self.flag()]).args(ups.iter().map(|u| u.id.clone())) });
        plan.rescan = vec![self.src()];
        Ok(plan)
    }
}

pub struct Mas;

impl Source for Mas {
    fn id(&self) -> SourceId {
        SourceId::Mas
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("mas")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        Ok(p::mas_list(&cx.run_ok("mas", &["list"])?)
            .into_iter()
            .map(|mut r| {
                let app = cx.sys(&r.install_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
                r.kind = Kind::App;
                r.size = app.exists().then(|| crate::tree_size(&app));
                r
            })
            .collect())
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        // App Store apps are root-owned bundles: one elevated Trash, never `rm`.
        let mut plan = Plan::new(title("Uninstall", recs, "apps"));
        let ops: Vec<Op> =
            recs.iter().filter_map(|r| r.install_path.as_ref()).map(|p| Op::TrashBundle { path: p.display().to_string(), user: user(cx) }).collect();
        plan = plan.step(Step::Elevated { ops });
        for r in recs {
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
            plan.effects.freed += r.size.unwrap_or(0) as i64;
            if opts.data {
                data_for(cx, r, &mut plan);
            }
        }
        plan.review.method = "Moves it to the Trash (asks for permission once)".into();
        plan.rescan = vec![SourceId::Mas, SourceId::Bundle];
        Ok(plan)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        Ok(p::mas_search(&cx.run_ok("mas", &["search", q])?))
    }
    fn plan_install(&self, _cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Install {}", pkg.name)).step(Step::Run { cmd: Cmd::new("mas", &["install", &pkg.id]) });
        plan.review.method = "mas install (signed in to the App Store)".into();
        plan.rescan = vec![SourceId::Mas, SourceId::Bundle];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        Ok(p::mas_outdated(&cx.run_ok("mas", &["outdated"])?))
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} App Store app(s)", ups.len()))
            .step(Step::Run { cmd: Cmd::new("mas", &["upgrade"]).args(ups.iter().map(|u| u.id.clone())) });
        plan.rescan = vec![SourceId::Mas];
        Ok(plan)
    }
}

pub struct Bundles;

impl Bundles {
    fn dirs(cx: &ScanCx) -> Vec<PathBuf> {
        vec![cx.sys("/Applications"), cx.sys("/Applications/Utilities"), cx.home.join("Applications")]
    }
}

pub fn read_bundle(path: &Path) -> Option<Record> {
    let info = p::bundle_info(&std::fs::read(path.join("Contents/Info.plist")).ok()?).ok()?;
    let fallback = path.file_stem()?.to_string_lossy().to_string();
    let name = if info.name.is_empty() { fallback } else { info.name.clone() };
    let mut r = Record::new(SourceId::Bundle, path.display().to_string(), &name).with_version(info.version.clone());
    r.install_path = Some(path.to_path_buf());
    r.launcher = Some(path.display().to_string());
    r.extra.insert("bundleId".into(), info.id.clone());
    if let Some(f) = info.feed {
        r.extra.insert("feed".into(), f);
    }
    if path.join("Contents/_MASReceipt/receipt").exists() {
        r.extra.insert("mas".into(), "1".into());
    }
    r.scope = Some(if root_owned(path) { "system" } else { "user" }.into());
    r.kind = if info.id.starts_with("com.apple.") { Kind::System } else { Kind::App };
    r.installed =
        std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    Some(r)
}

impl Source for Bundles {
    fn id(&self) -> SourceId {
        SourceId::Bundle
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.os == "macos"
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let mut out = Vec::new();
        for d in Self::dirs(cx) {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let path = e.path();
                if path.extension().and_then(|x| x.to_str()) == Some("app") {
                    if let Some(mut r) = read_bundle(&path) {
                        r.size = Some(crate::tree_size(&path));
                        out.push(r);
                    }
                }
            }
        }
        Ok(out)
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        let mut names = vec![rec.name.as_str()];
        if let Some(b) = rec.extra("bundleId") {
            names.push(b);
        }
        let mut d = Details { data: leftovers::find(cx, &names), ..Default::default() };
        if let Some(b) = rec.extra("bundleId") {
            d.fields.push(("Bundle id".into(), b.into()));
        }
        if rec.extra("feed").is_some() {
            d.fields.push(("Updates".into(), "Updates itself".into()));
        }
        Ok(d)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(title("Uninstall", recs, "apps"));
        for r in recs {
            let path = r.install_path.clone().unwrap_or_else(|| PathBuf::from(&r.id));
            plan = plan.step(trash_bundle(cx, &path));
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
            plan.effects.freed += r.size.unwrap_or(0) as i64;
            if opts.data {
                data_for(cx, r, &mut plan);
            }
        }
        plan.review.method = if plan.ops().is_empty() { "Moves it to the Trash".into() } else { "Moves it to the Trash (asks for permission once)".into() };
        plan.steps.push(Step::Verify {
            checks: recs.iter().map(|r| Check::PathGone { path: r.install_path.clone().unwrap_or_else(|| PathBuf::from(&r.id)) }).collect(),
        });
        plan.rescan = vec![SourceId::Bundle];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        // Apps that update themselves through Sparkle: read their own feed (HTTPS only).
        let mut out = Vec::new();
        for r in self.scan(cx)? {
            let Some(feed) = r.extra("feed") else { continue };
            if r.extra("mas").is_some() {
                continue;
            }
            if let Some(latest) = cx.http.feed(feed).ok().and_then(|x| p::sparkle_latest(&x)) {
                if crate::parse::version_cmp(&latest, &r.version).is_gt() {
                    let mut u = Update {
                        source: SourceId::Bundle,
                        id: r.id.clone(),
                        name: r.name.clone(),
                        from: r.version.clone(),
                        to: latest,
                        extra: Default::default(),
                    };
                    u.extra.insert("selfUpdating".into(), "1".into());
                    out.push(u);
                }
            }
        }
        Ok(out)
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        // Self-updating apps update themselves: open them.
        let mut plan = Plan::new(format!("Open {} app(s) to update", ups.len()));
        for u in ups {
            plan = plan.step(Step::Run { cmd: Cmd::new("open", &[&u.id]) });
        }
        plan.review.method = "Opens the app; it installs its own update".into();
        Ok(plan)
    }
}

pub struct Pkgs;

/// Folders whose contents a receipt may list but Control never removes as a
/// whole (only the receipt's own files go).
fn pkg_launch_daemons(files: &[String]) -> Vec<String> {
    files
        .iter()
        .filter(|f| f.starts_with("/Library/LaunchDaemons/") && f.ends_with(".plist"))
        .filter_map(|f| Path::new(f).file_stem().map(|s| s.to_string_lossy().to_string()))
        .collect()
}

impl Source for Pkgs {
    fn id(&self) -> SourceId {
        SourceId::Pkg
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.os == "macos"
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let mut out = Vec::new();
        for id in cx.run_ok("pkgutil", &["--pkgs"])?.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("com.apple.")) {
            let Ok((ver, loc, time)) = cx.run_ok("pkgutil", &["--pkg-info-plist", id]).and_then(|x| p::pkg_info(&x)) else { continue };
            let mut r = Record::new(SourceId::Pkg, id, id).with_version(ver).with_kind(Kind::Cli);
            r.installed = time;
            r.scope = Some("system".into());
            r.extra.insert("location".into(), loc);
            r.description = "Installed from a .pkg".into();
            out.push(r);
        }
        Ok(out)
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        let files = p::pkg_files(&cx.run_ok("pkgutil", &["--only-files", "--files", &rec.id])?, rec.extra("location").unwrap_or("/"));
        Ok(Details {
            launchers: files.iter().filter(|f| f.contains(".app/Contents/MacOS/")).map(PathBuf::from).collect(),
            files: files.into_iter().map(PathBuf::from).collect(),
            ..Default::default()
        })
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], _opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(title("Remove", recs, "packages"));
        let mut ops = Vec::new();
        for r in recs {
            let files: Vec<String> = self.details(cx, r)?.files.iter().map(|f| f.display().to_string()).collect();
            for label in pkg_launch_daemons(&files) {
                ops.push(Op::LaunchDaemon { label, verb: "unload".into() });
            }
            plan.effects.removes.push((format!("{} {} ({} files)", r.name, r.version, files.len()), None));
            ops.push(Op::PkgRemove { id: r.id.clone(), files });
        }
        plan = plan.step(Step::Elevated { ops });
        plan.review.method = "Removes the files its receipt lists, then forgets the receipt (asks for permission once)".into();
        plan.review.warnings.push("Packages don't record files they create after installing; a leftover check runs afterwards.".into());
        plan.rescan = vec![SourceId::Pkg, SourceId::Bundle];
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::FakeHttp;
    use crate::{fixture, FakeRunner};
    use std::sync::Arc;

    fn cx(r: FakeRunner, root: &Path) -> ScanCx {
        ScanCx::test(
            "macos",
            root,
            Arc::new(r),
            Arc::new(FakeHttp::default().with("https://tool.example/appcast.xml", r#"<item><enclosure sparkle:shortVersionString="2.4"/></item>"#)),
        )
    }

    #[test]
    fn brew_plans() {
        let root = crate::temp_root("mac-brew");
        let c = cx(
            FakeRunner::new().answer("brew info --json=v2 --installed", &fixture("brew/4.6/info-installed.json")).answer("brew uses --installed ripgrep", ""),
            &root,
        );
        let casks = Brew { cask: true }.scan(&c).unwrap();
        assert_eq!(casks.len(), 2);
        let plan = Brew { cask: true }.plan_remove(&c, &casks[0..1], RemoveOpts { data: true }).unwrap();
        assert!(matches!(&plan.steps[0], Step::Run { cmd } if cmd.args == vec!["uninstall", "--cask", "discord"]));
        // Never --zap: its data goes to the Trash (SPEC §6).
        assert!(!format!("{plan:?}").contains("--zap"));
        assert_eq!(plan.effects.data.is_empty(), !plan.steps.iter().any(|s| matches!(s, Step::Trash { .. })));
        let f = Brew { cask: false }.scan(&c).unwrap();
        assert_eq!(f[1].kind, Kind::System, "dependency-only formulae are system");
    }

    #[test]
    fn bundles_scan_and_update() {
        let root = crate::temp_root("mac-bundles");
        let app = root.join("Applications/Tool.app/Contents");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("Info.plist"), r#"<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.vendor.Tool</string><key>CFBundleName</key><string>Tool</string><key>CFBundleShortVersionString</key><string>2.0</string><key>SUFeedURL</key><string>https://tool.example/appcast.xml</string></dict></plist>"#).unwrap();
        let c = cx(FakeRunner::new(), &root);
        let recs = Bundles.scan(&c).unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].extra("bundleId"), Some("com.vendor.Tool"));
        let ups = Bundles.updates(&c).unwrap();
        assert_eq!(ups[0].to, "2.4");
        let plan = Bundles.plan_remove(&c, &recs, RemoveOpts::default()).unwrap();
        if root_owned(&root.join("Applications/Tool.app")) {
            assert!(matches!(&plan.steps[0], Step::Elevated { .. }), "root-owned bundle needs permission");
        } else {
            assert!(matches!(&plan.steps[0], Step::Trash { .. }), "user-owned bundle goes to the Trash without permission");
        }
    }

    #[test]
    fn mas_and_pkgs() {
        let root = crate::temp_root("mac-pkg");
        let c = cx(
            FakeRunner::new()
                .answer("mas list", &fixture("mas/2.2/list.txt"))
                .answer("pkgutil --pkgs", &fixture("pkgutil/pkgs.txt"))
                .answer("pkgutil --pkg-info-plist com.vendor.tool.pkg", &fixture("pkgutil/info-vendor.plist"))
                .fail("pkgutil --pkg-info-plist us.zoom.pkg.videomeeting", 1, "No receipt")
                .answer("pkgutil --only-files --files com.vendor.tool.pkg", &fixture("pkgutil/files-vendor.txt")),
            &root,
        );
        let m = Mas.scan(&c).unwrap();
        let plan = Mas.plan_remove(&c, &m[0..1], RemoveOpts::default()).unwrap();
        assert_eq!(plan.ops(), vec![&Op::TrashBundle { path: "/Applications/Things 3.app".into(), user: "u".into() }]);
        let pk = Pkgs.scan(&c).unwrap();
        assert_eq!(pk.len(), 1, "Apple receipts are skipped");
        let plan = Pkgs.plan_remove(&c, &pk, RemoveOpts::default()).unwrap();
        let ops = plan.ops();
        assert_eq!(ops[0], &Op::LaunchDaemon { label: "com.vendor.tool.helper".into(), verb: "unload".into() });
        assert!(ops.iter().all(|o| o.validate().is_ok()));
    }
}
