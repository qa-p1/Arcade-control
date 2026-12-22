//! Resident mode (Windows and Linux): after its window closes Control stays in
//! the tray, with no window and no GPU context, and holds its shortcuts. Closing
//! the window never quits; Quit in the tray menu (or `--quit`) does.
//!
//! - Windows: one thread owns the tray icon and the `RegisterHotKey` bindings
//!   and pumps their messages. Settings changes re-register at once.
//! - Linux: a StatusNotifierItem (ksni, no GTK). Shortcuts stay with the
//!   desktop: Hyprland runtime binds or X11 native hotkeys from a thread here,
//!   re-applied when Settings change; other Wayland desktops bind the command.
//! - Tools may host the icon (SPEC §8.3): the Link tray-host watcher hides ours
//!   while Tools shows Control's submenu, and shows it again within a second.
//! - macOS keeps the on-demand model and its keeper (unchanged).

// macOS compiles the shared state but its `imp` is a no-op, so most of it goes unused there.
#![cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use control_core::settings::Shortcuts;

use crate::cli::Popup;
use crate::link::UiCmd;

/// Whether this platform runs Control resident in the tray.
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "linux"));

type Wake = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    tx: Mutex<Sender<UiCmd>>,
    wake: Wake,
    shortcuts: Mutex<Shortcuts>,
    /// Per shortcut id: why it isn't active, for Settings and `--status`.
    problems: Mutex<Vec<(String, String)>>,
    tray: Mutex<&'static str>,
    #[cfg(windows)]
    thread: std::sync::atomic::AtomicU32,
    #[cfg(target_os = "linux")]
    keys: Mutex<Option<std::sync::mpsc::Sender<Shortcuts>>>,
    _watcher: Mutex<Option<arcade_link::trayhost::TrayHostWatcher>>,
}

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Open,
    Apps,
    Processes,
    Settings,
    Restart,
    About,
    Quit,
}

fn run(item: Item) {
    let Some(s) = SHARED.get() else { return };
    let cmd = match item {
        Item::Open => UiCmd::Open,
        Item::Apps => UiCmd::Toggle(Popup::Apps),
        Item::Processes => UiCmd::Toggle(Popup::Processes),
        Item::Settings => UiCmd::Show { page: Some("settings".into()), query: None, path: None },
        Item::About => UiCmd::Show { page: Some("settings".into()), query: None, path: None },
        Item::Restart => UiCmd::Restart,
        Item::Quit => UiCmd::Quit,
    };
    if let Ok(tx) = s.tx.lock() {
        let _ = tx.send(cmd);
    }
    (s.wake)();
}

/// A global shortcut fired.
fn fire(popup: Popup) {
    shortcut_fired(popup);
    run(if popup == Popup::Apps { Item::Apps } else { Item::Processes });
}

type OnShortcut = Box<dyn Fn(&str) + Send + Sync>;
static ON_SHORTCUT: OnceLock<OnShortcut> = OnceLock::new();

/// Called with the shortcut's id ("apps", "processes") each time one fires: Link's `shortcut.used` (LINK-5).
pub fn on_shortcut(f: impl Fn(&str) + Send + Sync + 'static) {
    let _ = ON_SHORTCUT.set(Box::new(f));
}

/// A shortcut fired: one of ours, or the desktop's bind running `--toggle`.
pub fn shortcut_fired(popup: Popup) {
    if let Some(f) = ON_SHORTCUT.get() {
        f(if popup == Popup::Apps { "apps" } else { "processes" });
    }
}

/// Starts the tray and the shortcuts. Call once, from the window process.
pub fn start(shortcuts: &Shortcuts, tx: Sender<UiCmd>, wake: Wake, link_on: bool) {
    if !SUPPORTED || SHARED.get().is_some() {
        return;
    }
    let shared = Arc::new(Shared {
        tx: Mutex::new(tx),
        wake,
        shortcuts: Mutex::new(shortcuts.clone()),
        problems: Mutex::new(Vec::new()),
        tray: Mutex::new("none"),
        #[cfg(windows)]
        thread: std::sync::atomic::AtomicU32::new(0),
        #[cfg(target_os = "linux")]
        keys: Mutex::new(None),
        _watcher: Mutex::new(None),
    });
    let _ = SHARED.set(shared.clone());
    imp::start(&shared);
    let _ = std::thread::Builder::new().name("control-login".into()).spawn(|| crate::timer::ensure_login(&crate::settings()));
    let watcher = arcade_link::trayhost::TrayHostWatcher::start(
        arcade_link::trayhost::WatcherConfig {
            locations: arcade_link::Locations::discover(),
            app: arcade_link::PeerInfo { id: crate::ID.into(), version: crate::VERSION.into() },
            link_enabled: link_on,
            has_tray: true,
        },
        imp::set_tray,
    );
    match watcher {
        Ok(w) => *shared._watcher.lock().unwrap_or_else(|e| e.into_inner()) = Some(w),
        Err(e) => {
            eprintln!("arcade-control: tray host: {e}");
            imp::set_tray(arcade_link::trayhost::TrayState::Own);
        }
    }
}

