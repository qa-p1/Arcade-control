//! `--install`, `--uninstall [--remove-data]`, `--repair` and
//! `--integration-status` (CLI-5) on Link's shared installer, the way Arcade
//! Find does it. The start-at-login entry and the update timer are
//! [`crate::timer`]'s, not the shared installer's.

#[cfg(not(windows))]
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use arcade_link::install::{self, AppInfo, Environment, Runtime, State};
#[cfg(not(windows))]
use arcade_link::receipt::ManagedBy;
use arcade_link::receipt::Receipt;

pub fn app_info() -> AppInfo {
    AppInfo {
        id: crate::ID.into(),
        name: crate::NAME.into(),
        filename: "Arcade-Control.AppImage".into(),
        desktop_id: crate::DESKTOP_ID.into(),
        cli_name: "arcade-control".into(),
        background_args: Vec::new(),
        legacy_desktop_ids: Vec::new(),
        autostart_id: format!("{}.Keeper", crate::DESKTOP_ID),
    }
}

pub fn icon_png(px: u32) -> &'static [u8] {
    match px {
        16 => include_bytes!("../../../assets/app-icon/png/16.png"),
        24 => include_bytes!("../../../assets/app-icon/png/24.png"),
        32 => include_bytes!("../../../assets/app-icon/png/32.png"),
        48 => include_bytes!("../../../assets/app-icon/png/48.png"),
        64 => include_bytes!("../../../assets/app-icon/png/64.png"),
        128 => include_bytes!("../../../assets/app-icon/png/128.png"),
        512 => include_bytes!("../../../assets/app-icon/png/512.png"),
        _ => include_bytes!("../../../assets/app-icon/png/256.png"),
    }
}

/// Every folder Control writes, for `--uninstall --remove-data` (to the Trash).
pub fn data_folders() -> Vec<PathBuf> {
    let d = crate::dirs();
    let mut v = vec![d.config, d.data, d.cache];
    v.push(arcade_link::runtime::crash_dir(crate::ID));
    v.sort();
    v.dedup();
    v
}

#[cfg(target_os = "linux")]
fn finish_desktop_metadata(receipt: &Receipt) -> io::Result<()> {
    let Some(path) = &receipt.integration.desktop_entry else { return Ok(()) };
    let content = fs::read_to_string(path)?;
    if !content.lines().any(|line| line == format!("X-Arcade-Id={}", crate::ID)) {
        return Err(io::Error::other("Couldn't update the launcher. Its ownership marker changed."));
    }
    let mut section = "";
    let mut out = String::new();
    for line in content.lines() {
        if line.starts_with('[') {
            section = line;
        }
        // X-Arcade-Lifetime is dropped: older installs declared on-demand; Control is tray-resident on Linux now.
        if section == "[Desktop Entry]" && ["Comment=", "Keywords=", "StartupWMClass=", "Categories=", "X-Arcade-Lifetime="].iter().any(|k| line.starts_with(k))
        {
            continue;
        }
        out.push_str(line);
        out.push('\n');
        if section == "[Desktop Entry]" && line == format!("Name={}", crate::NAME) {
            out += &format!(
                "Comment=Apps, processes, startup, storage and logs in one place\nKeywords=uninstall;install;update;task manager;processes;startup;services;disk;storage;cleanup;system;\nCategories=System;PackageManager;Monitor;\nStartupWMClass={}\n",
                crate::DESKTOP_ID
            );
        }
    }
    out += &format!(
        "\n[Desktop Action Processes]\nName=Processes\nExec={} --toggle processes\n",
        receipt.integration.cli.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| receipt.path.display().to_string())
    );
    let out = out.replacen("[Desktop Entry]\n", "[Desktop Entry]\nActions=Processes;\n", 1);
    arcade_link::paths::write_atomic(path, out.as_bytes(), false)
}

#[cfg(target_os = "linux")]
pub fn install_copy(environment: &Environment, runtime: &Runtime, channel: &str, remove_download: bool) -> io::Result<Receipt> {
    if !runtime.is_appimage() {
        return Err(io::Error::other("--install needs the AppImage, not a development binary"));
    }
    let stage = crate::dirs().cache.join(format!("install-icons-{}", std::process::id()));
    fs::create_dir_all(&stage)?;
    let mut icons = Vec::new();
    for px in [16u32, 24, 32, 48, 64, 128, 256, 512] {
        let source = stage.join(format!("{px}.png"));
        fs::write(&source, icon_png(px))?;
        icons.push(install::Icon { source, size: install::IconSize::Pixels(px as u16) });
    }
    let svg = stage.join("icon.svg");
    fs::write(&svg, include_str!("../../../assets/app-icon/icon.svg"))?;
    icons.push(install::Icon { source: svg, size: install::IconSize::Scalable });
    let existing = environment.receipts().read(crate::ID)?;
    let managed_by = existing.as_ref().map_or(ManagedBy::SelfManaged, |r| r.managed_by);
    let r = install::install(
        environment,
        install::InstallOptions {
            app: &app_info(),
            runtime,
            version: crate::VERSION,
            channel,
            managed_by,
            icons: &icons,
            start_at_login: false,
            remove_download,
            refresh_caches: true,
        },
    );
    let _ = fs::remove_dir_all(&stage);
    let receipt = r?;
    finish_desktop_metadata(&receipt)?;
    after_install(&receipt);
    Ok(receipt)
}

