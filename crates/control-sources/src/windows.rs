//! Windows sources: uninstall keys, winget, Store/MSIX, Scoop, Chocolatey and
//! portable apps. Machine-readable output throughout: PowerShell objects as
//! JSON, Chocolatey's `--limit-output`, Scoop's own manifests.

use std::path::{Path, PathBuf};

use control_core::model::{Available, Kind, Record, SourceId, Update};
use control_core::ops::Op;
use control_core::plan::{Check, Cmd, Plan, Step};

use crate::parse::windows as p;
use crate::{leftovers, Details, Permission, RemoveOpts, ScanCx, Source};

/// Runs a PowerShell script and returns stdout. Tests answer by script name.
pub fn ps(cx: &ScanCx, name: &str, script: &str) -> Result<String, String> {
    if cx.root != Path::new("/") {
        return cx.run_ok("powershell", &[name]);
    }
    let full = format!("$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=[Text.Encoding]::UTF8;{script}");
    cx.run_ok("powershell", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &full])
}

pub const PS_UNINSTALL_KEYS: &str = r#"$roots=@('HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall','HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall','HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall');$out=foreach($r in $roots){if(Test-Path $r){Get-ChildItem $r -ErrorAction SilentlyContinue|ForEach-Object{$p=Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue;[pscustomobject]@{Key=($_.Name -replace '^HKEY_LOCAL_MACHINE','HKLM' -replace '^HKEY_CURRENT_USER','HKCU');DisplayName=$p.DisplayName;DisplayVersion=$p.DisplayVersion;Publisher=$p.Publisher;InstallLocation=$p.InstallLocation;InstallDate=$p.InstallDate;EstimatedSize=$p.EstimatedSize;UninstallString=$p.UninstallString;QuietUninstallString=$p.QuietUninstallString;DisplayIcon=$p.DisplayIcon;SystemComponent=$p.SystemComponent;ParentKeyName=$p.ParentKeyName;WindowsInstaller=$p.WindowsInstaller;ReleaseType=$p.ReleaseType}}}};ConvertTo-Json -InputObject @($out) -Compress -Depth 3"#;

pub const PS_APPX: &str = r#"$out=Get-AppxPackage|Where-Object{-not $_.IsFramework -and -not $_.IsResourcePackage}|Select-Object Name,PackageFullName,PackageFamilyName,@{n='Version';e={$_.Version.ToString()}},InstallLocation,Publisher,NonRemovable,@{n='SignatureKind';e={[int]$_.SignatureKind}};ConvertTo-Json -InputObject @($out) -Compress -Depth 3"#;

pub const PS_WINGET: &str = r#"if(-not (Get-Module -ListAvailable Microsoft.WinGet.Client)){exit 3};Import-Module Microsoft.WinGet.Client;$out=Get-WinGetPackage|Select-Object Name,Id,InstalledVersion,Source,IsUpdateAvailable,@{n='AvailableVersions';e={@($_.AvailableVersions|Select-Object -First 1)}};ConvertTo-Json -InputObject @($out) -Compress -Depth 3"#;

pub const PS_LNK: &str = r#"$sh=New-Object -ComObject WScript.Shell;$dirs=@([Environment]::GetFolderPath('StartMenu'),[Environment]::GetFolderPath('CommonStartMenu'));$out=foreach($d in $dirs){Get-ChildItem $d -Recurse -Filter *.lnk -ErrorAction SilentlyContinue|ForEach-Object{$t=$sh.CreateShortcut($_.FullName).TargetPath;[pscustomobject]@{Link=$_.FullName;Name=$_.BaseName;Target=$t}}};ConvertTo-Json -InputObject @($out) -Compress"#;

fn quiet_or_note(plan: &mut Plan, r: &Record) {
    if r.extra("quiet").is_none() && r.extra("productCode").is_none() {
        // R3: uninstallers that insist on their own UI.
        plan.steps.push(Step::Note { text: format!("Finish in {}'s uninstaller window.", r.name) });
        plan.review.warnings.push(format!("{} has no silent uninstall: its own window opens. Finish there.", r.name));
    }
}

