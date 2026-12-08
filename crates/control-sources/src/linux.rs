//! Linux sources: pacman, AUR, Flatpak, Snap, AppImage and manual installs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use control_core::model::{Available, Kind, Record, SourceId, Update};
use control_core::ops::Op;
use control_core::plan::{Check, Cmd, Plan, Step};
use control_core::text::size;

use crate::parse::linux as p;
use crate::{desktop, leftovers, Details, Permission, RemoveOpts, ScanCx, Source};

const PRINT: &str = "--print-format=%n %v %s";

fn data_effects(plan: &mut Plan, cx: &ScanCx, names: &[&str], opts: RemoveOpts) {
    if !opts.data {
        return;
    }
    let found = leftovers::find(cx, names);
    if found.is_empty() {
        return;
    }
    plan.effects.freed += found.iter().map(|f| f.1 as i64).sum::<i64>();
    plan.steps.push(Step::Trash { paths: found.iter().map(|f| f.0.clone()).collect() });
    plan.effects.data.extend(found);
}

fn desktop_dirs(cx: &ScanCx) -> Vec<PathBuf> {
    vec![cx.sys("/usr/share/applications"), cx.sys("/usr/local/share/applications")]
}

/// Maps package → desktop entry for packages that own a launcher.
fn owned_launchers(cx: &ScanCx) -> HashMap<String, desktop::Entry> {
    let entries: Vec<desktop::Entry> = desktop_dirs(cx).iter().flat_map(|d| desktop::list(d)).filter(|e| !e.no_display && e.kind == "Application").collect();
    if entries.is_empty() {
        return HashMap::new();
    }
    let paths: Vec<String> = entries.iter().map(|e| real_path(cx, &e.path)).collect();
    let mut args: Vec<&str> = vec!["-Qo"];
    args.extend(paths.iter().map(String::as_str));
    let text = cx.run("pacman", &args).map(|o| o.stdout).unwrap_or_default();
    let mut out = HashMap::new();
    for (file, pkg) in p::pacman_qo(&text) {
        if let Some(e) = entries.iter().zip(&paths).find(|(_, p)| **p == file).map(|(e, _)| e.clone()) {
            out.entry(pkg).or_insert(e);
        }
    }
    out
}

/// The path as the system sees it (tests root their trees elsewhere).
fn real_path(cx: &ScanCx, p: &Path) -> String {
    match p.strip_prefix(&cx.root) {
        // Joined with `/` whatever the host: these are Linux paths (the tests also run on Windows).
        Ok(rel) if cx.root != Path::new("/") => rel.components().fold(String::new(), |acc, c| format!("{acc}/{}", c.as_os_str().to_string_lossy())),
        _ => p.display().to_string(),
    }
}

fn pac_record(source: SourceId, i: &p::PacInfo, launchers: &HashMap<String, desktop::Entry>) -> Record {
    let mut r = Record::new(source, &i.name, &i.name).with_version(&i.version);
    r.description = i.description.clone();
    r.size = i.size;
    r.installed = i.installed;
    r.scope = Some("system".into());
    if let Some(e) = launchers.get(&i.name) {
        r.name = if e.name.is_empty() { i.name.clone() } else { e.name.clone() };
        if !e.comment.is_empty() && r.description.is_empty() {
            r.description = e.comment.clone();
        }
        r.launcher = Some(e.id.clone());
        r.icon = Some(e.icon.clone()).filter(|s| !s.is_empty());
        r.kind = Kind::App;
    } else {
        r.kind = if i.explicit { Kind::Cli } else { Kind::System };
    }
    r.extra.insert("explicit".into(), if i.explicit { "1" } else { "0" }.into());
    if !i.url.is_empty() {
        r.extra.insert("url".into(), i.url.clone());
    }
    r
}

fn pac_details(cx: &ScanCx, rec: &Record) -> Result<Details, String> {
    let info = p::pacman_qi(&cx.run_ok("pacman", &["-Qi", &rec.id])?);
    let i = info.into_iter().next().unwrap_or_default();
    let files: Vec<PathBuf> = cx.run_ok("pacman", &["-Qlq", &rec.id]).unwrap_or_default().lines().filter(|l| !l.ends_with('/')).map(PathBuf::from).collect();
    let launchers = files.iter().filter(|f| f.extension().is_some_and(|e| e == "desktop")).cloned().collect();
    Ok(Details {
        depends: i.depends,
        required_by: i.required_by,
        data: leftovers::find(cx, &[&rec.id, &rec.name]),
        launchers,
        files,
        fields: vec![("URL".into(), i.url)],
        ..Default::default()
    })
}

fn pac_remove(cx: &ScanCx, source: SourceId, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
    let names: Vec<&str> = recs.iter().map(|r| r.id.as_str()).collect();
    let mut args = vec!["-Rsp", PRINT];
    args.extend(names.iter().copied());
    let out = cx.run("pacman", &args)?;
    if !out.success() {
        let msg = out.stderr.lines().find(|l| l.contains("error")).unwrap_or(out.stderr.trim()).to_string();
        // e.g. "error: failed to prepare transaction (could not satisfy dependencies)": something needs it.
        return Err(control_core::text::couldnt(&format!("plan removing {}", names.join(", ")), &msg, "Remove what needs it first, or keep it"));
    }
    let rows = p::pacman_print(&out.stdout);
    let title = if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} packages", recs.len()) };
    let mut plan = Plan::new(title);
    for (n, v, s) in &rows {
        let item = (format!("{n} {v}"), *s);
        if names.contains(&n.as_str()) {
            plan.effects.removes.push(item);
        } else {
            plan.effects.also_removes.push(item);
        }
        plan.effects.freed += s.unwrap_or(0) as i64;
    }
    plan.review.method = "pacman -Rns (asks for your password)".into();
    plan.review.dry_run = out.stdout;
    plan = plan.step(Step::Elevated { ops: vec![Op::PacmanRemove { packages: names.iter().map(|s| s.to_string()).collect(), cascade_deps: true }] });
    for r in recs {
        data_effects(&mut plan, cx, &[&r.id, &r.name], opts);
    }
    plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source, id: r.id.clone() }).collect() });
    plan.rescan = vec![SourceId::Pacman, SourceId::Aur];
    Ok(plan)
}

/// `pacman -Syu`: the only update path for repo packages (no partial upgrades, SPEC §4.2).
pub fn full_upgrade_plan(kernel_or_core: bool) -> Plan {
    let mut plan = Plan::new("Update all packages").step(Step::Elevated { ops: vec![Op::PacmanUpgradeAll] });
    plan.review.method = "pacman -Syu (asks for your password)".into();
    if kernel_or_core {
        plan.review.warnings.push("The kernel or a core package changes: restart afterwards.".into());
    }
    plan.rescan = vec![SourceId::Pacman, SourceId::Aur];
    plan
}

/// True when an install error means the sync db is older than the mirror (a 404):
/// the UI then offers "Update everything first" (SPEC §4.2).
pub fn stale_db(err: &str) -> bool {
    err.contains("404") || err.contains("failed retrieving file") || err.contains("target not found")
}

// ---------------------------------------------------------------- pacman

pub struct Pacman;