/// Whether the tray and shortcuts are running in this process.
pub fn active() -> bool {
    SHARED.get().is_some()
}

/// Applies new shortcuts at once (Settings, `app.shortcuts.set`).
pub fn set_shortcuts(shortcuts: &Shortcuts) {
    let Some(s) = SHARED.get() else { return };
    *s.shortcuts.lock().unwrap_or_else(|e| e.into_inner()) = shortcuts.clone();
    imp::reload(s);
}

/// "Connect with other Arcade apps" changed: off never lets Tools hide our icon.
pub fn set_link_enabled(on: bool) {
    let Some(s) = SHARED.get() else { return };
    if let Some(w) = s._watcher.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        w.set_link_enabled(on);
    }
}

/// The chords this process holds now (never conflicts with itself).
pub fn held() -> Vec<String> {
    let Some(s) = SHARED.get() else { return Vec::new() };
    let sc = s.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let problems = s.problems.lock().unwrap_or_else(|e| e.into_inner()).clone();
    [("apps", sc.apps), ("processes", sc.processes)]
        .into_iter()
        .filter(|(id, a)| !a.is_empty() && !problems.iter().any(|(p, _)| p == id))
        .map(|(_, a)| a)
        .collect()
}

/// Why a shortcut isn't working, if it isn't.
pub fn problem(id: &str) -> Option<String> {
    SHARED.get()?.problems.lock().ok()?.iter().find(|(p, _)| p == id).map(|(_, why)| why.clone())
}

/// The resident's part of `--status` (tray and shortcuts), current even while no window draws: the window's part
/// of the answer is refreshed per frame, and a hidden resident draws none.
pub fn status() -> Option<serde_json::Value> {
    let s = SHARED.get()?;
    let sc = s.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Some(serde_json::json!({
        "tray": tray_state(),
        "shortcuts": {
            "apps": {"accelerator": sc.apps, "problem": problem("apps")},
            "processes": {"accelerator": sc.processes, "problem": problem("processes")},
        },
    }))
}

/// `status.tray`: "own", "hosted" or "none".
pub fn tray_state() -> &'static str {
    SHARED.get().map_or("none", |s| *s.tray.lock().unwrap_or_else(|e| e.into_inner()))
}

fn debug(what: impl FnOnce() -> String) {
    if std::env::var_os("ARCADE_CONTROL_DEBUG").is_some() {
        eprintln!("arcade-control: {}", what());
    }
}

fn note_tray(state: arcade_link::trayhost::TrayState) {
    debug(|| format!("tray state {state:?}"));
    if let Some(s) = SHARED.get() {
        *s.tray.lock().unwrap_or_else(|e| e.into_inner()) = match state {
            arcade_link::trayhost::TrayState::Own => "own",
            arcade_link::trayhost::TrayState::Hosted => "hosted",
            arcade_link::trayhost::TrayState::None => "none",
        };
    }
}

fn set_problems(s: &Shared, problems: Vec<(String, String)>) {
    *s.problems.lock().unwrap_or_else(|e| e.into_inner()) = problems;
    (s.wake)();
}