/// The removal step for one uninstall entry (SPEC §4.1 "Registry entry").
pub fn registry_remove_step(r: &Record) -> Result<Step, String> {
    let system = r.scope.as_deref() == Some("system");
    if let Some(code) = r.extra("productCode") {
        return Ok(if system {
            Step::Elevated { ops: vec![Op::MsiUninstall { product_code: code.into() }] }
        } else {
            Step::Run { cmd: Cmd::new("msiexec.exe", &["/x", code, "/qb", "/norestart"]) }
        });
    }
    if system {
        return Ok(Step::Elevated { ops: vec![Op::RunUninstallEntry { key: r.id.clone(), quiet: r.extra("quiet").is_some() }] });
    }
    let line = r.uninstaller.clone().ok_or_else(|| format!("{} has no uninstall command", r.name))?;
    let argv = control_elevate_split(&line);
    Ok(Step::Run { cmd: Cmd::new(&argv[0], &argv[1..].iter().map(String::as_str).collect::<Vec<_>>()) })
}

/// Same splitting rules as the elevated side (control-elevate), kept here so
/// sources don't depend on the elevation crate.
fn control_elevate_split(line: &str) -> Vec<String> {
    let line = line.trim();
    let (prog, rest) = if let Some(st) = line.strip_prefix('"') {
        match st.find('"') {
            Some(i) => (st[..i].to_string(), st[i + 1..].trim().to_string()),
            None => (st.to_string(), String::new()),
        }
    } else if let Some(i) = line.to_ascii_lowercase().find(".exe") {
        (line[..i + 4].to_string(), line[i + 4..].trim().to_string())
    } else {
        match line.split_once(char::is_whitespace) {
            Some((a, b)) => (a.to_string(), b.trim().to_string()),
            None => (line.to_string(), String::new()),
        }
    };
    let mut out = vec![prog];
    let mut cur = String::new();
    let mut quoted = false;
    for c in rest.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub struct Registry;

impl Source for Registry {
    fn id(&self) -> SourceId {
        SourceId::Registry
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.os == "windows"
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        p::registry(&ps(cx, "uninstall-keys", PS_UNINSTALL_KEYS)?)
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        let mut names = vec![rec.name.as_str()];
        if let Some(pb) = rec.publisher.as_deref() {
            names.push(pb);
        }
        let mut d = Details { data: leftovers::find(cx, &names), ..Default::default() };
        if let Some(u) = &rec.uninstaller {
            d.fields.push(("Its own uninstaller".into(), u.clone()));
        }
        if let Some(p) = &rec.install_path {
            d.fields.push(("Installed in".into(), p.display().to_string()));
        }
        Ok(d)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} apps", recs.len()) });
        for r in recs {
            plan = plan.step(registry_remove_step(r)?);
            quiet_or_note(&mut plan, r);
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
            plan.effects.freed += r.size.unwrap_or(0) as i64;
            if opts.data {
                let found = leftovers::find(cx, &[&r.name]);
                if !found.is_empty() {
                    plan.steps.push(Step::Trash { paths: found.iter().map(|f| f.0.clone()).collect() });
                    plan.effects.freed += found.iter().map(|f| f.1 as i64).sum::<i64>();
                    plan.effects.data.extend(found);
                }
            }
        }
        plan.review.method =
            if recs.iter().any(|r| r.extra("productCode").is_some()) { "msiexec /x (Windows Installer)".into() } else { "Runs its own uninstaller".into() };
        if recs.iter().any(|r| r.scope.as_deref() == Some("system")) {
            plan.review.method.push_str(", asks for permission once");
        }
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source: SourceId::Registry, id: r.id.clone() }).collect() });
        plan.rescan = vec![SourceId::Registry, SourceId::Winget];
        Ok(plan)
    }
}

pub struct Winget;

impl Winget {
    fn list(cx: &ScanCx) -> Result<(Vec<Record>, Vec<Update>), String> {
        match ps(cx, "winget-ps", PS_WINGET) {
            Ok(j) => p::winget_ps(&j),
            Err(_) => Ok(p::winget_list(&cx.run_ok("winget", &["list", "--accept-source-agreements", "--disable-interactivity"])?)),
        }
    }
}