impl Source for Pacman {
    fn id(&self) -> SourceId {
        SourceId::Pacman
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("pacman")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let all = p::pacman_qi(&cx.run_ok("pacman", &["-Qi"])?);
        let foreign: HashSet<String> =
            p::name_version_lines(&cx.run("pacman", &["-Qm"]).map(|o| o.stdout).unwrap_or_default()).into_iter().map(|x| x.0).collect();
        let launchers = owned_launchers(cx);
        Ok(all.iter().filter(|i| !foreign.contains(&i.name)).map(|i| pac_record(SourceId::Pacman, i, &launchers)).collect())
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        pac_details(cx, rec)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        pac_remove(cx, SourceId::Pacman, recs, opts)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        let o = cx.run("pacman", &["-Ss", q])?;
        // Exit 1 with no output: nothing found.
        Ok(p::pacman_ss(&o.stdout))
    }
    fn plan_install(&self, cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let out = cx.run("pacman", &["-Sp", PRINT, &pkg.id])?;
        if !out.success() {
            let e = out.stderr.trim().to_string();
            return Err(control_core::text::couldnt(&format!("plan installing {}", pkg.name), &e, if stale_db(&e) { "Update everything first" } else { "" }));
        }
        let mut plan = Plan::new(format!("Install {}", pkg.name));
        for (n, v, s) in p::pacman_print(&out.stdout) {
            plan.effects.installs.push((format!("{n} {v}"), s));
        }
        plan.review.method = "pacman -S (asks for your password)".into();
        plan.review.dry_run = out.stdout;
        plan = plan.step(Step::Elevated { ops: vec![Op::PacmanInstall { packages: vec![pkg.id.clone()] }] });
        plan.steps.push(Step::Verify { checks: vec![Check::Present { source: SourceId::Pacman, id: pkg.id.clone(), version: None }] });
        plan.rescan = vec![SourceId::Pacman];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        if !cx.runner.exists("checkupdates") {
            return Err("Install pacman-contrib to check for updates without a partial upgrade.".into());
        }
        let o = cx.run("checkupdates", &["--nocolor"])?;
        match o.code {
            0 => Ok(p::checkupdates(&o.stdout, SourceId::Pacman)),
            2 => Ok(Vec::new()),
            _ => Err(o.stderr.trim().to_string()),
        }
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let core =
            ups.iter().any(|u| u.id.starts_with("linux") || control_core::protected::Protected::defaults("linux").packages.iter().any(|p| p.matches(&u.id)));
        Ok(full_upgrade_plan(core))
    }
}

// ---------------------------------------------------------------- AUR

pub struct Aur;

const AUR_RPC: &str = "https://aur.archlinux.org/rpc/v5";

impl Aur {
    fn clone_dir(cx: &ScanCx, base: &str) -> PathBuf {
        cx.cache_home.join("arcade/control/aur").join(base)
    }

    fn helper(cx: &ScanCx) -> Option<&'static str> {
        ["paru", "yay"].into_iter().find(|h| cx.runner.exists(h))
    }

    /// The build files for review: whole PKGBUILD (and .install) on first install,
    /// the diff since the installed copy on updates (decision 19).
    pub fn review_text(cx: &ScanCx, base: &str, update: bool) -> Result<(String, PathBuf), String> {
        let dir = Self::clone_dir(cx, base);
        let url = format!("https://aur.archlinux.org/{base}.git");
        let d = dir.display().to_string();
        let had = dir.join(".git").is_dir();
        if had {
            cx.run_ok("git", &["-C", &d, "fetch", "--quiet", "origin"])?;
        } else {
            std::fs::create_dir_all(dir.parent().unwrap_or(&dir)).map_err(|e| e.to_string())?;
            cx.run_ok("git", &["clone", "--quiet", &url, &d])?;
        }
        if update && had {
            let diff = cx.run_ok("git", &["-C", &d, "diff", "HEAD", "FETCH_HEAD", "--", "PKGBUILD", "*.install"])?;
            cx.run_ok("git", &["-C", &d, "merge", "--ff-only", "--quiet", "FETCH_HEAD"])?;
            return Ok((if diff.trim().is_empty() { "The build files did not change since the installed version.".into() } else { diff }, dir));
        }
        if had {
            cx.run_ok("git", &["-C", &d, "merge", "--ff-only", "--quiet", "FETCH_HEAD"])?;
        }
        let mut text = std::fs::read_to_string(dir.join("PKGBUILD")).map_err(|e| format!("PKGBUILD: {e}"))?;
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if e.path().extension().is_some_and(|x| x == "install") {
                    text.push_str(&format!("\n\n# ---- {} ----\n", e.file_name().to_string_lossy()));
                    text.push_str(&std::fs::read_to_string(e.path()).unwrap_or_default());
                }
            }
        }
        if update {
            text.insert_str(0, "# No earlier copy to compare with: the whole PKGBUILD follows.\n\n");
        }
        Ok((text, dir))
    }

    fn build_plan(cx: &ScanCx, name: &str, base: &str, update: bool) -> Result<Plan, String> {
        let (review, dir) = Self::review_text(cx, base, update)?;
        let mut plan = Plan::new(format!("{} {name} from the AUR", if update { "Update" } else { "Install" }));
        plan.review.dry_run = review;
        match Self::helper(cx) {
            Some(h) => {
                let mut cmd = Cmd::new(h, &["-S", "--noconfirm", "--sudo", "pkexec"]);
                if h == "paru" {
                    cmd = cmd.args(["--skipreview"]);
                } else {
                    cmd = cmd.args(["--answerdiff", "None", "--answerclean", "None", "--answeredit", "None"]);
                }
                cmd = cmd.arg(name);
                plan.review.method = format!("Built with {h} after this review; installing asks for your password");
                plan = plan.step(Step::Run { cmd });
            }
            None => {
                let mut build = Cmd::new("makepkg", &["--force", "--noconfirm", "--needed"]);
                build.cwd = Some(dir.clone());
                let pkgs = cx.run_ok("sh", &["-c", &format!("cd {} && makepkg --packagelist", control_core::text::shell_quote(&dir.display().to_string()))])?;
                let files: Vec<String> = pkgs.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.contains("-debug-")).collect();
                plan.review.method = "Built with makepkg after this review; installing asks for your password".into();
                plan = plan.step(Step::Run { cmd: build }).step(Step::Elevated { ops: vec![Op::PacmanInstallFiles { files }] });
            }
        }
        plan.steps.push(Step::Verify { checks: vec![Check::Present { source: SourceId::Aur, id: name.into(), version: None }] });
        plan.rescan = vec![SourceId::Aur];
        Ok(plan)
    }
}

