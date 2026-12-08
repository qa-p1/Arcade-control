//! Sampling (1 s while visible, nothing while hidden; SPEC §4.3).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use serde::Serialize;
use sysinfo::{Components, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};

use crate::net::NetCounter;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Proc {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub exe: Option<PathBuf>,
    pub cmd: Vec<String>,
    pub user: Option<String>,
    /// Percent of one core × cores (like top: 0–100 × n).
    pub cpu: f32,
    pub mem: u64,
    /// Disk bytes per second (read + write).
    pub disk: u64,
    /// Network bytes per second, when per-app network is available.
    pub net: Option<u64>,
    pub started: u64,
    /// systemd unit (Linux cgroup leaf).
    pub unit: Option<String>,
    pub flatpak: Option<String>,
    pub appimage: Option<PathBuf>,
    pub bundle: Option<String>,
    pub window: bool,
    /// A per-user service manager that adopts orphans (systemd --user).
    pub subreaper: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    pub at_ms: i64,
    pub procs: Vec<Proc>,
    /// 0–100 across all cores.
    pub cpu: f32,
    pub cores: usize,
    pub mem_used: u64,
    pub mem_total: u64,
    pub gpu: Option<f32>,
    pub temp: Option<f32>,
    /// False until a per-app network source is working.
    pub net_ready: bool,
}

pub struct Sampler {
    sys: System,
    comps: Components,
    net: Box<dyn NetCounter>,
    last: Option<Instant>,
    windows: HashSet<u32>,
    windows_at: Option<Instant>,
    statics: HashMap<u32, (Option<String>, Option<String>, Option<PathBuf>)>,
    /// The history sampler's mode: names and numbers only (no command lines, windows or sensors).
    lite: bool,
}

impl Default for Sampler {
    fn default() -> Self {
        Sampler::new()
    }
}

impl Sampler {
    pub fn new() -> Sampler {
        Sampler {
            sys: System::new_with_specifics(RefreshKind::nothing()),
            comps: Components::new(),
            net: crate::net::system(),
            last: None,
            windows: HashSet::new(),
            windows_at: None,
            statics: HashMap::new(),
            lite: false,
        }
    }

    /// For the background history sampler: no command lines, executables, users, windows or sensors.
    pub fn lite() -> Sampler {
        Sampler { lite: true, ..Sampler::new() }
    }

    /// One sample. The first call has CPU at 0 (no baseline yet); the UI takes
    /// a second one 200 ms later so the first useful numbers arrive in < 1 s.
    pub fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        let secs = self.last.map(|l| now.duration_since(l).as_secs_f64()).unwrap_or(1.0).max(0.05);
        self.last = Some(now);
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        let kind = if self.lite {
            ProcessRefreshKind::nothing().with_cpu().with_memory().with_disk_usage()
        } else {
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_disk_usage()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .with_user(UpdateKind::OnlyIfNotSet)
        };
        self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        if !self.lite && self.windows_at.map(|t| now.duration_since(t).as_secs() >= 2).unwrap_or(true) {
            self.windows = window_pids();
            self.windows_at = Some(now);
        }
        let net = self.net.sample();
        let cores = self.sys.cpus().len().max(1);
        let live: HashSet<u32> = self.sys.processes().keys().map(|p| p.as_u32()).collect();
        self.statics.retain(|k, _| live.contains(k));
        let mut procs = Vec::with_capacity(live.len());
        for (pid, p) in self.sys.processes() {
            if p.thread_kind().is_some() {
                continue;
            }
            let pid = pid.as_u32();
            let st = if self.lite { (None, None, None) } else { self.statics.entry(pid).or_insert_with(|| linux_extras(pid)).clone() };
            let du = p.disk_usage();
            let name = p.name().to_string_lossy().to_string();
            procs.push(Proc {
                pid,
                ppid: p.parent().map(|x| x.as_u32()),
                exe: p.exe().map(PathBuf::from),
                cmd: p.cmd().iter().map(|s| s.to_string_lossy().to_string()).collect(),
                user: p.user_id().map(|u| u.to_string()),
                cpu: p.cpu_usage(),
                mem: p.memory(),
                disk: ((du.read_bytes + du.written_bytes) as f64 / secs) as u64,
                net: net.as_ref().map(|m| m.get(&pid).copied().unwrap_or(0)),
                started: p.start_time(),
                subreaper: name == "systemd" && pid != 1,
                name,
                unit: st.0,
                flatpak: st.1,
                appimage: st.2,
                bundle: None,
                window: self.windows.contains(&pid),
            });
        }
        let temp = if self.lite { None } else { self.temperature() };
        Snapshot {
            at_ms: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0),
            procs,
            cpu: self.sys.global_cpu_usage(),
            cores,
            mem_used: self.sys.used_memory(),
            mem_total: self.sys.total_memory(),
            gpu: if self.lite { None } else { gpu_busy() },
            temp,
            net_ready: net.is_some(),
        }
    }

    /// CPU package temperature where the OS exposes it (no kernel drivers; PLAN R8).
    fn temperature(&mut self) -> Option<f32> {
        self.comps.refresh(true);
        let pick = |l: &str| {
            let l = l.to_ascii_lowercase();
            l.contains("tctl") || l.contains("package") || l.contains("tdie") || l.contains("cpu") || l.contains("pmu tdie")
        };
        self.comps.iter().filter(|c| pick(c.label())).filter_map(|c| c.temperature()).filter(|t| t.is_finite() && *t > 0.0).reduce(f32::max)
    }
}