#[cfg(windows)]
pub fn install_copy(_e: &Environment, _r: &Runtime, _c: &str, _rd: bool) -> io::Result<Receipt> {
    Err(io::Error::other("Use the Arcade Control installer (Setup.exe) on Windows"))
}

#[cfg(target_os = "macos")]
pub fn install_copy(environment: &Environment, runtime: &Runtime, channel: &str, _remove_download: bool) -> io::Result<Receipt> {
    use arcade_link::receipt::{InstallMethod, Integration};
    use install::platform::macos;
    let d = install::detect(environment, crate::ID, runtime)?;
    if d.state == State::DevBuild {
        return Err(io::Error::other("development builds can't be installed"));
    }
    let bundle = macos::bundle_for(&runtime.executable).ok_or_else(|| io::Error::other("--install needs the app bundle"))?;
    let target = environment.home.join("Applications").join("Arcade Control.app");
    let target = if macos::in_applications(environment, &bundle) { bundle.clone() } else { target };
    if fs::canonicalize(&target).ok() != fs::canonicalize(&bundle).ok() {
        let stage = target.with_extension(format!("staging-{}", std::process::id()));
        let staged = macos::move_to_applications(environment, &bundle, Some(&stage))?;
        if target.exists() {
            let owned = d.receipt.as_ref().is_some_and(|r| r.path == target);
            if !owned {
                let _ = fs::remove_dir_all(&stage);
                return Err(io::Error::other("Applications already has an Arcade Control that wasn't installed by it"));
            }
            crate::exec::trash_thread(|| trash::delete(&target)).map_err(|e| io::Error::other(e.to_string()))?;
        }
        fs::rename(&staged, &target)?;
        let _ = fs::remove_dir_all(&stage);
    }
    let exe = target.join("Contents/MacOS/arcade-control");
    let on_path = environment.path.as_ref().is_some_and(|p| std::env::split_paths(p).any(|p| p == environment.bin));
    let cli = if on_path { Some(macos::install_cli(environment, "arcade-control", &exe)?) } else { None };
    let old = environment.receipts().read(crate::ID)?;
    let now = arcade_link::manifest::now_rfc3339();
    let receipt = Receipt {
        schema: 1,
        id: crate::ID.into(),
        version: crate::VERSION.into(),
        channel: channel.into(),
        method: InstallMethod::MacosBundle,
        managed_by: old.as_ref().map_or(ManagedBy::SelfManaged, |r| r.managed_by),
        path: target,
        integration: Integration { cli, ..Default::default() },
        previous: None,
        installed_at: old.as_ref().map_or_else(|| now.clone(), |r| r.installed_at.clone()),
        updated_at: now,
    };
    environment.receipts().write(&receipt)?;
    after_install(&receipt);
    Ok(receipt)
}

/// The daily update check and the shortcut keeper (both per Settings).
/// The program inside what the receipt points at (a macOS receipt names the bundle).
fn installed_program(r: &Receipt) -> String {
    let p = if r.path.extension().is_some_and(|e| e == "app") { r.path.join("Contents/MacOS/arcade-control") } else { r.path.clone() };
    p.to_string_lossy().into_owned()
}