impl Source for Aur {
    fn id(&self) -> SourceId {
        SourceId::Aur
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("pacman")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let o = cx.run("pacman", &["-Qmi"])?;
        let launchers = owned_launchers(cx);
        Ok(p::pacman_qi(&o.stdout).iter().map(|i| pac_record(SourceId::Aur, i, &launchers)).collect())
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        pac_details(cx, rec)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        pac_remove(cx, SourceId::Aur, recs, opts)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        if q.trim().len() < 2 {
            return Ok(Vec::new());
        }
        let body = cx.http.get(&format!("{AUR_RPC}/search/{}?by=name-desc", crate::http::enc(q.trim())))?;
        let mut v = p::aur_results(&body)?;
        v.sort_by(|a, b| {
            let votes = |x: &Available| x.extra.get("votes").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            votes(b).cmp(&votes(a))
        });
        v.truncate(30);
        Ok(v)
    }
    fn plan_install(&self, cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let base = pkg.extra.get("base").cloned().unwrap_or_else(|| pkg.id.clone());
        Self::build_plan(cx, &pkg.id, &base, false)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        let installed = p::name_version_lines(&cx.run("pacman", &["-Qm"]).map(|o| o.stdout).unwrap_or_default());
        if installed.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for chunk in installed.chunks(100) {
            let q: String = chunk.iter().map(|(n, _)| format!("arg[]={}", crate::http::enc(n))).collect::<Vec<_>>().join("&");
            let info = p::aur_results(&cx.http.get(&format!("{AUR_RPC}/info?{q}"))?)?;
            for (n, v) in chunk {
                if let Some(a) = info.iter().find(|a| &a.id == n) {
                    if crate::parse::version_cmp(&a.version, v) == std::cmp::Ordering::Greater {
                        let mut extra = BTreeMap::new();
                        extra.insert("base".into(), a.extra.get("base").cloned().unwrap_or_else(|| n.clone()));
                        out.push(Update { source: SourceId::Aur, id: n.clone(), name: n.clone(), from: v.clone(), to: a.version.clone(), extra });
                    }
                }
            }
        }
        Ok(out)
    }
    fn plan_update(&self, cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let plans =
            ups.iter().map(|u| Self::build_plan(cx, &u.id, u.extra.get("base").map(String::as_str).unwrap_or(&u.id), true)).collect::<Result<Vec<_>, _>>()?;
        Ok(Plan::combine(format!("Update {} AUR package(s)", ups.len()), plans))
    }
}

// ---------------------------------------------------------------- Flatpak

pub struct Flatpak;

const FP_COLS: &str = "--columns=application,name,version,branch,installation,origin,size,description";

impl Flatpak {
    fn rows(cx: &ScanCx) -> Result<Vec<p::FlatpakRow>, String> {
        let apps = cx.run_ok("flatpak", &["list", "--app", FP_COLS])?;
        Ok(p::flatpak_list(&apps))
    }

    /// Permissions for the details pane (SPEC §4.8): what the manifest asks for,
    /// with the user's overrides applied.
    pub fn permissions(cx: &ScanCx, id: &str) -> Result<Vec<Permission>, String> {
        let base = p::flatpak_permissions(&cx.run_ok("flatpak", &["info", "--show-permissions", id])?);
        let over = p::flatpak_permissions(&cx.run("flatpak", &["override", "--user", "--show", id]).map(|o| o.stdout).unwrap_or_default());
        let ctx = |m: &BTreeMap<String, BTreeMap<String, Vec<String>>>, k: &str| m.get("Context").and_then(|c| c.get(k)).cloned().unwrap_or_default();
        let has = |k: &str, v: &str| {
            let o = ctx(&over, k);
            if o.iter().any(|x| x == &format!("!{v}")) {
                return false;
            }
            o.iter().any(|x| x == v) || ctx(&base, k).iter().any(|x| x == v)
        };
        let fs: Vec<String> = ctx(&base, "filesystems").into_iter().chain(ctx(&over, "filesystems")).collect();
        let home = fs.iter().any(|f| f == "home" || f == "host" || f == "host:rw" || f == "home:rw");
        let xdg: Vec<&String> = fs.iter().filter(|f| f.starts_with("xdg-")).collect();
        let mut v = vec![
            Permission {
                id: "shared=network".into(),
                title: "Network".into(),
                detail: "Internet access".into(),
                granted: has("shared", "network"),
                changeable: true,
            },
            Permission {
                id: "filesystems=home".into(),
                title: "Home folder".into(),
                detail: "Read and write".into(),
                granted: home && !ctx(&over, "filesystems").contains(&"!home".to_string()),
                changeable: true,
            },
            Permission {
                id: "sockets=pulseaudio".into(),
                title: "Microphone and audio".into(),
                detail: "PulseAudio socket".into(),
                granted: has("sockets", "pulseaudio"),
                changeable: true,
            },
            Permission {
                id: "devices=all".into(),
                title: "Devices".into(),
                detail: "Webcam and other devices".into(),
                granted: has("devices", "all"),
                changeable: true,
            },
            Permission {
                id: "sockets=x11".into(),
                title: "X11 windowing".into(),
                detail: "Can see other X11 apps' windows".into(),
                granted: has("sockets", "x11"),
                changeable: true,
            },
        ];
        if !xdg.is_empty() {
            v.insert(
                1,
                Permission {
                    id: "filesystems=xdg".into(),
                    title: "Your files".into(),
                    detail: xdg.iter().map(|s| s.trim_start_matches("xdg-").to_string()).collect::<Vec<_>>().join(", "),
                    granted: true,
                    changeable: false,
                },
            );
        }
        if base.get("Session Bus Policy").is_some_and(|b| b.contains_key("org.freedesktop.Notifications")) {
            v.push(Permission {
                id: "notifications".into(),
                title: "Notifications".into(),
                detail: "Desktop notifications".into(),
                granted: true,
                changeable: false,
            });
        }
        Ok(v)
    }

    /// `flatpak override --user --<flag>=<value> ID` (or `--no<flag>`), and Reset.
    pub fn permission_cmd(id: &str, perm: &str, grant: bool) -> Option<Cmd> {
        let (k, v) = perm.split_once('=')?;
        let flag = match (k, grant) {
            ("shared", true) => format!("--share={v}"),
            ("shared", false) => format!("--unshare={v}"),
            ("sockets", true) => format!("--socket={v}"),
            ("sockets", false) => format!("--nosocket={v}"),
            ("devices", true) => format!("--device={v}"),
            ("devices", false) => format!("--nodevice={v}"),
            ("filesystems", true) => format!("--filesystem={v}"),
            ("filesystems", false) => format!("--nofilesystem={v}"),
            _ => return None,
        };
        Some(Cmd::new("flatpak", &["override", "--user", &flag, id]))
    }

    pub fn reset_cmd(id: &str) -> Cmd {
        Cmd::new("flatpak", &["override", "--user", "--reset", id])
    }
}

