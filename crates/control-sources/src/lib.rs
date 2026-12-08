//! Software sources (SPEC §4.1, §4.2). Each source implements [`Source`]; one
//! that isn't present on the system is silent (`available() == false`).
//!
//! Every program a source runs goes through a [`Runner`], so whole scans are
//! tested against recorded output (`fixtures/`) with [`FakeRunner`], and the
//! live tests in CI run the same code against the real tools.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use control_core::model::{Available, Record, SourceId, Update};
use control_core::plan::Plan;

pub mod arcade;
pub mod catalog;
pub mod desktop;
pub mod dev;
pub mod http;
pub mod leftovers;
pub mod linux;
pub mod macos;
pub mod parse;
pub mod windows;

pub use http::Http;

/// The output of one program.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn ok(stdout: impl Into<String>) -> Output {
        Output { code: 0, stdout: stdout.into(), stderr: String::new() }
    }
    pub fn success(&self) -> bool {
        self.code == 0
    }
}

/// Runs programs (as the user, with `LC_ALL=C`).
pub trait Runner: Send + Sync {
    fn run(&self, program: &str, args: &[&str]) -> Result<Output, String>;
    /// Whether `program` is on PATH (or an absolute path that exists).
    fn exists(&self, program: &str) -> bool;
}

/// `arcade_link::process::command` for `program`. On Windows, a name on PATH is resolved with PATHEXT first, as a
/// shell would: Scoop's `scoop.cmd` and npm's `npm.cmd` aren't found by a bare name (only `.exe` is tried), and a
/// PowerShell script (`.ps1`) runs through PowerShell.
pub fn program(program: &str) -> std::process::Command {
    if cfg!(windows) {
        if let Some(found) = which(program) {
            let ext = found.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            if ext == "ps1" {
                let mut c = arcade_link::process::command("powershell.exe");
                c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&found);
                return c;
            }
            return arcade_link::process::command(&found);
        }
    }
    arcade_link::process::command(program)
}

/// The real runner: `arcade_link::process::command`, never a console window.
pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<Output, String> {
        let out = self::program(program)
            .args(args)
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .env("NO_COLOR", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        Ok(Output {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }

    fn exists(&self, program: &str) -> bool {
        which(program).is_some()
    }
}

/// Finds a program on PATH (with PATHEXT on Windows).
pub fn which(program: &str) -> Option<PathBuf> {
    let p = Path::new(program);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.PS1".into()).split(';').map(|s| s.to_ascii_lowercase()).collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&std::env::var_os("PATH")?) {
        for e in &exts {
            let c = dir.join(format!("{program}{e}"));
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

/// A runner that answers from recorded outputs: "program arg arg" → output.
#[derive(Default)]
pub struct FakeRunner {
    pub answers: HashMap<String, Output>,
    pub programs: Vec<String>,
    pub calls: Mutex<Vec<String>>,
}

impl FakeRunner {
    pub fn new() -> FakeRunner {
        FakeRunner::default()
    }
    pub fn answer(mut self, cmdline: &str, stdout: &str) -> FakeRunner {
        let prog = cmdline.split(' ').next().unwrap_or_default().to_string();
        if !self.programs.contains(&prog) {
            self.programs.push(prog);
        }
        self.answers.insert(cmdline.to_string(), Output::ok(stdout));
        self
    }
    pub fn fail(mut self, cmdline: &str, code: i32, stderr: &str) -> FakeRunner {
        let prog = cmdline.split(' ').next().unwrap_or_default().to_string();
        if !self.programs.contains(&prog) {
            self.programs.push(prog);
        }
        self.answers.insert(cmdline.to_string(), Output { code, stdout: String::new(), stderr: stderr.into() });
        self
    }
    pub fn has(mut self, program: &str) -> FakeRunner {
        self.programs.push(program.into());
        self
    }
}

impl Runner for FakeRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<Output, String> {
        let line = std::iter::once(program).chain(args.iter().copied()).collect::<Vec<_>>().join(" ");
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).push(line.clone());
        self.answers.get(&line).cloned().ok_or_else(|| format!("no recorded output for `{line}`"))
    }
    fn exists(&self, program: &str) -> bool {
        self.programs.iter().any(|p| p == program)
    }
}

/// Everything a source needs to look at the system.
#[derive(Clone)]
pub struct ScanCx {
    pub os: &'static str,
    pub home: PathBuf,
    /// XDG / platform folders (tests point these into a temporary tree).
    pub data_home: PathBuf,
    pub config_home: PathBuf,
    pub cache_home: PathBuf,
    pub runner: Arc<dyn Runner>,
    pub http: Arc<dyn Http>,
    /// Arcade Link's folders (receipts, catalog).
    pub link: arcade_link::Locations,
    /// Extra roots for tests: replaces `/` when looking at system folders.
    pub root: PathBuf,
}

impl ScanCx {
    pub fn system() -> ScanCx {
        let user = arcade_link::paths::UserDirs::discover();
        let home = user.home.clone();
        let os = control_core::settings::current_os();
        let (data_home, config_home, cache_home) = match os {
            "linux" => (
                env_dir("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")),
                env_dir("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
                env_dir("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache")),
            ),
            "macos" => (home.join("Library/Application Support"), home.join("Library/Preferences"), home.join("Library/Caches")),
            _ => (
                env_dir("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData\\Local")),
                env_dir("APPDATA").unwrap_or_else(|| home.join("AppData\\Roaming")),
                env_dir("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData\\Local")),
            ),
        };
        ScanCx {
            os,
            home,
            data_home,
            config_home,
            cache_home,
            runner: Arc::new(SystemRunner),
            http: Arc::new(http::UreqHttp::new()),
            link: arcade_link::Locations::discover(),
            root: PathBuf::from("/"),
        }
    }

    /// A context for tests rooted in `root` (home is `root/home/u`).
    pub fn test(os: &'static str, root: &Path, runner: Arc<dyn Runner>, http: Arc<dyn Http>) -> ScanCx {
        let home = root.join("home/u");
        ScanCx {
            os,
            data_home: home.join(".local/share"),
            config_home: home.join(".config"),
            cache_home: home.join(".cache"),
            home,
            runner,
            http,
            link: arcade_link::Locations::under(&root.join("arcade-link")),
            root: root.to_path_buf(),
        }
    }

    /// A system path under the test root (`/usr/share/applications` → `root/usr/share/applications`).
    pub fn sys(&self, p: &str) -> PathBuf {
        if self.root == Path::new("/") {
            PathBuf::from(p)
        } else {
            self.root.join(p.trim_start_matches('/'))
        }
    }

    pub fn run(&self, program: &str, args: &[&str]) -> Result<Output, String> {
        self.runner.run(program, args)
    }

    /// Runs and requires exit 0; the error is the tool's own message.
    pub fn run_ok(&self, program: &str, args: &[&str]) -> Result<String, String> {
        let o = self.run(program, args)?;
        if o.success() {
            Ok(o.stdout)
        } else {
            let msg = o.stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            Err(if msg.is_empty() { format!("{program} exited with {}", o.code) } else { msg })
        }
    }
}