fn icon_rgba(px: u32) -> Option<(Vec<u8>, u32, u32)> {
    let icon = eframe::icon_data::from_png_bytes(crate::installer::icon_png(px)).ok()?;
    Some((icon.rgba, icon.width, icon.height))
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    use arcade_link::trayhost::TrayState;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    use super::{fire, run, set_problems, Item, Shared};
    use crate::cli::Popup;

    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
        private: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostThreadMessageW(thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn RegisterHotKey(hwnd: *mut c_void, id: i32, modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
        fn PeekMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32, remove: u32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    const WM_HOTKEY: u32 = 0x0312;
    const WM_APP_RELOAD: u32 = 0x8000 + 1;
    const WM_APP_TRAY: u32 = 0x8000 + 2;
    const MOD_NOREPEAT: u32 = 0x4000;
    const ID_APPS: i32 = 1;
    const ID_PROCESSES: i32 = 2;

    type Targets = Vec<(tray_icon::menu::MenuId, Item)>;
    static MENU: Mutex<Targets> = Mutex::new(Vec::new());

    pub fn start(shared: &Arc<Shared>) {
        let shared = shared.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("control-resident".into()).spawn(move || {
            // SAFETY: Win32 calls on this thread's own queue.
            unsafe {
                let mut msg = std::mem::zeroed::<Msg>();
                // Make sure the queue exists before anyone posts to it.
                PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, 0);
                shared.thread.store(GetCurrentThreadId(), Ordering::SeqCst);
                let _ = ready_tx.send(());
                register(&shared);
                let mut tray: Option<tray_icon::TrayIcon> = None;
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    match msg.message {
                        WM_HOTKEY if msg.wparam as i32 == ID_APPS => fire(Popup::Apps),
                        WM_HOTKEY if msg.wparam as i32 == ID_PROCESSES => fire(Popup::Processes),
                        WM_APP_RELOAD => {
                            UnregisterHotKey(std::ptr::null_mut(), ID_APPS);
                            UnregisterHotKey(std::ptr::null_mut(), ID_PROCESSES);
                            register(&shared);
                        }
                        WM_APP_TRAY => {
                            let state = match msg.wparam {
                                0 => TrayState::Own,
                                1 => TrayState::Hosted,
                                _ => TrayState::None,
                            };
                            apply_tray(&mut tray, state);
                        }
                        _ => {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
                UnregisterHotKey(std::ptr::null_mut(), ID_APPS);
                UnregisterHotKey(std::ptr::null_mut(), ID_PROCESSES);
                drop(tray);
            }
        });
        if spawned.is_ok() {
            let _ = ready_rx.recv_timeout(std::time::Duration::from_secs(2));
        }
    }

    fn register(shared: &Shared) {
        let sc = shared.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut problems = Vec::new();
        for (id, num, accel) in [("apps", ID_APPS, &sc.apps), ("processes", ID_PROCESSES, &sc.processes)] {
            if accel.trim().is_empty() {
                continue;
            }
            let Some((mods, vk)) = arcade_link::hotkeys::windows_native(accel) else {
                problems.push((id.to_string(), format!("{accel} can't be a Windows shortcut. Choose another.")));
                continue;
            };
            // SAFETY: thread-bound hotkey, delivered as WM_HOTKEY to this thread's queue.
            if unsafe { RegisterHotKey(std::ptr::null_mut(), num, mods | MOD_NOREPEAT, vk) } == 0 {
                let shown = arcade_link::accelerator::display(accel, arcade_link::accelerator::Platform::Windows).unwrap_or_else(|_| accel.clone());
                problems.push((id.to_string(), format!("{shown} isn't working: another program or Windows already uses it. Choose another.")));
            }
        }
        set_problems(shared, problems);
    }

    pub fn reload(shared: &Shared) {
        let thread = shared.thread.load(Ordering::SeqCst);
        if thread != 0 {
            // SAFETY: posting to the resident thread's queue.
            unsafe {
                PostThreadMessageW(thread, WM_APP_RELOAD, 0, 0);
            }
        }
    }

    pub fn set_tray(state: TrayState) {
        let Some(shared) = super::SHARED.get() else { return };
        let thread = shared.thread.load(Ordering::SeqCst);
        super::debug(|| format!("tray host says {state:?} (resident thread {thread})"));
        let code = match state {
            TrayState::Own => 0,
            TrayState::Hosted => 1,
            TrayState::None => 2,
        };
        if thread != 0 {
            // SAFETY: posting to the resident thread's queue.
            unsafe {
                PostThreadMessageW(thread, WM_APP_TRAY, code, 0);
            }
        }
    }

    fn build() -> Result<tray_icon::TrayIcon, String> {
        let open = MenuItem::new("Open Arcade Control", true, None);
        let apps = MenuItem::new("Apps", true, None);
        let processes = MenuItem::new("Running apps", true, None);
        let settings = MenuItem::new("Settings", true, None);
        let restart = MenuItem::new("Restart Arcade Control", true, None);
        let about = MenuItem::new("About Arcade Control", true, None);
        let troubleshooting = Submenu::with_items("Troubleshooting", true, &[&restart, &about]).map_err(|e| e.to_string())?;
        let quit = MenuItem::new("Quit Arcade Control", true, None);
        let menu = Menu::new();
        menu.append_items(&[&open, &apps, &processes, &settings, &troubleshooting, &PredefinedMenuItem::separator(), &quit]).map_err(|e| e.to_string())?;
        *MENU.lock().unwrap_or_else(|e| e.into_inner()) = vec![
            (open.id().clone(), Item::Open),
            (apps.id().clone(), Item::Apps),
            (processes.id().clone(), Item::Processes),
            (settings.id().clone(), Item::Settings),
            (restart.id().clone(), Item::Restart),
            (about.id().clone(), Item::About),
            (quit.id().clone(), Item::Quit),
        ];
        static HANDLERS: std::sync::Once = std::sync::Once::new();
        HANDLERS.call_once(|| {
            MenuEvent::set_event_handler(Some(|e: MenuEvent| {
                let item = MENU.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(id, _)| *id == e.id).map(|(_, it)| *it);
                if let Some(item) = item {
                    run(item);
                }
            }));
            TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    run(Item::Open);
                }
            }));
        });
        let (rgba, w, h) = super::icon_rgba(32).ok_or("no icon")?;
        let icon = Icon::from_rgba(rgba, w, h).map_err(|e| e.to_string())?;
        TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Arcade Control: apps, processes and storage")
            .with_icon(icon)
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| e.to_string())
    }

    fn apply_tray(tray: &mut Option<tray_icon::TrayIcon>, state: TrayState) {
        if state == TrayState::Own && tray.is_none() {
            match build() {
                Ok(t) => *tray = Some(t),
                Err(e) => {
                    eprintln!("arcade-control: tray: {e}");
                    super::note_tray(TrayState::None);
                    return;
                }
            }
        }
        if let Some(t) = tray.as_ref() {
            let _ = t.set_visible(state == TrayState::Own);
        }
        // Hosted needs no icon of ours; Own without one means it couldn't be built.
        super::note_tray(if state == TrayState::Own && tray.is_none() { TrayState::None } else { state });
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::{Arc, Mutex};

    use arcade_link::trayhost::TrayState;
    use control_core::settings::Shortcuts;
    use ksni::blocking::TrayMethods;

    use super::{fire, run, set_problems, Item, Shared};
    use crate::cli::Popup;
    use crate::hotkey::{self, Mode};

    struct ControlTray {
        icon: Vec<ksni::Icon>,
    }

    impl ksni::Tray for ControlTray {
        fn id(&self) -> String {
            crate::DESKTOP_ID.into()
        }
        fn title(&self) -> String {
            crate::NAME.into()
        }
        fn category(&self) -> ksni::Category {
            ksni::Category::ApplicationStatus
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip { title: crate::NAME.into(), description: "Apps, processes and storage".into(), ..Default::default() }
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            run(Item::Open);
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::StandardItem;
            let item = |label: &str, it: Item| -> ksni::MenuItem<Self> {
                StandardItem { label: label.into(), activate: Box::new(move |_: &mut Self| run(it)), ..Default::default() }.into()
            };
            vec![
                item("Open Arcade Control", Item::Open),
                item("Apps", Item::Apps),
                item("Running apps", Item::Processes),
                item("Settings", Item::Settings),
                ksni::menu::SubMenu {
                    label: "Troubleshooting".into(),
                    submenu: vec![item("Restart Arcade Control", Item::Restart), item("About Arcade Control", Item::About)],
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                item("Quit Arcade Control", Item::Quit),
            ]
        }
    }

    fn icon(px: u32) -> Option<ksni::Icon> {
        let (rgba, w, h) = super::icon_rgba(px)?;
        let mut data = Vec::with_capacity(rgba.len());
        for p in rgba.chunks_exact(4) {
            data.extend_from_slice(&[p[3], p[0], p[1], p[2]]);
        }
        Some(ksni::Icon { width: w as i32, height: h as i32, data })
    }

    static HANDLE: Mutex<Option<ksni::blocking::Handle<ControlTray>>> = Mutex::new(None);

    pub fn set_tray(state: TrayState) {
        let mut handle = HANDLE.lock().unwrap_or_else(|e| e.into_inner());
        if state == TrayState::Own {
            if !matches!(&*handle, Some(h) if !h.is_closed()) {
                let tray = ControlTray { icon: [22, 32, 64].into_iter().filter_map(icon).collect() };
                match tray.assume_sni_available(true).spawn() {
                    Ok(h) => *handle = Some(h),
                    Err(e) => {
                        eprintln!("arcade-control: tray: {e}");
                        super::note_tray(TrayState::None);
                        return;
                    }
                }
            }
        } else if let Some(h) = handle.take() {
            h.shutdown().wait();
        }
        super::note_tray(state);
    }

    pub fn start(shared: &Arc<Shared>) {
        let (tx, rx) = channel::<Shortcuts>();
        *shared.keys.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        let initial = shared.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let shared = shared.clone();
        let _ = std::thread::Builder::new().name("control-shortcuts".into()).spawn(move || match hotkey::mode() {
            Mode::Hyprland => hyprland(&shared, initial, rx),
            Mode::Native => native(&shared, initial, rx),
            _ => {}
        });
    }

    pub fn reload(shared: &Shared) {
        let sc = shared.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(tx) = shared.keys.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(sc);
        }
    }

    /// Runtime binds that run `arcade-control --toggle …` (handed to this process), re-applied after a Hyprland
    /// config reload and on every Settings change. Nothing is written to the user's config.
    fn hyprland(shared: &Shared, mut sc: Shortcuts, rx: Receiver<Shortcuts>) {
        // One channel for both reasons to re-apply, so this thread sleeps until there is one (no timer wake-ups).
        let (tx, events) = channel::<Option<Shortcuts>>();
        let reloaded = tx.clone();
        hotkey::hyprland::on_config_reloaded(move || {
            let _ = reloaded.send(None);
        });
        let _ = std::thread::Builder::new().name("control-shortcuts-in".into()).spawn(move || {
            for next in rx {
                if tx.send(Some(next)).is_err() {
                    break;
                }
            }
        });
        let mut bound: Vec<hotkey::hyprland::Binding> = Vec::new();
        let apply = |sc: &Shortcuts, bound: &mut Vec<hotkey::hyprland::Binding>| {
            for b in bound.drain(..) {
                b.remove();
            }
            let _ = hotkey::hyprland::popup_rule();
            let mut problems = Vec::new();
            for (id, accel) in [("apps", &sc.apps), ("processes", &sc.processes)] {
                if accel.is_empty() {
                    continue;
                }
                match hotkey::hyprland::bind(accel, &hotkey::command(id)) {
                    Ok(b) => bound.push(b),
                    Err(e) => problems.push((id.to_string(), e)),
                }
            }
            set_problems(shared, problems);
        };
        apply(&sc, &mut bound);
        while let Ok(first) = events.recv() {
            // A burst (Hyprland reloads several times while a config is saved) re-applies once.
            if let Some(next) = std::iter::once(first).chain(events.try_iter()).flatten().last() {
                sc = next;
            }
            apply(&sc, &mut bound);
        }
    }

    /// X11: native hotkeys on this thread; a press goes straight to the window process.
    fn native(shared: &Shared, mut sc: Shortcuts, rx: Receiver<Shortcuts>) {
        use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
        let Ok(manager) = GlobalHotKeyManager::new() else { return };
        let ids: Arc<Mutex<(u32, u32)>> = Arc::new(Mutex::new((0, 0)));
        {
            let ids = ids.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                if e.state == HotKeyState::Pressed {
                    let (apps, procs) = *ids.lock().unwrap_or_else(|e| e.into_inner());
                    if e.id == apps {
                        fire(Popup::Apps);
                    } else if e.id == procs {
                        fire(Popup::Processes);
                    }
                }
            }));
        }
        let mut current: Vec<global_hotkey::hotkey::HotKey> = Vec::new();
        loop {
            let _ = manager.unregister_all(&current);
            current.clear();
            let mut problems = Vec::new();
            let mut pair = (0, 0);
            for (id, accel) in [("apps", &sc.apps), ("processes", &sc.processes)] {
                if accel.is_empty() {
                    continue;
                }
                match hotkey::native_parse(accel) {
                    Ok(hk) => match manager.register(hk) {
                        Ok(()) => {
                            if id == "apps" {
                                pair.0 = hk.id();
                            } else {
                                pair.1 = hk.id();
                            }
                            current.push(hk);
                        }
                        Err(_) => problems.push((id.to_string(), format!("{accel} is already used by another program. Choose another."))),
                    },
                    Err(e) => problems.push((id.to_string(), e)),
                }
            }
            *ids.lock().unwrap_or_else(|e| e.into_inner()) = pair;
            set_problems(shared, problems);
            match rx.recv() {
                Ok(next) => sc = next,
                Err(_) => break,
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::Shared;
    pub fn start(_: &std::sync::Arc<Shared>) {}
    pub fn reload(_: &Shared) {}
    pub fn set_tray(_: arcade_link::trayhost::TrayState) {}
}
