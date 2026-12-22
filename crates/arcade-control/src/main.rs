#![cfg_attr(windows, windows_subsystem = "windows")]
//! Arcade Control's entry point: one-shot CLI modes, and the window process
//! (SPEC §9). On Windows and Linux the window process stays in the tray after
//! its window closes and holds the shortcuts ([`resident`]); it quits only from
//! the tray menu or `--quit`. On macOS it is on demand: it exits a minute after
//! the window closes when no job is running.

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use arcade_control::cli::{self, Cmd};
use arcade_control::link::{ControlHandler, UiCmd};
use arcade_control::store::Store;
use arcade_control::ui::{ControlUi, Window, FULL, POPUP};
use arcade_control::{handoff, host, hotkey, installer, link, resident, ID, NAME, VERSION};
use arcade_link::runtime;
use arcade_link::Locations;
use eframe::egui;

fn code(c: i32) -> ExitCode {
    ExitCode::from(u8::try_from(c).unwrap_or(1))
}

fn status() -> ExitCode {
    let running = handoff::running();
    let s: control_core::cache::UpdatesFile = control_core::files::load(&arcade_control::dirs().updates()).into_inner();
    let ui = if running { handoff::send(&["--status".to_string()]).unwrap_or(serde_json::Value::Null) } else { serde_json::Value::Null };
    println!(
        "{}",
        serde_json::json!({
            "app": ID,
            "version": VERSION,
            "running": running,
            "onDemand": !arcade_control::resident::SUPPORTED,
            "lifetime": if arcade_control::resident::SUPPORTED { "resident" } else { "on-demand" },
            "updates": s.count,
            "ui": ui
        })
    );
    if running {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

fn check_updates() -> ExitCode {
    let cx = control_sources::ScanCx::system();
    let f = arcade_control::store::check_updates(&cx);
    let _ = control_core::files::save(&arcade_control::dirs().updates(), &f);
    println!("{}", serde_json::json!({"count": f.count, "errors": f.errors.len()}));
    ExitCode::SUCCESS
}

#[cfg(windows)]
fn attach_parent_console_if_needed() {
    use std::ffi::c_void;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    const FILE_TYPE_UNKNOWN: u32 = 0;
    const FILE_TYPE_DISK: u32 = 1;
    const FILE_TYPE_PIPE: u32 = 3;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
        fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
        fn SetStdHandle(n_std_handle: u32, h_handle: *mut c_void) -> i32;
        fn GetFileType(h_file: *mut c_void) -> u32;
    }

    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        let err = GetStdHandle(STD_ERROR_HANDLE);
        let out_type = GetFileType(out);
        let err_type = GetFileType(err);
        let out_redirected = out_type == FILE_TYPE_DISK || out_type == FILE_TYPE_PIPE;
        let err_redirected = err_type == FILE_TYPE_DISK || err_type == FILE_TYPE_PIPE;
        if (out_type == FILE_TYPE_UNKNOWN || err_type == FILE_TYPE_UNKNOWN) && AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            if out_redirected {
                SetStdHandle(STD_OUTPUT_HANDLE, out);
            }
            if err_redirected {
                SetStdHandle(STD_ERROR_HANDLE, err);
            }
        }
    }
}