fn env_dir(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Details for the details pane (SPEC §4.1).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    pub depends: Vec<String>,
    pub required_by: Vec<String>,
    /// Data folders with sizes (offered by "Also remove its data").
    pub data: Vec<(PathBuf, u64)>,
    pub launchers: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
    /// Permissions (sandboxed apps; SPEC §4.8).
    pub permissions: Vec<Permission>,
    pub permissions_note: Option<String>,
    pub fields: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Permission {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub granted: bool,
    /// Whether Control can change it (Flatpak, Snap) or only show it (Store, TCC).
    pub changeable: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RemoveOpts {
    pub data: bool,
}

/// One software source (PLAN §1).
pub trait Source: Send + Sync {
    fn id(&self) -> SourceId;
    fn available(&self, cx: &ScanCx) -> bool;
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String>;
    fn details(&self, _cx: &ScanCx, _rec: &Record) -> Result<Details, String> {
        Ok(Details::default())
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String>;
    fn search(&self, _cx: &ScanCx, _q: &str) -> Result<Vec<Available>, String> {
        Ok(Vec::new())
    }
    fn plan_install(&self, _cx: &ScanCx, pkg: &Available) -> Result<Plan, String> {
        Err(format!("{} can't install {} yet", self.id().label(), pkg.name))
    }
    fn updates(&self, _cx: &ScanCx) -> Result<Vec<Update>, String> {
        Ok(Vec::new())
    }
    fn plan_update(&self, _cx: &ScanCx, ups: &[Update]) -> Result<Plan, String> {
        Err(format!("{} can't update {} item(s) here", self.id().label(), ups.len()))
    }
}

/// Every source for this OS, in the default order.
pub fn all(os: &str) -> Vec<Box<dyn Source>> {
    let mut v: Vec<Box<dyn Source>> = Vec::new();
    match os {
        "linux" => {
            v.push(Box::new(linux::Pacman));
            v.push(Box::new(linux::Aur));
            v.push(Box::new(linux::Flatpak));
            v.push(Box::new(linux::Snap));
            v.push(Box::new(linux::AppImage));
            v.push(Box::new(linux::Manual));
        }
        "windows" => {
            v.push(Box::new(windows::Winget));
            v.push(Box::new(windows::Store));
            v.push(Box::new(windows::Scoop));
            v.push(Box::new(windows::Choco));
            v.push(Box::new(windows::Registry));
            v.push(Box::new(windows::Portable));
        }
        "macos" => {
            v.push(Box::new(macos::Mas));
            v.push(Box::new(macos::Brew { cask: true }));
            v.push(Box::new(macos::Brew { cask: false }));
            v.push(Box::new(macos::Bundles));
            v.push(Box::new(macos::Pkgs));
        }
        _ => {}
    }
    v.push(Box::new(arcade::Arcade));
    v.push(Box::new(dev::Cargo));
    v.push(Box::new(dev::Pipx));
    v.push(Box::new(dev::Npm));
    v
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Total size of a file or folder tree (apparent bytes; symlinks not followed).
pub fn tree_size(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else { return 0 };
    if m.is_dir() {
        std::fs::read_dir(p).map(|d| d.flatten().map(|e| tree_size(&e.path())).sum()).unwrap_or(0)
    } else {
        m.len()
    }
}

/// Reads a fixture file from the workspace `fixtures/` folder (tests only).
#[doc(hidden)]
pub fn fixture(rel: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures").join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A fresh temporary root for a test (`root/home/u` exists).
#[doc(hidden)]
pub fn temp_root(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("control-src-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("home/u")).unwrap_or_else(|e| panic!("{}: {e}", d.display()));
    d
}