/// Starts the copy just installed, in the tray. An older copy still running would keep the lock, so it is asked to
/// quit first; one that is busy with a job stays, and the new copy takes over at its next start.
fn start_installed(r: &Receipt) {
    if !crate::resident::SUPPORTED {
        return;
    }
    if crate::handoff::running() {
        let _ = crate::handoff::send(&["--quit".to_string()]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while crate::handoff::running() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    let mut command = arcade_link::process::command(installed_program(r));
    command.arg("--background").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Err(e) = command.spawn() {
        eprintln!("arcade-control: Installed, but couldn't start it: {e}");
    }
}

fn after_install(r: &Receipt) {
    let exe = installed_program(r);
    crate::timer::set_executable(&exe);
    // An on-demand app shows as installed before it first runs: write its Link manifest now.
    let mut doc = crate::link::document();
    doc.manifest.executable = exe;
    doc.additions.install = Some(r.method);
    if let Err(e) = arcade_link::manifest::write_document(&arcade_link::Locations::discover(), &doc) {
        eprintln!("arcade-control: Couldn't write the Arcade Link manifest: {e}");
    }
    let s = crate::settings();
    if let Err(e) = crate::timer::install(&crate::timer::Paths::system(), &s) {
        eprintln!("arcade-control: {e}");
    }
}

pub fn repair(environment: &Environment, runtime: &Runtime) -> io::Result<Receipt> {
    let d = install::detect(environment, crate::ID, runtime)?;
    #[cfg(target_os = "linux")]
    let r = {
        let moved = (d.state != State::DevBuild && d.is_app_image).then_some(d.running_from.as_path());
        let receipt = install::repair(environment, &app_info(), moved)?;
        finish_desktop_metadata(&receipt)?;
        receipt
    };
    #[cfg(not(target_os = "linux"))]
    let r = {
        let mut r = d.receipt.ok_or_else(|| io::Error::other("Arcade Control isn't installed"))?;
        if d.state != State::DevBuild && d.running_from.exists() {
            #[cfg(target_os = "macos")]
            if let Some(b) = install::platform::macos::bundle_for(&d.running_from) {
                r.path = b;
            }
            #[cfg(windows)]
            if d.running_from.file_name() == r.path.file_name() {
                r.path = d.running_from.clone();
            }
        }
        r.updated_at = arcade_link::manifest::now_rfc3339();
        environment.receipts().write(&r)?;
        r
    };
    after_install(&r);
    Ok(r)
}

pub fn uninstall(environment: &Environment, remove_data: bool) -> io::Result<bool> {
    let _ = crate::timer::uninstall(&crate::timer::Paths::system());
    let Some(receipt) = environment.receipts().read(crate::ID)? else {
        if remove_data {
            trash_folders(&data_folders())?;
        }
        return Ok(false);
    };
    #[cfg(windows)]
    {
        let uninstaller = receipt.integration.uninstaller.ok_or_else(|| io::Error::other("The installation has no uninstaller"))?;
        let status = arcade_link::process::command(uninstaller).args(["/SUPPRESSMSGBOXES", "/NORESTART", "/VERYSILENT"]).status()?;
        if !status.success() {
            return Err(io::Error::other("The Windows uninstaller failed"));
        }
        if remove_data {
            trash_folders(&data_folders())?;
        }
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "macos")]
        if let Some(p) = &receipt.integration.cli {
            if fs::read_link(p).is_ok_and(|t| t.starts_with(&receipt.path)) {
                let _ = fs::remove_file(p);
            }
        }
        let _ = &receipt;
        // Link's uninstall deletes only receipt-listed integration; data goes to the Trash here.
        let r = install::uninstall(environment, crate::ID, install::UninstallOptions { remove_data: false, data_folders: &[] })?;
        if remove_data {
            trash_folders(&data_folders())?;
        }
        Ok(r)
    }
}

fn trash_folders(v: &[PathBuf]) -> io::Result<()> {
    let existing: Vec<&Path> = v.iter().map(PathBuf::as_path).filter(|p| p.exists()).collect();
    if existing.is_empty() {
        return Ok(());
    }
    crate::exec::trash_thread(|| trash::delete_all(existing)).map_err(|e| io::Error::other(format!("Couldn't move Control's data to the Trash: {e}")))
}

/// CLI-5 dispatcher. Prints JSON; returns the exit code.
pub fn command(action: &crate::cli::Cmd) -> i32 {
    let result = (|| -> Result<String, String> {
        let environment = Environment::discover().map_err(|e| e.to_string())?;
        let runtime = Runtime::discover().map_err(|e| e.to_string())?;
        let shell = std::env::var("SHELL").unwrap_or_default();
        match action {
            crate::cli::Cmd::IntegrationStatus => {
                let s = install::integration_status(&environment, crate::ID, &shell).map_err(|e| e.to_string())?;
                let mut v = serde_json::to_value(&s).map_err(|e| e.to_string())?;
                v["control"] = crate::timer::status(&crate::timer::Paths::system());
                Ok(v.to_string())
            }
            crate::cli::Cmd::Repair => {
                repair(&environment, &runtime).and_then(|r| serde_json::to_string(&r).map_err(io::Error::other)).map_err(|e| e.to_string())
            }
            crate::cli::Cmd::Uninstall { remove_data } => {
                let removed = uninstall(&environment, *remove_data).map_err(|e| e.to_string())?;
                Ok(serde_json::json!({"uninstalled": removed}).to_string())
            }
            crate::cli::Cmd::Install { channel, keep_download, launch } => {
                let r = install_copy(&environment, &runtime, channel, !keep_download).map_err(|e| e.to_string())?;
                if let Ok(s) = install::integration_status(&environment, crate::ID, &shell) {
                    if let Some(h) = s.path_hint {
                        eprintln!("arcade-control: {h}");
                    }
                }
                if *launch {
                    start_installed(&r);
                }
                serde_json::to_string(&r).map_err(|e| e.to_string())
            }
            _ => Err("not an integration command".into()),
        }
    })();
    match result {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(e) => {
            eprintln!("arcade-control: {e}");
            1
        }
    }
}