impl Source for Flatpak {
    fn id(&self) -> SourceId {
        SourceId::Flatpak
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("flatpak")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let mut out: Vec<Record> = Self::rows(cx)?
            .into_iter()
            .map(|r| {
                let mut rec = Record::new(SourceId::Flatpak, &r.id, if r.name.is_empty() { &r.id } else { &r.name }).with_version(&r.version);
                rec.description = r.description;
                rec.size = r.size;
                rec.launcher = Some(r.id.clone());
                rec.scope = Some(r.installation.clone());
                rec.icon = Some(r.id.clone());
                rec.extra.insert("origin".into(), r.origin);
                rec.extra.insert("branch".into(), r.branch);
                rec
            })
            .collect();
        let rt = cx.run("flatpak", &["list", "--runtime", FP_COLS]).map(|o| o.stdout).unwrap_or_default();
        for r in p::flatpak_list(&rt) {
            let mut rec = Record::new(SourceId::Flatpak, format!("{}//{}", r.id, r.branch), &r.name).with_version(&r.version).with_kind(Kind::System);
            rec.description = r.description;
            rec.size = r.size;
            rec.scope = Some(r.installation);
            out.push(rec);
        }
        Ok(out)
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        let mut d = Details::default();
        d.data.extend(leftovers::flatpak_data(cx, &rec.id));
        if rec.kind == Kind::App {
            d.permissions = Self::permissions(cx, &rec.id).unwrap_or_default();
            d.permissions_note = Some("Changes apply the next time the app starts.".into());
        }
        d.fields.push(("Installation".into(), rec.scope.clone().unwrap_or_default()));
        d.fields.push(("Remote".into(), rec.extra("origin").unwrap_or("").into()));
        Ok(d)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let title = if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} Flatpaks", recs.len()) };
        let mut plan = Plan::new(title);
        let (user, system): (Vec<&Record>, Vec<&Record>) = recs.iter().partition(|r| r.scope.as_deref() != Some("system"));
        for r in recs {
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
            plan.effects.freed += r.size.unwrap_or(0) as i64;
            if opts.data {
                if let Some(d) = leftovers::flatpak_data(cx, &r.id) {
                    plan.effects.freed += d.1 as i64;
                    plan.effects.data.push(d);
                }
            }
        }
        if !user.is_empty() {
            // Never --delete-data: the app's data goes to the Trash below (SPEC §6), so it can be put back.
            let c = Cmd::new("flatpak", &["uninstall", "--user", "-y", "--noninteractive"]).args(user.iter().map(|r| r.id.clone()));
            plan = plan.step(Step::Run { cmd: c }).step(Step::Run { cmd: Cmd::new("flatpak", &["uninstall", "--user", "--unused", "-y", "--noninteractive"]) });
        }
        if !system.is_empty() {
            plan = plan.step(Step::Elevated {
                ops: vec![
                    Op::FlatpakSystem { verb: "uninstall".into(), refs: system.iter().map(|r| r.id.clone()).collect(), delete_data: false },
                    Op::FlatpakSystem { verb: "uninstall".into(), refs: vec!["--unused".into()], delete_data: false },
                ]
                .into_iter()
                .filter(|o| o.validate().is_ok())
                .collect(),
            });
        }
        if opts.data {
            let paths: Vec<PathBuf> = recs.iter().filter_map(|r| leftovers::flatpak_data(cx, &r.id)).map(|d| d.0).collect();
            if !paths.is_empty() {
                plan.steps.push(Step::Trash { paths });
            }
        }
        plan.review.method = format!(
            "flatpak uninstall --{}{}, then removes unused runtimes",
            if system.is_empty() {
                "user"
            } else if user.is_empty() {
                "system"
            } else {
                "user and --system"
            },
            if opts.data { "; its data goes to the Trash" } else { "" }
        );
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source: SourceId::Flatpak, id: r.id.clone() }).collect() });
        plan.rescan = vec![SourceId::Flatpak];
        Ok(plan)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        let o = cx.run("flatpak", &["search", "--columns=name,description,application,version,branch,remotes", q])?;
        Ok(p::flatpak_search(&o.stdout))
    }
    fn plan_install(&self, _cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let remote = pkg.extra.get("remote").cloned().unwrap_or_else(|| "flathub".into());
        let mut plan = Plan::new(format!("Install {}", pkg.name))
            .step(Step::Run { cmd: Cmd::new("flatpak", &["install", "--user", "-y", "--noninteractive"]).arg(remote).arg(&pkg.id) });
        plan.effects.installs.push((format!("{} {}", pkg.name, pkg.version), pkg.size));
        plan.review.method = "flatpak install --user (no password)".into();
        plan.steps.push(Step::Verify { checks: vec![Check::Present { source: SourceId::Flatpak, id: pkg.id.clone(), version: None }] });
        plan.rescan = vec![SourceId::Flatpak];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        let rows = Self::rows(cx)?;
        let mut out = Vec::new();
        for inst in ["--user", "--system"] {
            let o = cx.run("flatpak", &["remote-ls", inst, "--updates", "--columns=application,version,branch,origin"])?;
            if o.success() {
                let mut ups = p::flatpak_updates(&o.stdout, &rows);
                for u in &mut ups {
                    u.extra.insert("installation".into(), inst.trim_start_matches("--").into());
                }
                out.extend(ups);
            }
        }
        Ok(out)
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} Flatpak(s)", ups.len()));
        let (user, system): (Vec<&Update>, Vec<&Update>) = ups.iter().partition(|u| u.extra.get("installation").map(String::as_str) != Some("system"));
        if !user.is_empty() {
            plan = plan.step(Step::Run { cmd: Cmd::new("flatpak", &["update", "--user", "-y", "--noninteractive"]).args(user.iter().map(|u| u.id.clone())) });
        }
        if !system.is_empty() {
            plan = plan.step(Step::Elevated {
                ops: vec![Op::FlatpakSystem { verb: "update".into(), refs: system.iter().map(|u| u.id.clone()).collect(), delete_data: false }],
            });
        }
        plan.rescan = vec![SourceId::Flatpak];
        Ok(plan)
    }
}

// ---------------------------------------------------------------- Snap

pub struct Snap;

/// GET on snapd's REST API (`/run/snapd.socket`). Tests answer `snapd:<path>` from FakeHttp.
pub fn snapd_get(cx: &ScanCx, path: &str) -> Result<String, String> {
    if cx.root != Path::new("/") {
        return cx.http.get(&format!("snapd:{path}"));
    }
    #[cfg(unix)]
    {
        use std::io::{Read, Write};
        let mut s = std::os::unix::net::UnixStream::connect("/run/snapd.socket").map_err(|e| format!("snapd: {e}"))?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(20))).ok();
        write!(s, "GET {path} HTTP/1.0\r\nHost: snapd\r\n\r\n").map_err(|e| e.to_string())?;
        let mut buf = String::new();
        s.read_to_string(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default())
    }
    #[cfg(not(unix))]
    {
        Err("snapd is Linux only".into())
    }
}

impl Source for Snap {
    fn id(&self) -> SourceId {
        SourceId::Snap
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("snap") && (cx.root != Path::new("/") || Path::new("/run/snapd.socket").exists())
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        Ok(p::snap_list(&snapd_get(cx, "/v2/snaps")?)?
            .into_iter()
            .map(|s| {
                let mut r = Record::new(SourceId::Snap, &s.name, &s.title).with_version(&s.version);
                r.description = s.summary;
                r.size = s.size;
                r.installed = s.installed;
                r.publisher = Some(s.publisher).filter(|p| !p.is_empty());
                r.kind = if s.kind == "app" { Kind::App } else { Kind::System };
                r.launcher = s.desktop.as_deref().and_then(|d| Path::new(d).file_stem()).map(|x| x.to_string_lossy().into_owned());
                r.scope = Some("system".into());
                r.extra.insert("revision".into(), s.revision);
                r.extra.insert("confinement".into(), s.confinement);
                r
            })
            .collect())
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        let mut d = Details::default();
        let data = cx.home.join("snap").join(&rec.id);
        if data.is_dir() {
            let s = crate::tree_size(&data);
            d.data.push((data, s));
        }
        if let Ok(c) = snapd_get(cx, &format!("/v2/connections?snap={}&select=all", rec.id)).and_then(|j| p::snap_connections(&j)) {
            d.permissions = c
                .into_iter()
                .map(|(plug, iface, slot)| Permission {
                    title: iface.replace('-', " "),
                    detail: slot.clone().unwrap_or_else(|| "Not connected".into()),
                    granted: slot.is_some(),
                    id: plug,
                    changeable: true,
                })
                .collect();
            d.permissions_note = Some("Changes ask for your password and apply the next time the app starts.".into());
        }
        Ok(d)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} snaps", recs.len()) });
        let mut ops = Vec::new();
        for r in recs {
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
            plan.effects.freed += r.size.unwrap_or(0) as i64;
            // Never --purge: snapd keeps its automatic snapshot of the system-side data, and ~/snap goes to the Trash.
            ops.push(Op::SnapRemove { name: r.id.clone(), purge: false });
            if opts.data {
                let data = cx.home.join("snap").join(&r.id);
                if data.is_dir() {
                    let s = crate::tree_size(&data);
                    plan.effects.data.push((data.clone(), s));
                    plan.effects.freed += s as i64;
                }
            }
        }
        plan.review.method = format!(
            "snap remove (asks for your password){}",
            if opts.data { "; its data in ~/snap goes to the Trash, snapd keeps a snapshot of the rest" } else { "" }
        );
        plan = plan.step(Step::Elevated { ops });
        if opts.data {
            plan.steps.push(Step::Trash { paths: plan.effects.data.iter().map(|d| d.0.clone()).collect() });
        }
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source: SourceId::Snap, id: r.id.clone() }).collect() });
        plan.rescan = vec![SourceId::Snap];
        Ok(plan)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        p::snap_find(&snapd_get(cx, &format!("/v2/find?q={}", crate::http::enc(q)))?)
    }
    fn plan_install(&self, _cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let classic = pkg.extra.contains_key("classic");
        let mut plan = Plan::new(format!("Install {}", pkg.name)).step(Step::Elevated { ops: vec![Op::SnapInstall { name: pkg.id.clone(), classic }] });
        if classic {
            plan.review.warnings.push("This snap uses classic confinement: it can see your whole system, like a normal package.".into());
        }
        plan.effects.installs.push((format!("{} {}", pkg.name, pkg.version), pkg.size));
        plan.review.method = "snap install (asks for your password)".into();
        plan.rescan = vec![SourceId::Snap];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        let installed = p::snap_list(&snapd_get(cx, "/v2/snaps")?)?;
        p::snap_refresh(&snapd_get(cx, "/v2/find?select=refresh")?, &installed)
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} snap(s)", ups.len()))
            .step(Step::Elevated { ops: vec![Op::SnapRefresh { names: ups.iter().map(|u| u.id.clone()).collect() }] });
        plan.rescan = vec![SourceId::Snap];
        Ok(plan)
    }
}