impl Source for Winget {
    fn id(&self) -> SourceId {
        SourceId::Winget
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("winget")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        Ok(Self::list(cx)?.0.into_iter().filter(|r| r.source == SourceId::Winget).collect())
    }
    fn plan_remove(&self, _cx: &ScanCx, recs: &[Record], _opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} apps", recs.len()) });
        for r in recs {
            plan = plan.step(Step::Run {
                cmd: Cmd::new("winget", &["uninstall", "--id", &r.id, "--exact", "--silent", "--accept-source-agreements", "--disable-interactivity"]),
            });
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
        }
        plan.review.method = "winget uninstall (Windows may ask for permission)".into();
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source: SourceId::Winget, id: r.id.clone() }).collect() });
        plan.rescan = vec![SourceId::Winget, SourceId::Registry];
        Ok(plan)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        let out = cx.run("winget", &["search", q, "--accept-source-agreements", "--disable-interactivity"])?;
        Ok(p::winget_search(&out.stdout))
    }
    fn plan_install(&self, _cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let src = pkg.extra.get("wingetSource").cloned().unwrap_or_else(|| "winget".into());
        let mut plan = Plan::new(format!("Install {}", pkg.name)).step(Step::Run {
            cmd: Cmd::new(
                "winget",
                &[
                    "install",
                    "--id",
                    &pkg.id,
                    "--exact",
                    "--source",
                    &src,
                    "--silent",
                    "--accept-package-agreements",
                    "--accept-source-agreements",
                    "--disable-interactivity",
                ],
            ),
        });
        plan.effects.installs.push((format!("{} {}", pkg.name, pkg.version), pkg.size));
        plan.review.method = "winget install (Windows may ask for permission)".into();
        plan.rescan = vec![SourceId::Winget, SourceId::Registry, SourceId::Store];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        Ok(Self::list(cx)?.1)
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} app(s) with winget", ups.len()));
        for u in ups {
            plan = plan.step(Step::Run {
                cmd: Cmd::new(
                    "winget",
                    &["upgrade", "--id", &u.id, "--exact", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"],
                ),
            });
        }
        plan.rescan = vec![SourceId::Winget, SourceId::Registry];
        Ok(plan)
    }
}

pub struct Store;

impl Source for Store {
    fn id(&self) -> SourceId {
        SourceId::Store
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.os == "windows"
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        p::appx(&ps(cx, "appx", PS_APPX)?)
    }
    fn details(&self, _cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        // Store capabilities are shown with a link to the Settings page that changes them (SPEC §4.8).
        let fam = rec.extra("family").unwrap_or("");
        Ok(Details {
            permissions: vec![Permission {
                id: format!("ms-settings:appsfeatures-app?{fam}"),
                title: "App permissions".into(),
                detail: "Change them in Settings → Apps".into(),
                granted: true,
                changeable: false,
            }],
            permissions_note: Some("Windows changes these in Settings; they apply the next time the app starts.".into()),
            fields: vec![("Package".into(), rec.id.clone())],
            ..Default::default()
        })
    }
    fn plan_remove(&self, _cx: &ScanCx, recs: &[Record], _opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} Store apps", recs.len()) });
        for r in recs {
            plan = plan.step(Step::Run {
                cmd: Cmd::new(
                    "powershell",
                    &["-NoProfile", "-NonInteractive", "-Command", &format!("Remove-AppxPackage -Package '{}'", r.id.replace('\'', "''"))],
                ),
            });
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
        }
        plan.review.method = "Removes the package (its data goes with it)".into();
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source: SourceId::Store, id: r.id.clone() }).collect() });
        plan.rescan = vec![SourceId::Store];
        Ok(plan)
    }
}

pub struct Scoop;

impl Scoop {
    fn root(cx: &ScanCx) -> PathBuf {
        std::env::var_os("SCOOP").filter(|_| cx.root == Path::new("/")).map(PathBuf::from).unwrap_or_else(|| cx.home.join("scoop"))
    }
}