/// cgroup unit, Flatpak id and AppImage of a process (Linux; read once per pid).
fn linux_extras(pid: u32) -> (Option<String>, Option<String>, Option<PathBuf>) {
    if !cfg!(target_os = "linux") {
        return (None, None, None);
    }
    let unit = std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("0::").map(|p| p.rsplit('/').next().unwrap_or("").to_string())))
        .filter(|u| !u.is_empty());
    let flatpak = std::fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info"))
        .ok()
        .and_then(|t| t.lines().skip_while(|l| l.trim() != "[Application]").find_map(|l| l.strip_prefix("name=").map(str::to_string)));
    let appimage = std::fs::read(format!("/proc/{pid}/environ"))
        .ok()
        .and_then(|b| b.split(|c| *c == 0).find_map(|kv| kv.strip_prefix(b"APPIMAGE=").map(|v| PathBuf::from(String::from_utf8_lossy(v).to_string()))));
    (unit, flatpak, appimage)
}

/// Processes that own a top-level window.
pub fn window_pids() -> HashSet<u32> {
    #[cfg(target_os = "linux")]
    {
        // Hyprland: one JSON call; other desktops fall back to "no window info".
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            if let Ok(o) = arcade_link::process::command("hyprctl").args(["clients", "-j"]).output() {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) {
                    return v.as_array().into_iter().flatten().filter_map(|c| c["pid"].as_u64()).map(|p| p as u32).collect();
                }
            }
        }
        HashSet::new()
    }
    #[cfg(windows)]
    {
        crate::quit::win::top_level_windows().into_iter().map(|(_, pid)| pid).collect()
    }
    #[cfg(target_os = "macos")]
    {
        // Foreground apps (those with a Dock icon) own windows; System Events lists them.
        let script = "tell application \"System Events\" to get unix id of every process whose background only is false";
        arcade_link::process::command("osascript")
            .args(["-e", script])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).split(',').filter_map(|s| s.trim().parse().ok()).collect())
            .unwrap_or_default()
    }
}

/// GPU busy percent where the driver exposes it without tools (amdgpu sysfs),
/// else `nvidia-smi` when present.
pub fn gpu_busy() -> Option<f32> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
            for e in rd.flatten() {
                if let Ok(t) = std::fs::read_to_string(e.path().join("device/gpu_busy_percent")) {
                    if let Ok(v) = t.trim().parse::<f32>() {
                        return Some(v);
                    }
                }
            }
        }
    }
    nvidia_smi()
}

fn nvidia_smi() -> Option<f32> {
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*HAS.get_or_init(|| arcade_link::process::command("nvidia-smi").arg("-L").output().map(|o| o.status.success()).unwrap_or(false)) {
        return None;
    }
    let o = arcade_link::process::command("nvidia-smi").args(["--query-gpu=utilization.gpu", "--format=csv,noheader,nounits"]).output().ok()?;
    String::from_utf8_lossy(&o.stdout).lines().next()?.trim().parse().ok()
}