// ---------------------------------------------------------------- AppImage

pub struct AppImage;

/// "T3-Code-0.9.8-x86_64.AppImage" → ("T3 Code", "0.9.8").
pub fn appimage_name(file: &str) -> (String, String) {
    let stem = file.trim_end_matches(".AppImage").trim_end_matches(".appimage");
    let parts: Vec<&str> = stem.split(['-', '_']).filter(|s| !s.is_empty()).collect();
    let arch = ["x86_64", "amd64", "aarch64", "arm64", "x64", "linux", "Linux", "AppImage"];
    let mut name = Vec::new();
    let mut version = String::new();
    for (i, part) in parts.iter().enumerate() {
        let looks_version = part.trim_start_matches(['v', 'V']).chars().next().is_some_and(|c| c.is_ascii_digit()) && part.contains('.');
        if looks_version && i > 0 {
            version = part.trim_start_matches(['v', 'V']).to_string();
            break;
        }
        if arch.contains(part) {
            break;
        }
        name.push(*part);
    }
    let name = if name.is_empty() { stem.to_string() } else { name.join(" ") };
    (name, version)
}

fn appimage_dirs(cx: &ScanCx) -> Vec<PathBuf> {
    let h = &cx.home;
    vec![h.join("Applications"), h.join("AppImages"), h.join(".local/bin"), h.join(".local/opt"), h.join("Downloads"), cx.sys("/opt")]
}

fn is_appimage(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("appimage")) && p.is_file()
}

/// The `.upd_info` ELF section of an AppImage (zsync / gh-releases-zsync update info).
pub fn update_info(p: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = [0u8; 64];
    f.read_exact(&mut h).ok()?;
    if &h[0..4] != b"\x7fELF" || h[4] != 2 || h[5] != 1 {
        return None; // 64-bit little-endian only
    }
    let rd16 = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as u64;
    let rd32 = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap_or([0; 4])) as u64;
    let rd64 = |b: &[u8], o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap_or([0; 8]));
    let (shoff, shentsize, shnum, shstrndx) = (rd64(&h, 0x28), rd16(&h, 0x3a), rd16(&h, 0x3c), rd16(&h, 0x3e));
    if shnum == 0 || shentsize < 64 || shnum > 512 {
        return None;
    }
    let mut sh = vec![0u8; (shentsize * shnum) as usize];
    f.seek(SeekFrom::Start(shoff)).ok()?;
    f.read_exact(&mut sh).ok()?;
    let sec = |i: u64| &sh[(i * shentsize) as usize..((i + 1) * shentsize) as usize];
    let strtab = sec(shstrndx);
    let (stroff, strsize) = (rd64(strtab, 0x18), rd64(strtab, 0x20).min(65536));
    let mut names = vec![0u8; strsize as usize];
    f.seek(SeekFrom::Start(stroff)).ok()?;
    f.read_exact(&mut names).ok()?;
    for i in 0..shnum {
        let s = sec(i);
        let n = rd32(s, 0) as usize;
        if names.get(n..n + 9) == Some(b".upd_info") {
            let (off, size) = (rd64(s, 0x18), rd64(s, 0x20).min(4096));
            let mut b = vec![0u8; size as usize];
            f.seek(SeekFrom::Start(off)).ok()?;
            f.read_exact(&mut b).ok()?;
            let t = String::from_utf8_lossy(&b).trim_end_matches('\0').trim().to_string();
            return (!t.is_empty()).then_some(t);
        }
    }
    None
}