impl Source for Scoop {
    fn id(&self) -> SourceId {
        SourceId::Scoop
    }
    fn available(&self, cx: &ScanCx) -> bool {
        Self::root(cx).join("apps").is_dir()
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(Self::root(cx).join("apps")).map_err(|e| e.to_string())?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name == "scoop" {
                continue;
            }
            let cur = e.path().join("current");
            let m: serde_json::Value = std::fs::read_to_string(cur.join("manifest.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            let mut r = Record::new(SourceId::Scoop, &name, &name).with_version(m.get("version").and_then(|v| v.as_str()).unwrap_or(""));
            r.description = m.get("description").and_then(|v| v.as_str()).unwrap_or("").into();
            r.install_path = Some(e.path());
            r.scope = Some("user".into());
            r.kind = if m.get("shortcuts").is_some() { Kind::App } else { Kind::Cli };
            out.push(r);
        }
        Ok(out)
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} Scoop apps", recs.len()) });
        for r in recs {
            // Never --purge: the persisted data goes to the Recycle Bin below, so it can be put back.
            let c = Cmd::new("scoop", &["uninstall"]);
            if opts.data {
                let persist = Self::root(cx).join("persist").join(&r.id);
                if persist.is_dir() {
                    let s = crate::tree_size(&persist);
                    plan.effects.data.push((persist, s));
                }
            }
            plan = plan.step(Step::Run { cmd: c.arg(&r.id) });
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.install_path.as_deref().map(crate::tree_size)));
        }
        let data: Vec<_> = plan.effects.data.iter().map(|d| d.0.clone()).collect();
        if !data.is_empty() {
            plan.steps.push(Step::Trash { paths: data });
        }
        plan.review.method = format!("scoop uninstall{}", if opts.data { "; its persisted data goes to the Recycle Bin" } else { "" });
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source: SourceId::Scoop, id: r.id.clone() }).collect() });
        plan.rescan = vec![SourceId::Scoop];
        Ok(plan)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        // `scoop search` prints a table: Name Version Source Binaries.
        let out = cx.run("scoop", &["search", q])?;
        Ok(out
            .stdout
            .lines()
            .skip_while(|l| !l.trim_start().starts_with("----"))
            .skip(1)
            .filter_map(|l| {
                let w: Vec<&str> = l.split_whitespace().collect();
                let mut a = Available {
                    source: SourceId::Scoop,
                    id: w.first()?.to_string(),
                    name: w.first()?.to_string(),
                    version: w.get(1).unwrap_or(&"").to_string(),
                    ..Default::default()
                };
                a.extra.insert("bucket".into(), w.get(2).unwrap_or(&"").to_string());
                Some(a)
            })
            .collect())
    }
    fn plan_install(&self, _cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Install {}", pkg.name)).step(Step::Run { cmd: Cmd::new("scoop", &["install", &pkg.id]) });
        plan.review.method = "scoop install (no permission needed)".into();
        plan.rescan = vec![SourceId::Scoop];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        Ok(p::scoop_status(&cx.run_ok("scoop", &["status"])?))
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} Scoop app(s)", ups.len()))
            .step(Step::Run { cmd: Cmd::new("scoop", &["update"]).args(ups.iter().map(|u| u.id.clone())) });
        plan.rescan = vec![SourceId::Scoop];
        Ok(plan)
    }
}

pub struct Choco;

impl Source for Choco {
    fn id(&self) -> SourceId {
        SourceId::Choco
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.runner.exists("choco")
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        Ok(p::choco_pipes(&cx.run_ok("choco", &["list", "--limit-output"])?)
            .into_iter()
            .map(|c| {
                let mut r = Record::new(SourceId::Choco, &c[0], &c[0]).with_version(c.get(1).cloned().unwrap_or_default()).with_kind(Kind::Cli);
                if c[0] == "chocolatey" || c[0].starts_with("KB") || c[0].starts_with("vcredist") || c[0].starts_with("dotnet") {
                    r.kind = Kind::System;
                }
                r.scope = Some("system".into());
                r
            })
            .collect())
    }
    fn plan_remove(&self, _cx: &ScanCx, recs: &[Record], _opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} packages", recs.len()) })
            .step(Step::Elevated { ops: vec![Op::Choco { verb: "uninstall".into(), packages: recs.iter().map(|r| r.id.clone()).collect() }] });
        for r in recs {
            plan.effects.removes.push((format!("{} {}", r.name, r.version), None));
        }
        plan.review.method = "choco uninstall (asks for permission)".into();
        plan.rescan = vec![SourceId::Choco, SourceId::Registry];
        Ok(plan)
    }
    fn search(&self, cx: &ScanCx, q: &str) -> Result<Vec<Available>, String> {
        Ok(p::choco_pipes(&cx.run_ok("choco", &["search", q, "--limit-output"])?)
            .into_iter()
            .map(|c| Available {
                source: SourceId::Choco,
                id: c[0].clone(),
                name: c[0].clone(),
                version: c.get(1).cloned().unwrap_or_default(),
                ..Default::default()
            })
            .collect())
    }
    fn plan_install(&self, _cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        let mut plan =
            Plan::new(format!("Install {}", pkg.name)).step(Step::Elevated { ops: vec![Op::Choco { verb: "install".into(), packages: vec![pkg.id.clone()] }] });
        plan.review.method = "choco install (asks for permission)".into();
        plan.rescan = vec![SourceId::Choco, SourceId::Registry];
        Ok(plan)
    }
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>, String> {
        Ok(p::choco_pipes(&cx.run_ok("choco", &["outdated", "--limit-output"])?)
            .into_iter()
            .filter(|c| c.len() >= 3)
            .map(|c| Update { source: SourceId::Choco, id: c[0].clone(), name: c[0].clone(), from: c[1].clone(), to: c[2].clone(), extra: Default::default() })
            .collect())
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        let mut plan = Plan::new(format!("Update {} Chocolatey package(s)", ups.len()))
            .step(Step::Elevated { ops: vec![Op::Choco { verb: "upgrade".into(), packages: ups.iter().map(|u| u.id.clone()).collect() }] });
        plan.rescan = vec![SourceId::Choco];
        Ok(plan)
    }
}