fn main() -> ExitCode {
    let started = Instant::now();
    runtime::cap_malloc_arenas();
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    {
        if args.iter().any(|a| {
            matches!(
                a.as_str(),
                "--help"
                    | "-h"
                    | "--version"
                    | "--arcade-manifest"
                    | "--status"
                    | "--arcade-invoke"
                    | "--check-updates"
                    | "--install"
                    | "--uninstall"
                    | "--repair"
                    | "--integration-status"
                    | "--quit"
                    | "--restart"
            )
        }) {
            attach_parent_console_if_needed();
        }
    }
    let cmd = match cli::parse(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("arcade-control: {e}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    match cmd {
        Cmd::Help => {
            println!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Cmd::Version => {
            println!("{NAME} {VERSION}");
            ExitCode::SUCCESS
        }
        Cmd::Manifest => {
            println!("{}", link::document().to_json());
            ExitCode::SUCCESS
        }
        Cmd::Status => status(),
        Cmd::Invoke => code(arcade_link::oneshot::serve(&ControlHandler { ui: None, wake: None, status: None, jobs: None })),
        #[cfg(windows)]
        Cmd::Elevated(plan) => code(control_elevate::run::serve_elevated(&plan)),
        #[cfg(not(windows))]
        Cmd::Elevated(_) => {
            eprintln!("arcade-control: --elevated is the Windows elevated side of a job");
            ExitCode::from(2)
        }
        Cmd::CheckUpdates => check_updates(),
        Cmd::History => {
            if let Some(c) = runtime::relaunch_unpacked(ID, VERSION, false) {
                return code(c);
            }
            match arcade_control::history::run() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("arcade-control: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        // Windows and Linux: `--background` (login) starts Control in the tray, holding the shortcuts.
        Cmd::Keeper if resident::SUPPORTED => {
            if let Some(c) = runtime::relaunch_unpacked(ID, VERSION, false) {
                return code(c);
            }
            window(cmd, &args, started)
        }
        Cmd::Keeper => {
            if let Some(c) = runtime::relaunch_unpacked(ID, VERSION, false) {
                return code(c);
            }
            let s = arcade_control::settings();
            match hotkey::keeper(&s.shortcuts) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("arcade-control: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Cmd::Install { .. } | Cmd::Uninstall { .. } | Cmd::Repair | Cmd::IntegrationStatus => code(installer::command(&cmd)),
        Cmd::Quit | Cmd::Restart => {
            if handoff::running() {
                code(i32::from(handoff::send(&args).is_err()))
            } else {
                ExitCode::SUCCESS
            }
        }
        Cmd::Show { .. } | Cmd::Toggle(_) | Cmd::Serve => {
            if let Some(c) = runtime::relaunch_unpacked(ID, VERSION, false) {
                return code(c);
            }
            window(cmd, &args, started)
        }
    }
}

/// Wakes the UI: a repaint when a window is open, the condvar when headless.
struct Waker {
    ctx: Mutex<Option<egui::Context>>,
    flag: Mutex<bool>,
    cv: Condvar,
}

impl Waker {
    fn wake(&self) {
        if let Ok(c) = self.ctx.lock() {
            if let Some(c) = c.as_ref() {
                c.request_repaint();
            }
        }
        if let Ok(mut f) = self.flag.lock() {
            *f = true;
            self.cv.notify_all();
        }
    }

    fn wait(&self, d: Duration) {
        let Ok(mut f) = self.flag.lock() else { return };
        if !*f {
            f = self.cv.wait_timeout(f, d).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0);
        }
        *f = false;
    }
}

/// The hand-off word for "open the full app" (a second start with no arguments); not a CLI flag.
const OPEN_FULL: &str = "--open-full-window";

/// The longest an idle Control without a window sleeps between looks at its queues.
const IDLE_NAP: Duration = Duration::from_secs(30);

/// How long `--serve` waits for a peer's first command before exiting.
const SERVE_IDLE: Duration = Duration::from_secs(20);

/// How long Control stays warm after its window closes, so a burst of use doesn't pay a cold start each time
/// (PLAN-10x PERF-3). The background budget (PERF-1) is unchanged: it exits once this passes with no job running.
/// Keep ready keeps it always. `ARCADE_CONTROL_WARM_SECS` shortens it for tests.
fn warm_grace() -> Duration {
    std::env::var("ARCADE_CONTROL_WARM_SECS").ok().and_then(|v| v.trim().parse::<u64>().ok()).map_or(Duration::from_secs(60), Duration::from_secs)
}

fn window(cmd: Cmd, args: &[String], started: Instant) -> ExitCode {
    runtime::install_crash_reports(NAME, VERSION, runtime::crash_dir(ID));
    // A restarted successor (RT-2) waits for the old instance to let go of the lock first.
    runtime::wait_for_predecessor(Duration::from_secs(15));
    let instance = match handoff::acquire() {
        Ok(Some(l)) => l,
        _ if cmd == Cmd::Serve || cmd == Cmd::Keeper => return ExitCode::SUCCESS, // already running
        _ => {
            // RT-1: the running one takes our command line.
            // No arguments (the Start menu entry, the desktop launcher): the full app, as on a cold start.
            let a = if args.is_empty() { vec![OPEN_FULL.to_string()] } else { args.to_vec() };
            return match handoff::send(&a) {
                Ok(_) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("arcade-control: Couldn't reach the running Arcade Control: {e}");
                    ExitCode::FAILURE
                }
            };
        }
    };
    let waker = Arc::new(Waker { ctx: Mutex::new(None), flag: Mutex::new(false), cv: Condvar::new() });
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let w = waker.clone();
        Arc::new(move || w.wake())
    };
    let dirs = arcade_control::dirs();
    let store = Store::new(control_sources::ScanCx::system(), dirs, wake.clone());
    let link_on = store.settings.link_enabled;
    // In the tray (Windows, Linux) the process stays after its window closes; Quit ends it.
    let keep_ready = store.settings.keep_ready || resident::SUPPORTED;
    let theme = store.settings.theme.clone();
    let (ui_tx, ui_rx) = channel::<UiCmd>();
    resident::start(&store.settings.shortcuts, ui_tx.clone(), wake.clone(), link_on);
    let loc = Locations::discover();
    let ui_status: Arc<Mutex<serde_json::Value>> = Arc::new(Mutex::new(serde_json::json!({"visible": false})));
    // RT-1 hand-off: Control's own channel, on whatever the Link switch says.
    {
        let tx = Mutex::new(ui_tx.clone());
        let wake = wake.clone();
        let status = ui_status.clone();
        let handler: handoff::Handler = Arc::new(move |args: Vec<String>| {
            if args == ["--status"] {
                let mut answer = status.lock().map(|g| g.clone()).unwrap_or_default();
                if let (Some(fields), Some(answer)) = (arcade_control::resident::status(), answer.as_object_mut()) {
                    answer.extend(fields.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.clone())));
                }
                return Ok(answer);
            }
            let c = if args == [OPEN_FULL] { UiCmd::Open } else { link::window_command(&args)? };
            // `--toggle` is what the desktop's shortcut runs (Hyprland, other Wayland desktops, Start menu keys).
            if let UiCmd::Toggle(p) = &c {
                arcade_control::resident::shortcut_fired(*p);
            }
            tx.lock().map_err(|_| "ui".to_string())?.send(c).map_err(|_| "the window closed".to_string())?;
            wake();
            Ok(serde_json::Value::Null)
        });
        if let Err(e) = handoff::serve(&instance, handler) {
            eprintln!("arcade-control: Couldn't listen for a second start: {e}");
        }
    }
    let (queue, job_events) = control_core::jobs::Queue::start(Arc::new(arcade_control::exec::Exec { cx: store.cx.clone() }), wake.clone());
    let jobs: Arc<dyn Fn() -> usize + Send + Sync> = {
        let queue = Mutex::new(queue.clone());
        Arc::new(move || queue.lock().unwrap_or_else(|e| e.into_inner()).busy())
    };
    let handler = Arc::new(ControlHandler { ui: Some(Mutex::new(ui_tx)), wake: Some(wake.clone()), status: Some(ui_status.clone()), jobs: Some(jobs) });
    let link = host::LinkHost::new(loc, handler);
    if let Err(e) = link.set_enabled(link_on) {
        eprintln!("arcade-control: Arcade Link: {e}");
    }
    host::install(link.clone());
    {
        let link = link.clone();
        resident::on_shortcut(move |id| link.publish_shortcut_used(id));
    }
    let emit: Option<arcade_control::ui::Emit> = {
        let link = link.clone();
        Some(Arc::new(move |e: &str, d: serde_json::Value| link.publish_event(e, d)))
    };
    let mut ui = ControlUi::new(store, queue, job_events, ui_rx, emit);
    ui.status = ui_status.clone();
    let serve = cmd == Cmd::Serve || cmd == Cmd::Keeper;
    let login = cmd == Cmd::Keeper;
    let first = match cmd {
        Cmd::Toggle(p) => UiCmd::Toggle(p),
        Cmd::Show { page, query, path } => UiCmd::Show { page, query, path },
        _ => UiCmd::Show { page: None, query: None, path: None },
    };
    // --serve (Link's launch.background): no window until a peer asks for one.
    let mut idle_until = serve.then(|| Instant::now() + SERVE_IDLE);
    if login {
        // Login start: in the tray, no window, no deadline.
        idle_until = None;
    } else if serve {
        if !link.serving() && !resident::active() {
            return ExitCode::SUCCESS;
        }
    } else if args.is_empty() {
        // No arguments: the full app.
        ui.command(UiCmd::Show { page: Some("updates".into()), query: None, path: None });
        ui.go(arcade_control::ui::Page::Installed);
    } else {
        ui.command(first);
    }
    // Tests and screenshots open from a fixture cache only (no rescan, no network).
    let frozen = std::env::var_os("ARCADE_CONTROL_NO_SCAN").is_some();
    if !frozen && ui.store.settings.update_check && ui.store.updates.checked_at == 0 {
        ui.store.check_updates();
    }
    let slot = Rc::new(RefCell::new(Some(ui)));
    let mut opened = started;
    let mut skip_window = serve;
    loop {
        if !skip_window {
            {
                let mut b = slot.borrow_mut();
                let u = b.as_mut().expect("ui");
                u.close = false;
                u.opened_at = Some(opened);
                u.first_paint = None;
                u.textures.clear();
                u.trimmed = false;
                u.placed = false;
                u.raised = false;
                // Open from the cache, refresh behind it.
                if !frozen && u.store.scanning == 0 {
                    u.store.rescan(&[]);
                }
            }
            let shape = slot.borrow().as_ref().map(|u| u.shape).unwrap_or(arcade_control::ui::Shape::Full);
            let size = if shape == arcade_control::ui::Shape::Full { FULL } else { POPUP };
            let mut vp = egui::ViewportBuilder::default()
                .with_app_id(arcade_control::DESKTOP_ID)
                .with_title(arcade_control::ui::title_of(shape))
                .with_inner_size(size)
                .with_decorations(size == FULL)
                .with_resizable(size == FULL);
            if let Ok(icon) = eframe::icon_data::from_png_bytes(installer::icon_png(256)) {
                vp = vp.with_icon(Arc::new(icon));
            }
            let options = eframe::NativeOptions { viewport: vp, run_and_return: true, ..Default::default() };
            let (s2, w2, t2) = (slot.clone(), waker.clone(), theme.clone());
            let r = eframe::run_native(
                NAME,
                options,
                Box::new(move |cc| {
                    arcade_link::design::egui::install_inter(&cc.egui_ctx);
                    arcade_control::theme::apply(&cc.egui_ctx, &t2);
                    if let Ok(mut c) = w2.ctx.lock() {
                        *c = Some(cc.egui_ctx.clone());
                    }
                    runtime::trim();
                    let ui = s2.borrow_mut().take();
                    Ok(Box::new(Window { slot: s2.clone(), ui }))
                }),
            );
            if let Ok(mut c) = waker.ctx.lock() {
                *c = None;
            }
            if let Err(e) = r {
                eprintln!("arcade-control: {e}");
                return ExitCode::FAILURE;
            }
        }
        let shown = !skip_window;
        skip_window = false;
        let mut b = slot.borrow_mut();
        let Some(u) = b.as_mut() else { return ExitCode::SUCCESS };
        if std::env::var_os("ARCADE_CONTROL_TIMING").is_some() {
            if let Some(fp) = u.first_paint {
                eprintln!("arcade-control: first paint {} ms", fp.as_millis());
            }
        }
        let st = u.status_json(false);
        if let Ok(mut g) = u.status.lock() {
            *g = st;
        }
        // Hidden: stop sampling and give memory back (Link W0/W3b) before waiting.
        u.procs.stop();
        runtime::trim();
        if keep_ready {
            runtime::page_out_hidden();
        }
        // On demand: stay warm for a short grace after a window closes, then exit. A peer's --serve start keeps
        // its own 20 s wait until it opens a window.
        if shown && !keep_ready && !u.quit {
            idle_until = Some(Instant::now() + warm_grace());
        }
        // Headless: jobs keep running (decision 14); a hand-off reopens the window.
        let reopen = loop {
            // Quit lets a running job finish first: cutting off a package manager can leave a broken system.
            if u.quit && u.running_jobs() == 0 {
                break false;
            }
            let mut again = false;
            for c in u.pump() {
                if u.command(c) {
                    again = true;
                }
            }
            if again {
                // Opened again while a job held Quit up: they want Control after all.
                u.quit = false;
                break true;
            }
            if u.quit && u.running_jobs() == 0 {
                break false;
            }
            // Restart waits for running jobs (a job is never cut off), then hands over.
            if u.restart && u.running_jobs() == 0 {
                break false;
            }
            if u.running_jobs() == 0 && !keep_ready && idle_until.is_none_or(|d| Instant::now() >= d) {
                break false;
            }
            // Everything that matters here wakes us (hand-offs, Link, jobs, scans), so an idle resident sleeps instead
            // of ticking; the long timeout is only a safety net.
            let nap = match idle_until {
                Some(d) if !keep_ready => d.saturating_duration_since(Instant::now()).min(IDLE_NAP),
                _ => IDLE_NAP,
            };
            waker.wait(nap);
        };
        if !reopen {
            // Let the last job's activity entry and Link event go out.
            let _ = u.pump();
            let restart = u.restart && !u.quit;
            let (was, show) = (u.shape, u.restart_show);
            drop(b);
            if restart {
                // The successor comes back the way this one was: the window it showed, or resident with Keep ready.
                // Hidden without Keep ready, the next shortcut starts a fresh instance: nothing to start now.
                let args: Option<&[&str]> = match was {
                    _ if !show && resident::active() => Some(&["--background"][..]),
                    _ if !show => keep_ready.then_some(&["--serve"][..]),
                    arcade_control::ui::Shape::Popup(arcade_control::cli::Popup::Processes) => Some(&["--toggle", "processes"][..]),
                    arcade_control::ui::Shape::Popup(arcade_control::cli::Popup::Apps) => Some(&["--toggle", "apps"][..]),
                    arcade_control::ui::Shape::Full => Some(&[][..]),
                };
                link.stop();
                drop(instance);
                if let Some(args) = args {
                    if let Err(e) = runtime::spawn_successor(args) {
                        eprintln!("arcade-control: Couldn't restart: {e}");
                    }
                }
                return ExitCode::SUCCESS;
            }
            link.stop();
            return ExitCode::SUCCESS;
        }
        idle_until = None;
        opened = Instant::now();
    }
}