impl Source for AppImage {
    fn id(&self) -> SourceId {
        SourceId::AppImage
    }
    fn available(&self, _cx: &ScanCx) -> bool {
        true
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let launchers = desktop::list(&cx.data_home.join("applications"));
        let mut files: Vec<PathBuf> = Vec::new();
        for d in appimage_dirs(cx) {
            if let Ok(rd) = std::fs::read_dir(&d) {
                for e in rd.flatten() {
                    let p = e.path();
                    if is_appimage(&p) {
                        files.push(p);
                    } else if p.is_dir() && d.ends_with("opt") {
                        // /opt/<app>/<app>.AppImage, ~/.local/opt/<app>/…
                        if let Ok(inner) = std::fs::read_dir(&p) {
                            files.extend(inner.flatten().map(|x| x.path()).filter(|x| is_appimage(x)));
                        }
                    }
                }
            }
        }
        for l in &launchers {
            let prog = PathBuf::from(desktop::exec_program(&l.exec));
            if is_appimage(&prog) && !files.contains(&prog) {
                files.push(prog);
            }
        }
        // Arcade apps' AppImages belong to the Arcade source.
        files.retain(|f| !f.to_string_lossy().contains("/arcade/") && !f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Arcade-")));
        files.sort();
        files.dedup();
        Ok(files
            .into_iter()
            .map(|f| {
                let fname = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let (mut name, version) = appimage_name(&fname);
                let l = launchers.iter().find(|l| Path::new(&desktop::exec_program(&l.exec)) == f);
                let mut r = Record::new(SourceId::AppImage, f.display().to_string(), "");
                if let Some(l) = l {
                    if !l.name.is_empty() {
                        name = l.name.clone();
                    }
                    r.description = l.comment.clone();
                    r.launcher = Some(l.id.clone());
                    r.icon = Some(l.icon.clone()).filter(|s| !s.is_empty());
                    r.extra.insert("desktop".into(), l.path.display().to_string());
                }
                if r.description.is_empty() {
                    r.description = format!("AppImage in {}", f.parent().map(|p| tilde(cx, p)).unwrap_or_default());
                }
                r.name = name;
                r.version = version;
                r.size = std::fs::metadata(&f).ok().map(|m| m.len());
                r.installed = std::fs::metadata(&f)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64);
                r.install_path = Some(f.clone());
                r.scope = Some(if f.starts_with(&cx.home) { "user" } else { "system" }.into());
                if let Some(u) = update_info(&f) {
                    r.extra.insert("updateInfo".into(), u);
                }
                r
            })
            .collect())
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        let mut d = Details { data: leftovers::find(cx, &[&rec.name, rec.launcher.as_deref().unwrap_or("")]), ..Default::default() };
        if let Some(l) = rec.extra("desktop") {
            d.launchers.push(PathBuf::from(l));
        }
        d.files.push(PathBuf::from(&rec.id));
        if let Some(u) = rec.extra("updateInfo") {
            d.fields.push(("Updates from".into(), u.into()));
        }
        Ok(d)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} AppImages", recs.len()) });
        let mut paths = Vec::new();
        for r in recs {
            if r.scope.as_deref() == Some("system") {
                return Err(control_core::text::couldnt(
                    &format!("remove {}", r.name),
                    "It is outside your home folder",
                    "Remove it with the tool that put it there",
                ));
            }
            paths.push(PathBuf::from(&r.id));
            if let Some(l) = r.extra("desktop") {
                paths.push(PathBuf::from(l));
                if let Some(icon) = r.icon.as_deref().filter(|i| !i.contains('/')) {
                    for dir in ["icons/hicolor/256x256/apps", "icons/hicolor/scalable/apps", "icons"] {
                        for ext in ["png", "svg"] {
                            let p = cx.data_home.join(dir).join(format!("{icon}.{ext}"));
                            if p.exists() {
                                paths.push(p);
                            }
                        }
                    }
                }
            }
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
            plan.effects.freed += r.size.unwrap_or(0) as i64;
        }
        plan.review.method = "Moves the AppImage and its launcher to Trash".into();
        plan = plan.step(Step::Trash { paths });
        for r in recs {
            data_effects(&mut plan, cx, &[&r.name, r.launcher.as_deref().unwrap_or("")], opts);
        }
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::PathGone { path: PathBuf::from(&r.id) }).collect() });
        plan.rescan = vec![SourceId::AppImage];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        let mut out = Vec::new();
        for r in self.scan(cx)? {
            let Some(info) = r.extra("updateInfo") else { continue };
            // gh-releases-zsync|owner|repo|latest|pattern
            let f: Vec<&str> = info.split('|').collect();
            if f.first() == Some(&"gh-releases-zsync") && f.len() >= 4 {
                let tag = if f[3] == "latest" { "latest".to_string() } else { format!("tags/{}", f[3]) };
                if let Ok(body) = cx.http.get(&format!("https://api.github.com/repos/{}/{}/releases/{tag}", f[1], f[2])) {
                    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                    let latest = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or("").trim_start_matches('v').to_string();
                    if !latest.is_empty() && !r.version.is_empty() && crate::parse::version_cmp(&latest, &r.version) == std::cmp::Ordering::Greater {
                        let mut extra = BTreeMap::new();
                        extra.insert("release".into(), v.get("html_url").and_then(|u| u.as_str()).unwrap_or("").into());
                        out.push(Update { source: SourceId::AppImage, id: r.id.clone(), name: r.name.clone(), from: r.version.clone(), to: latest, extra });
                    }
                }
            }
        }
        Ok(out)
    }
}

fn tilde(cx: &ScanCx, p: &Path) -> String {
    match p.strip_prefix(&cx.home) {
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => p.display().to_string(),
    }
}

// ---------------------------------------------------------------- manual

pub struct Manual;

/// An installer-provided uninstaller next to the program (SPEC §4.1).
pub fn find_uninstaller(dir: &Path) -> Option<PathBuf> {
    for d in [Some(dir), dir.parent()].into_iter().flatten() {
        if let Ok(rd) = std::fs::read_dir(d) {
            let mut c: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("uninstall")))
                .collect();
            c.sort();
            if let Some(x) = c.into_iter().next() {
                return Some(x);
            }
        }
    }
    None
}

impl Source for Manual {
    fn id(&self) -> SourceId {
        SourceId::Manual
    }
    fn available(&self, _cx: &ScanCx) -> bool {
        true
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let mut out = Vec::new();
        for e in desktop::list(&cx.data_home.join("applications")) {
            if e.kind != "Application" || e.no_display || e.hidden || e.id.starts_with("dev.arcade.") {
                continue;
            }
            let prog = desktop::exec_program(&e.exec);
            let pp = Path::new(&prog);
            // AppImages, Flatpak exports, Snap and Wine shims belong to their own sources.
            if is_appimage(pp) || prog.ends_with("flatpak") || prog.contains("/snap/") || prog.starts_with("wine") || e.id.starts_with("wine-") {
                continue;
            }
            let mut r = Record::new(SourceId::Manual, e.path.display().to_string(), if e.name.is_empty() { &e.id } else { &e.name });
            r.description = e.comment.clone();
            r.launcher = Some(e.id.clone());
            r.icon = Some(e.icon.clone()).filter(|s| !s.is_empty());
            r.scope = Some("user".into());
            if pp.is_absolute() && pp.starts_with(&cx.home) {
                let mut dir = pp.parent().map(Path::to_path_buf).unwrap_or_default();
                if dir.ends_with("bin") {
                    dir.pop();
                }
                if dir != cx.home && !dir.ends_with(".local") {
                    r.install_path = Some(dir.clone());
                    if let Some(u) = find_uninstaller(&dir) {
                        r.uninstaller = Some(u.display().to_string());
                    }
                    if r.description.is_empty() {
                        r.description = format!("Installed by its own installer in {}", tilde(cx, &dir));
                    }
                }
            }
            if r.description.is_empty() {
                r.description = format!("Launcher in {}", tilde(cx, e.path.parent().unwrap_or(Path::new(""))));
            }
            r.installed = std::fs::metadata(&e.path)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            out.push(r);
        }
        Ok(out)
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        let mut d = Details { data: leftovers::find(cx, &[&rec.name, rec.launcher.as_deref().unwrap_or("")]), ..Default::default() };
        d.launchers.push(PathBuf::from(&rec.id));
        if let Some(p) = &rec.install_path {
            d.files.push(p.clone());
            d.fields.push(("Installed in".into(), tilde(cx, p)));
        }
        if let Some(u) = &rec.uninstaller {
            d.fields.push(("Its own uninstaller".into(), u.clone()));
        }
        Ok(d)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} apps", recs.len()) });
        for r in recs {
            match &r.uninstaller {
                Some(u) => {
                    plan.review.method = format!("Runs its own uninstaller: {}", tilde(cx, Path::new(u)));
                    let prog = if u.ends_with(".sh") { Cmd::new("sh", &[u]) } else { Cmd::new(u, &[]) };
                    plan = plan.step(Step::Run { cmd: prog });
                    if let Some(p) = &r.install_path {
                        let s = crate::tree_size(p);
                        plan.effects.removes.push((format!("{} ({})", r.name, tilde(cx, p)), Some(s)));
                        plan.effects.freed += s as i64;
                    }
                }
                None => {
                    // Without an uninstaller only the launcher goes; its files are listed, never guessed.
                    plan.review.method = "Moves its launcher to Trash. Its files stay where they are (listed below).".into();
                    plan = plan.step(Step::Trash { paths: vec![PathBuf::from(&r.id)] });
                    plan.effects.removes.push((format!("{} launcher", r.name), None));
                    if let Some(p) = &r.install_path {
                        plan.review.warnings.push(format!("Its files in {} are not removed.", tilde(cx, p)));
                    }
                }
            }
            data_effects(&mut plan, cx, &[&r.name, r.launcher.as_deref().unwrap_or("")], opts);
        }
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::PathGone { path: PathBuf::from(&r.id) }).collect() });
        plan.rescan = vec![SourceId::Manual];
        Ok(plan)
    }
}