pub struct Portable;

/// Start-menu shortcuts to programs with no uninstall entry (portable apps).
pub fn portable_from(lnks_json: &str, registry: &[Record]) -> Vec<Record> {
    let v: serde_json::Value = serde_json::from_str(lnks_json.trim().trim_start_matches('\u{feff}')).unwrap_or_default();
    let arr = match v {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Null => Vec::new(),
        o => vec![o],
    };
    let installs: Vec<String> = registry.iter().filter_map(|r| r.install_path.as_ref().map(|p| p.display().to_string().to_ascii_lowercase())).collect();
    let mut out: Vec<Record> = Vec::new();
    for l in arr {
        let (Some(link), Some(name), Some(target)) = (l["Link"].as_str(), l["Name"].as_str(), l["Target"].as_str()) else { continue };
        let t = target.to_ascii_lowercase();
        if !t.ends_with(".exe")
            || t.starts_with("c:\\windows")
            || t.contains("\\program files")
            || t.contains("\\windowsapps\\")
            || installs.iter().any(|i| !i.is_empty() && t.starts_with(i.as_str()))
            || name.to_ascii_lowercase().contains("uninstall")
        {
            continue;
        }
        if out.iter().any(|r| r.install_path.as_deref() == Path::new(target).parent()) {
            continue;
        }
        let mut r = Record::new(SourceId::Portable, link, name);
        r.install_path = Path::new(target).parent().map(Path::to_path_buf);
        r.description = format!("Portable app in {}", r.install_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
        r.launcher = Some(link.to_string());
        r.scope = Some("user".into());
        out.push(r);
    }
    out
}

impl Source for Portable {
    fn id(&self) -> SourceId {
        SourceId::Portable
    }
    fn available(&self, cx: &ScanCx) -> bool {
        cx.os == "windows"
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let reg = Registry.scan(cx).unwrap_or_default();
        Ok(portable_from(&ps(cx, "lnk", PS_LNK)?, &reg))
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Remove {}", recs[0].name) } else { format!("Remove {} portable apps", recs.len()) });
        let mut paths = Vec::new();
        for r in recs {
            paths.push(PathBuf::from(&r.id));
            if let Some(p) = &r.install_path {
                let s = crate::tree_size(p);
                paths.push(p.clone());
                plan.effects.removes.push((format!("{} ({})", r.name, p.display()), Some(s)));
                plan.effects.freed += s as i64;
            }
            if opts.data {
                plan.effects.data.extend(leftovers::find(cx, &[&r.name]));
            }
        }
        plan.review.method = "Moves its folder and shortcut to the Recycle Bin".into();
        plan = plan.step(Step::Trash { paths });
        if !plan.effects.data.is_empty() {
            plan.steps.push(Step::Trash { paths: plan.effects.data.iter().map(|d| d.0.clone()).collect() });
        }
        plan.rescan = vec![SourceId::Portable];
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::FakeHttp;
    use crate::{fixture, FakeRunner};
    use std::sync::Arc;

    fn cx(r: FakeRunner) -> ScanCx {
        let root = crate::temp_root("win");
        ScanCx::test("windows", &root, Arc::new(r), Arc::new(FakeHttp::default()))
    }

    #[test]
    fn registry_plans() {
        let c = cx(FakeRunner::new().answer("powershell uninstall-keys", &fixture("windows/registry/uninstall.json")));
        let recs = Registry.scan(&c).unwrap();
        let discord = Registry.plan_remove(&c, &recs[0..1], RemoveOpts::default()).unwrap();
        assert!(matches!(&discord.steps[0], Step::Run { cmd } if cmd.args == vec!["--uninstall", "-s"]));
        assert!(discord.review.warnings.is_empty(), "quiet string present");
        let zip = Registry.plan_remove(&c, &recs[1..2], RemoveOpts::default()).unwrap();
        assert_eq!(zip.ops(), vec![&Op::MsiUninstall { product_code: "{23170F69-40C1-2702-2501-000001000000}".into() }]);
        let steam = Registry.plan_remove(&c, &recs[2..3], RemoveOpts::default()).unwrap();
        assert!(matches!(steam.ops()[0], Op::RunUninstallEntry { quiet: false, .. }));
        assert!(!steam.review.warnings.is_empty(), "Steam's uninstaller has its own window");
        assert_eq!(
            control_elevate_split(r#"rundll32.exe "C:\Program Files\My App\uninst.dll",Uninstall"#),
            vec!["rundll32.exe", r"C:\Program Files\My App\uninst.dll,Uninstall"]
        );
        assert_eq!(control_elevate_split(r#"msiexec.exe /I "C:\Program Files\App\setup.msi""#), vec!["msiexec.exe", "/I", r"C:\Program Files\App\setup.msi"]);
    }

    #[test]
    fn winget_and_choco() {
        let c = cx(FakeRunner::new()
            .answer("powershell winget-ps", &fixture("winget/1.11/Get-WinGetPackage.json"))
            .answer("choco list --limit-output", &fixture("choco/2.4/list.txt"))
            .answer("choco outdated --limit-output", &fixture("choco/2.4/outdated.txt")));
        assert_eq!(Winget.scan(&c).unwrap().len(), 3);
        assert_eq!(Winget.updates(&c).unwrap().len(), 1);
        let ch = Choco.scan(&c).unwrap();
        assert_eq!(ch[0].kind, Kind::System);
        let plan = Choco.plan_remove(&c, &ch[1..2], RemoveOpts::default()).unwrap();
        assert_eq!(plan.ops(), vec![&Op::Choco { verb: "uninstall".into(), packages: vec!["git".into()] }]);
        assert_eq!(Choco.updates(&c).unwrap()[0].to, "2.51.1");
    }

    #[test]
    fn winget_falls_back_to_the_table() {
        let c = cx(FakeRunner::new()
            .fail("powershell winget-ps", 3, "")
            .answer("winget list --accept-source-agreements --disable-interactivity", &fixture("winget/1.11/list.txt")));
        assert_eq!(Winget.scan(&c).unwrap().len(), 3);
    }

    #[test]
    fn store_and_portable() {
        let c = cx(FakeRunner::new().answer("powershell appx", &fixture("windows/appx/store.json")));
        let s = Store.scan(&c).unwrap();
        assert_eq!(s.len(), 3);
        let plan = Store.plan_remove(&c, &s[0..1], RemoveOpts::default()).unwrap();
        assert!(matches!(&plan.steps[0], Step::Run { cmd } if cmd.args.last().unwrap().contains("SpotifyAB.SpotifyMusic_1.277")));
        let reg = p::registry(&fixture("windows/registry/uninstall.json")).unwrap();
        let lnks = r#"[{"Link":"C:\\Users\\me\\Start Menu\\Programs\\3uTools.lnk","Name":"3uTools","Target":"C:\\Tools\\3uTools\\3uTools.exe"},{"Link":"x.lnk","Name":"Discord","Target":"C:\\Users\\me\\AppData\\Local\\Discord\\Update.exe"},{"Link":"y.lnk","Name":"Notepad","Target":"C:\\Windows\\notepad.exe"}]"#;
        let por = portable_from(lnks, &reg);
        assert_eq!(por.len(), 1);
        assert_eq!(por[0].name, "3uTools");
    }
}