/// "350 MB" helper re-exported for review lines.
pub fn human(n: u64) -> String {
    size(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::FakeHttp;
    use crate::{fixture, FakeRunner};
    use std::sync::Arc;

    fn pac_runner(root: &Path) -> FakeRunner {
        let apps = root.join("usr/share/applications");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("dev.zed.Zed.desktop"),
            "[Desktop Entry]\nType=Application\nName=Zed\nComment=Code at the speed of thought\nExec=zeditor %U\nIcon=zed\n",
        )
        .unwrap();
        std::fs::write(apps.join("zen.desktop"), "[Desktop Entry]\nType=Application\nName=Zen Browser\nExec=/usr/bin/zen-browser %u\nIcon=zen-browser\n")
            .unwrap();
        std::fs::write(apps.join("io.github.celluloid_player.Celluloid.desktop"), "[Desktop Entry]\nType=Application\nName=Celluloid\nExec=celluloid\n")
            .unwrap();
        let qi = fixture("pacman/7.0/Qi.txt");
        let zen_block: String = qi.split("\n\n").find(|b| b.contains("Name            : zen-browser-bin")).unwrap().to_string() + "\n\n";
        FakeRunner::new()
            .answer("pacman -Qi", &qi)
            .answer("pacman -Qm", &fixture("pacman/7.0/Qm.txt"))
            .answer("pacman -Qmi", &zen_block)
            .answer(
                "pacman -Qo /usr/share/applications/dev.zed.Zed.desktop /usr/share/applications/io.github.celluloid_player.Celluloid.desktop /usr/share/applications/zen.desktop",
                &fixture("pacman/7.0/Qo-desktop.txt"),
            )
            .answer("pacman -Rsp --print-format=%n %v %s zen-browser-bin", &fixture("pacman/7.0/Rp-zen.txt"))
            .answer("pacman -Sp --print-format=%n %v %s obsidian", &fixture("pacman/7.0/Sp-obsidian.txt"))
            .answer("pacman -Ss obsidian", &fixture("pacman/7.0/Ss-obsidian.txt"))
            .answer("checkupdates --nocolor", &fixture("checkupdates/output.txt"))
    }

    #[test]
    fn pacman_and_aur_scan() {
        let root = crate::temp_root("pacman");
        let cx = ScanCx::test("linux", &root, Arc::new(pac_runner(&root)), Arc::new(FakeHttp::default()));
        let recs = Pacman.scan(&cx).unwrap();
        assert_eq!(recs.len(), 4, "zen-browser-bin is foreign: AUR");
        let zed = recs.iter().find(|r| r.id == "zed").unwrap();
        assert_eq!((zed.name.as_str(), zed.kind, zed.launcher.as_deref()), ("Zed", Kind::App, Some("dev.zed.Zed")));
        assert_eq!(recs.iter().find(|r| r.id == "ripgrep").unwrap().kind, Kind::Cli);
        assert_eq!(recs.iter().find(|r| r.id == "glibc").unwrap().kind, Kind::System);
        let aur = Aur.scan(&cx).unwrap();
        assert_eq!(aur.len(), 1);
        assert_eq!((aur[0].name.as_str(), aur[0].source), ("Zen Browser", SourceId::Aur));
    }

    #[test]
    fn pacman_remove_plan_from_dry_run() {
        let root = crate::temp_root("pacman-rm");
        let cx = ScanCx::test("linux", &root, Arc::new(pac_runner(&root)), Arc::new(FakeHttp::default()));
        std::fs::create_dir_all(root.join("home/u/.zen")).unwrap();
        std::fs::create_dir_all(cx.config_home.join("zen-browser")).unwrap();
        std::fs::write(cx.config_home.join("zen-browser/prefs.js"), "x".repeat(100)).unwrap();
        let rec = Record::new(SourceId::Aur, "zen-browser-bin", "Zen Browser");
        let plan = Aur.plan_remove(&cx, &[rec.clone()], RemoveOpts { data: false }).unwrap();
        assert_eq!(plan.effects.removes, vec![("zen-browser-bin 1.23.4b-1".to_string(), Some(222_717_542))]);
        assert_eq!(plan.effects.also_removes.len(), 1);
        assert_eq!(plan.ops(), vec![&Op::PacmanRemove { packages: vec!["zen-browser-bin".into()], cascade_deps: true }]);
        assert!(!plan.steps.iter().any(|s| matches!(s, Step::Trash { .. })));
        let with_data = Aur.plan_remove(&cx, &[rec], RemoveOpts { data: true }).unwrap();
        assert_eq!(with_data.effects.data.len(), 1, "{:?}", with_data.effects.data);
        assert!(with_data.steps.iter().any(|s| matches!(s, Step::Trash { .. })));
        assert!(matches!(with_data.steps.last(), Some(Step::Verify { .. })));
    }

    #[test]
    fn pacman_search_install_updates() {
        let root = crate::temp_root("pacman-s");
        let r = pac_runner(&root).has("checkupdates");
        let cx = ScanCx::test("linux", &root, Arc::new(r), Arc::new(FakeHttp::default()));
        let found = Pacman.search(&cx, "obsidian").unwrap();
        assert_eq!(found[0].id, "obsidian");
        let plan = Pacman.plan_install(&cx, &found[0]).unwrap();
        assert_eq!(plan.effects.installs.len(), 2);
        assert_eq!(plan.ops(), vec![&Op::PacmanInstall { packages: vec!["obsidian".into()] }]);
        let ups = Pacman.updates(&cx).unwrap();
        assert_eq!(ups.len(), 3);
        let up = Pacman.plan_update(&cx, &ups[1..2]).unwrap();
        assert_eq!(up.ops(), vec![&Op::PacmanUpgradeAll], "any repo update is a full -Syu");
        let up = Pacman.plan_update(&cx, &ups).unwrap();
        assert!(!up.review.warnings.is_empty(), "kernel in the set");
        assert!(stale_db("error: failed retrieving file 'x.pkg.tar.zst' from mirror : The requested URL returned error: 404"));
    }

    #[test]
    fn aur_updates_and_search() {
        let root = crate::temp_root("aur");
        let http = FakeHttp::default()
            .with("https://aur.archlinux.org/rpc/v5/info?arg[]=zen-browser-bin", &fixture("aur/v5/info-zen.json"))
            .with("https://aur.archlinux.org/rpc/v5/search/obsidian?by=name-desc", &fixture("aur/v5/search-obsidian.json"));
        let cx = ScanCx::test("linux", &root, Arc::new(pac_runner(&root)), Arc::new(http));
        let u = Aur.updates(&cx).unwrap();
        assert_eq!((u[0].from.as_str(), u[0].to.as_str()), ("1.23.4b-1", "1.23.5b-1"));
        let s = Aur.search(&cx, "obsidian").unwrap();
        assert_eq!(s[0].id, "obsidian-bin", "most votes first");
    }

    #[test]
    fn flatpak_scan_remove_permissions() {
        let root = crate::temp_root("flatpak");
        let r = FakeRunner::new()
            .answer(&format!("flatpak list --app {FP_COLS}"), &fixture("flatpak/1.16/list-apps.txt"))
            .answer(&format!("flatpak list --runtime {FP_COLS}"), &fixture("flatpak/1.16/list-runtimes.txt"))
            .answer("flatpak info --show-permissions com.discordapp.Discord", &fixture("flatpak/1.16/permissions-discord.ini"))
            .answer("flatpak override --user --show com.discordapp.Discord", "[Context]\nsockets=!x11;\n")
            .answer("flatpak remote-ls --user --updates --columns=application,version,branch,origin", &fixture("flatpak/1.16/remote-ls-updates.txt"))
            .answer("flatpak remote-ls --system --updates --columns=application,version,branch,origin", "");
        let cx = ScanCx::test("linux", &root, Arc::new(r), Arc::new(FakeHttp::default()));
        let recs = Flatpak.scan(&cx).unwrap();
        assert_eq!(recs.len(), 4);
        assert_eq!(recs.iter().filter(|r| r.kind == Kind::System).count(), 2);
        std::fs::create_dir_all(root.join("home/u/.var/app/com.discordapp.Discord/config")).unwrap();
        let discord = recs[0].clone();
        let loupe = recs[1].clone();
        let plan = Flatpak.plan_remove(&cx, &[discord.clone(), loupe], RemoveOpts { data: true }).unwrap();
        assert!(matches!(&plan.steps[0], Step::Run { cmd } if cmd.display() == "flatpak uninstall --user -y --noninteractive com.discordapp.Discord"));
        // Its data goes to the Trash, never `--delete-data` (SPEC §6: files go to the Trash).
        assert!(plan.steps.iter().any(|s| matches!(s, Step::Trash { paths } if paths.len() == 1 && paths[0].ends_with(".var/app/com.discordapp.Discord"))));
        assert!(!format!("{plan:?}").contains("delete-data"));
        assert!(plan.ops().iter().any(|o| matches!(o, Op::FlatpakSystem { refs, .. } if refs == &vec!["org.gnome.Loupe".to_string()])));
        assert_eq!(plan.effects.data.len(), 1);
        let perms = Flatpak::permissions(&cx, "com.discordapp.Discord").unwrap();
        assert!(perms.iter().find(|p| p.title == "Network").unwrap().granted);
        assert!(!perms.iter().find(|p| p.title == "Home folder").unwrap().granted);
        assert!(!perms.iter().find(|p| p.id == "sockets=x11").unwrap().granted, "the override wins");
        assert_eq!(perms.iter().find(|p| p.title == "Your files").unwrap().detail, "download, pictures:ro, videos:ro");
        assert_eq!(Flatpak::permission_cmd("x", "shared=network", false).unwrap().display(), "flatpak override --user --unshare=network x");
        let ups = Flatpak.updates(&cx).unwrap();
        assert_eq!(ups.len(), 1);
    }

    #[test]
    fn snap_through_rest() {
        let root = crate::temp_root("snap");
        let http = FakeHttp::default()
            .with("snapd:/v2/snaps", &fixture("snapd/2.67/snaps.json"))
            .with("snapd:/v2/find?select=refresh", &fixture("snapd/2.67/find-refresh.json"))
            .with("snapd:/v2/connections?snap=spotify&select=all", &fixture("snapd/2.67/connections-spotify.json"));
        let cx = ScanCx::test("linux", &root, Arc::new(FakeRunner::new().has("snap")), Arc::new(http));
        assert!(Snap.available(&cx));
        let recs = Snap.scan(&cx).unwrap();
        assert_eq!(recs[0].launcher.as_deref(), Some("spotify_spotify"));
        assert_eq!(recs[1].kind, Kind::System);
        let d = Snap.details(&cx, &recs[0]).unwrap();
        assert_eq!(d.permissions.len(), 3);
        let plan = Snap.plan_remove(&cx, &recs[..1], RemoveOpts { data: true }).unwrap();
        assert_eq!(plan.ops(), vec![&Op::SnapRemove { name: "spotify".into(), purge: false }]);
        assert_eq!(Snap.updates(&cx).unwrap().len(), 1);
    }

    #[test]
    fn appimages_and_manual() {
        let root = crate::temp_root("appimage");
        let home = root.join("home/u");
        std::fs::create_dir_all(home.join("Applications")).unwrap();
        std::fs::write(home.join("Applications/T3-Code-0.9.8-x86_64.AppImage"), vec![0u8; 2048]).unwrap();
        std::fs::create_dir_all(home.join("Downloads")).unwrap();
        std::fs::write(home.join("Downloads/Arcade-Find-1.1.1-x86_64.AppImage"), b"x").unwrap();
        let apps = home.join(".local/share/applications");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("appimagekit_t3.desktop"),
            format!(
                "[Desktop Entry]\nType=Application\nName=T3 Code\nExec=\"{}\" %U\nIcon=t3code\n",
                // Exec escapes backslashes (a Windows host's temp path).
                home.join("Applications/T3-Code-0.9.8-x86_64.AppImage").display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let abdm = home.join(".local/share/ABDM");
        std::fs::create_dir_all(abdm.join("bin")).unwrap();
        std::fs::write(abdm.join("bin/ABDM"), b"x").unwrap();
        std::fs::write(abdm.join("uninstall.sh"), b"#!/bin/sh\n").unwrap();
        std::fs::write(
            apps.join("abdm.desktop"),
            format!("[Desktop Entry]\nType=Application\nName=AB Download Manager\nExec={}\n", abdm.join("bin/ABDM").display()),
        )
        .unwrap();
        std::fs::write(apps.join("dev.arcade.Find.desktop"), "[Desktop Entry]\nType=Application\nName=Arcade Find\nExec=x\n").unwrap();
        let cx = ScanCx::test("linux", &root, Arc::new(FakeRunner::new()), Arc::new(FakeHttp::default()));
        let ai = AppImage.scan(&cx).unwrap();
        assert_eq!(ai.len(), 1, "{ai:?}");
        assert_eq!((ai[0].name.as_str(), ai[0].version.as_str(), ai[0].launcher.as_deref()), ("T3 Code", "0.9.8", Some("appimagekit_t3")));
        let plan = AppImage.plan_remove(&cx, &ai, RemoveOpts::default()).unwrap();
        assert!(matches!(&plan.steps[0], Step::Trash { paths } if paths.len() == 2));
        let man = Manual.scan(&cx).unwrap();
        assert_eq!(man.len(), 1, "{man:?}");
        assert_eq!(man[0].name, "AB Download Manager");
        assert!(Path::new(man[0].uninstaller.as_deref().unwrap()).ends_with("ABDM/uninstall.sh"));
        let plan = Manual.plan_remove(&cx, &man, RemoveOpts::default()).unwrap();
        assert!(matches!(&plan.steps[0], Step::Run { cmd } if cmd.program == "sh"));
        assert!(plan.review.method.starts_with("Runs its own uninstaller"));
    }

    #[test]
    fn appimage_names() {
        assert_eq!(appimage_name("T3-Code-0.9.8-x86_64.AppImage"), ("T3 Code".into(), "0.9.8".into()));
        assert_eq!(appimage_name("Obsidian-1.10.6.AppImage"), ("Obsidian".into(), "1.10.6".into()));
        assert_eq!(appimage_name("cursor_v2.1.0_x86_64.AppImage"), ("cursor".into(), "2.1.0".into()));
        assert_eq!(appimage_name("nvim.appimage"), ("nvim".into(), "".into()));
    }
}
