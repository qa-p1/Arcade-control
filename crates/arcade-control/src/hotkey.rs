//! Global shortcuts for an on-demand app (DECISIONS "Decided by Claude"):
//! - Hyprland: runtime binds that run `arcade-control --toggle …` (never
//!   written to config), re-applied on config reload by the small keeper.
//! - X11 and macOS: the keeper holds native hotkeys (global-hotkey) and starts
//!   Control on a press; it has no window and no GPU context.
//! - Windows (1.1.0): Control stays in the tray and holds the hotkeys itself
//!   (`RegisterHotKey`, [`crate::resident`]); it starts at login. Start-menu
//!   shortcut hotkeys are cleared, since Explorer only honoured them while the
//!   installer's shortcuts existed and would hold the same chord.
//! - Other Wayland desktops: the user binds the command (shown in Settings).

use control_core::settings::Shortcuts;

/// The command a shortcut runs.
pub fn command(popup: &str) -> String {
    let exe = arcade_link::manifest::current_executable();
    format!("{} --toggle {popup}", shell_quote(&exe))
}

pub fn shell_quote(s: &str) -> String {
    if s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+".contains(&b)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Hyprland,
    /// X11 or macOS: the keeper holds native hotkeys.
    Native,
    /// Windows: the resident process holds native hotkeys.
    StartMenu,
    /// Bind the commands in the desktop's settings.
    Manual,
}

pub fn mode() -> Mode {
    if cfg!(windows) {
        return Mode::StartMenu;
    }
    if cfg!(target_os = "macos") {
        return Mode::Native;
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        Mode::Hyprland
    } else if std::env::var("XDG_SESSION_TYPE").map(|s| s == "x11").unwrap_or(false)
        || (std::env::var_os("DISPLAY").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none())
    {
        Mode::Native
    } else {
        Mode::Manual
    }
}

/// What Settings shows for the current desktop.
pub fn describe(s: &Shortcuts) -> String {
    let windows = matches!(mode(), Mode::StartMenu);
    let shown = |a: &str| {
        if windows {
            arcade_link::accelerator::display(a, arcade_link::accelerator::Platform::Windows).unwrap_or_else(|_| a.to_string())
        } else {
            a.to_string()
        }
    };
    // An empty shortcut (cleared, or taken by another app) is left out of the sentence.
    let set: Vec<String> = [&s.apps, &s.processes].into_iter().filter(|a| !a.trim().is_empty()).map(|a| shown(a)).collect();
    let (keys, verb) = match set.as_slice() {
        [] => return "No shortcuts are set. Record one above to open Control from anywhere.".into(),
        [one] => (one.clone(), "works"),
        [a, b] => (format!("{a} and {b}"), "work"),
        _ => unreachable!("two shortcuts at most"),
    };
    match mode() {
        Mode::Hyprland => {
            let are = if verb == "works" { "is" } else { "are" };
            format!("{keys} {are} bound in Hyprland while you're signed in (nothing is written to your config).")
        }
        Mode::Native => format!("{keys} {verb} everywhere."),
        Mode::StartMenu => format!("{keys} {verb} everywhere while Arcade Control is in the tray. Closing the window keeps it there."),
        Mode::Manual => format!("Bind these in your desktop's keyboard settings:\n{}\n{}", command("apps"), command("processes")),
    }
}

/// The conflict the recorder shows for `shortcut` as Control's `id` shortcut ("apps" or "processes"): Control's other
/// shortcut, another Arcade app, a known system shortcut, a chord another program holds (Windows), or a Hyprland bind.
pub fn conflict(id: &str, shortcut: &str, current: &Shortcuts) -> Option<arcade_link::hotkeys::Conflict> {
    let other = if id == "apps" { &current.processes } else { &current.apps };
    if !other.is_empty() && arcade_link::accelerator::conflicts(other, shortcut).unwrap_or(false) {
        let what = if id == "apps" { "the processes popup" } else { "the apps popup" };
        return Some(arcade_link::hotkeys::Conflict {
            kind: arcade_link::hotkeys::ConflictKind::Held,
            message: format!("Arcade Control already uses this for {what}."),
        });
    }
    #[cfg(target_os = "linux")]
    if matches!(mode(), Mode::Hyprland) {
        if let Some(found) = hyprland::desktop_bindings().ok().and_then(|b| b.conflict(shortcut)) {
            return Some(arcade_link::hotkeys::Conflict::other(format!("Hyprland already binds this ({found}).")));
        }
    }
    let registry = crate::settings().link_enabled.then(|| arcade_link::Registry::load(&arcade_link::Locations::discover()));
    let held = crate::resident::held();
    let own: Vec<&str> = held.iter().map(String::as_str).collect();
    arcade_link::hotkeys::check(registry.as_ref(), crate::ID, shortcut, &own)
}

#[cfg(not(windows))]
pub fn native_parse(s: &str) -> Result<global_hotkey::hotkey::HotKey, String> {
    native::parse(s)
}

/// Hyprland before Lua configs (< 0.55): float, size and centre the window that
/// just mapped (runtime dispatches only; nothing is written to the config, SPEC §5).
/// With Lua configs the keeper's runtime window rule does it ([`hyprland::popup_rule`]).
pub fn place(width: f32, height: f32) {
    #[cfg(target_os = "linux")]
    if matches!(mode(), Mode::Hyprland) && !hyprland::lua() {
        let pid = std::process::id();
        let batch = format!("dispatch setfloating pid:{pid}; dispatch resizewindowpixel exact {width:.0} {height:.0},pid:{pid}; dispatch centerwindow");
        let _ = arcade_link::process::command("hyprctl").args(["--batch", &batch]).output();
    }
    let _ = (width, height);
}

/// The keeper: holds the shortcuts and exits only with the session.
pub fn keeper(s: &Shortcuts) -> Result<(), String> {
    #[cfg(windows)]
    let _ = s;
    match mode() {
        #[cfg(target_os = "linux")]
        Mode::Hyprland => {
            let apply = {
                let s = s.clone();
                move || {
                    let _ = hyprland::popup_rule();
                    let _ = hyprland::bind(&s.apps, &command("apps"));
                    let _ = hyprland::bind(&s.processes, &command("processes"));
                }
            };
            apply();
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            hyprland::on_config_reloaded(move || {
                apply();
                let _ = tx.send(());
            });
            // The watcher thread ends when Hyprland does; so does the keeper.
            while rx.recv().is_ok() {}
            Ok(())
        }
        #[cfg(not(windows))]
        Mode::Native => native::run(s),
        Mode::StartMenu => Ok(()),
        _ => Err("This desktop needs the shortcut bound in its own settings.".into()),
    }
}

/// Windows: clears any hotkey an earlier version put on the Start-menu shortcuts (`--toggle apps`, `--toggle
/// processes`). Explorer would hold those chords, so the resident process couldn't register them.
pub fn set_start_menu() -> Result<(), String> {
    let lnk = |name: &str| {
        format!(
            "$p=Join-Path ([Environment]::GetFolderPath('Programs')) 'Arcade Control\\{name}.lnk';if(Test-Path $p){{$s=(New-Object -ComObject WScript.Shell).CreateShortcut($p);if($s.Hotkey -and $s.Hotkey -ne ''){{$s.Hotkey='';$s.Save()}}}}"
        )
    };
    let script = format!("{};{}", lnk("Arcade Control Apps"), lnk("Arcade Control Processes"));
    let o = arcade_link::process::command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

#[cfg(not(windows))]
mod native {
    use std::str::FromStr;

    use control_core::settings::Shortcuts;
    use global_hotkey::hotkey::HotKey;
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

    pub fn parse(s: &str) -> Result<HotKey, String> {
        let norm: Vec<String> = s
            .split('+')
            .map(|t| match t.trim().to_ascii_lowercase().as_str() {
                "win" | "meta" | "super" | "cmd" | "command" => "Super".to_string(),
                "control" | "ctrl" | "⌃" => "Ctrl".into(),
                "option" | "alt" | "⌥" => "Alt".into(),
                "shift" | "⇧" => "Shift".into(),
                k => k.to_ascii_uppercase(),
            })
            .collect();
        HotKey::from_str(&norm.join("+")).map_err(|e| format!("{s}: {e}"))
    }

    fn launch(popup: &str) {
        let exe = std::env::current_exe().unwrap_or_default();
        let mut c = arcade_link::process::command(exe);
        c.args(["--toggle", popup]);
        let _ = arcade_link::runtime::spawn_reaped(&mut c);
    }

    pub fn run(s: &Shortcuts) -> Result<(), String> {
        let apps = parse(&s.apps)?;
        let procs = parse(&s.processes)?;
        let handle = move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                if e.id == apps.id() {
                    launch("apps");
                } else if e.id == procs.id() {
                    launch("processes");
                }
            }
        };
        #[cfg(target_os = "macos")]
        {
            // Carbon hotkeys need the main run loop: a windowless winit loop.
            use winit::event_loop::{ControlFlow, EventLoop};
            let el = EventLoop::new().map_err(|e| e.to_string())?;
            let m = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
            m.register_all(&[apps, procs]).map_err(|e| e.to_string())?;
            GlobalHotKeyEvent::set_event_handler(Some(handle));
            el.set_control_flow(ControlFlow::Wait);
            struct Idle;
            impl winit::application::ApplicationHandler for Idle {
                fn resumed(&mut self, _: &winit::event_loop::ActiveEventLoop) {}
                fn window_event(&mut self, _: &winit::event_loop::ActiveEventLoop, _: winit::window::WindowId, _: winit::event::WindowEvent) {}
            }
            let _keep = m;
            el.run_app(&mut Idle).map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let m = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
            m.register_all(&[apps, procs]).map_err(|e| e.to_string())?;
            let rx = GlobalHotKeyEvent::receiver();
            while let Ok(e) = rx.recv() {
                handle(e);
            }
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn parses_defaults() {
            for s in ["Super+U", "Shift+Super+U", "Ctrl+Alt+U", "Ctrl+Alt+P"] {
                assert!(super::parse(s).is_ok(), "{s}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub mod hyprland {
    use std::sync::OnceLock;

    use global_hotkey::hotkey::{Code, Modifiers};

    /// A snapshot read on the Settings worker, never while recording a key.
    #[derive(Clone, Debug, Default)]
    pub struct DesktopBindings(Vec<(u32, String, String)>);

    impl DesktopBindings {
        pub fn conflict(&self, shortcut: &str) -> Option<String> {
            let (mods, key) = combo(shortcut).ok()?;
            let mask: u32 = mods
                .iter()
                .map(|name| match *name {
                    "SHIFT" => 1,
                    "CTRL" => 4,
                    "ALT" => 8,
                    "SUPER" => 64,
                    _ => 0,
                })
                .sum();
            self.0.iter().find(|(modmask, bound, _)| *modmask == mask && bound.eq_ignore_ascii_case(&key)).map(|(_, _, action)| action.clone())
        }
    }

    /// How the keeper's Lua binds describe themselves, so `hyprctl binds` and the conflict check can tell them apart.
    const OWN_DESCRIPTION: &str = "Arcade Control:";

    fn parse_bindings(bytes: &[u8], own_exe: &str) -> Result<DesktopBindings, String> {
        let bindings: Vec<serde_json::Value> = serde_json::from_slice(bytes).map_err(|_| "Hyprland returned an unreadable shortcut list".to_string())?;
        let mut result = Vec::new();
        for binding in bindings {
            let (Some(mask), Some(key)) = (binding["modmask"].as_u64(), binding["key"].as_str()) else { continue };
            let dispatcher = binding["dispatcher"].as_str().unwrap_or("action");
            let argument = binding["arg"].as_str().unwrap_or_default();
            let described = binding["description"].as_str().filter(|s| !s.is_empty());
            // Our own binds: Lua binds by their description (Hyprland lists them as `__lua` with a reference
            // number), `exec` binds by the command.
            if described.is_some_and(|d| d.starts_with(OWN_DESCRIPTION))
                || (dispatcher == "exec" && argument.starts_with(own_exe) && argument.contains(" --toggle "))
            {
                continue;
            }
            let description = described.map(str::to_string).unwrap_or_else(|| format!("{dispatcher} {argument}").trim().to_string());
            result.push((mask as u32, key.to_string(), format!("Hyprland: {description}")));
        }
        Ok(DesktopBindings(result))
    }

    pub fn desktop_bindings() -> Result<DesktopBindings, String> {
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
            return Ok(DesktopBindings::default());
        }
        let out = arcade_link::process::command("hyprctl")
            .args(["-j", "binds"])
            .output()
            .map_err(|_| "Couldn't check Hyprland shortcuts. Check that hyprctl is installed, then try again.".to_string())?;
        if !out.status.success() {
            return Err("Couldn't check Hyprland shortcuts. Check that Hyprland is running, then try again.".into());
        }
        parse_bindings(&out.stdout, &super::shell_quote(&arcade_link::manifest::current_executable()))
            .map_err(|_| "Couldn't read Hyprland shortcuts. Try again after reloading Hyprland.".into())
    }

    fn hyprctl(args: &[&str]) -> Result<(), String> {
        let out = arcade_link::process::command("hyprctl").args(args).output().map_err(|e| format!("hyprctl: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && text == "ok" {
            Ok(())
        } else {
            Err(format!("hyprctl {}: {text}", args.first().copied().unwrap_or_default()))
        }
    }

    /// Lua configs (0.55+): a runtime rule floats, sizes and centres the popups, matched by their
    /// title ([`crate::ui::title_of`]); the full app is left to the user's own rules.
    pub fn popup_rule() -> Result<(), String> {
        if !lua() {
            return Ok(());
        }
        let class = lua_string("^(dev\\.arcade\\.Control)$");
        let title = lua_string("^(Arcade Control · .+)$");
        hyprctl(&["eval", &format!("hl.window_rule({{ match = {{ class = {class}, title = {title} }}, float = true, size = \"880 540\", center = true }})")])
    }

    pub fn lua() -> bool {
        static LUA: OnceLock<bool> = OnceLock::new();
        *LUA.get_or_init(|| hyprctl(&["eval", "return hl ~= nil"]).is_ok())
    }

    fn lua_string(s: &str) -> String {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
    }

    /// Single-quotes `s` for `sh`, which runs Hyprland's exec commands.
    pub fn shell_quote(s: &str) -> String {
        format!("'{}'", s.replace('\'', "'\\''"))
    }

    /// The X keysym name Hyprland binds by.
    fn keysym(code: Code) -> Option<String> {
        let name = format!("{code:?}");
        if let Some(k) = name.strip_prefix("Key").or_else(|| name.strip_prefix("Digit")) {
            return Some(k.to_string());
        }
        if name.len() > 1 && name.starts_with('F') && name[1..].parse::<u8>().is_ok() {
            return Some(name);
        }
        let s = match code {
            Code::Space => "space",
            Code::Enter => "Return",
            Code::Escape => "Escape",
            Code::Tab => "Tab",
            Code::Backspace => "BackSpace",
            Code::Delete => "Delete",
            Code::Insert => "Insert",
            Code::Home => "Home",
            Code::End => "End",
            Code::PageUp => "Prior",
            Code::PageDown => "Next",
            Code::ArrowLeft => "Left",
            Code::ArrowRight => "Right",
            Code::ArrowUp => "Up",
            Code::ArrowDown => "Down",
            Code::Minus => "minus",
            Code::Equal => "equal",
            Code::BracketLeft => "bracketleft",
            Code::BracketRight => "bracketright",
            Code::Backslash => "backslash",
            Code::Semicolon => "semicolon",
            Code::Quote => "apostrophe",
            Code::Backquote => "grave",
            Code::Comma => "comma",
            Code::Period => "period",
            Code::Slash => "slash",
            _ => return None,
        };
        Some(s.to_string())
    }

    fn combo(shortcut: &str) -> Result<(Vec<&'static str>, String), String> {
        let hk = super::native::parse(shortcut)?;
        let mut mods = Vec::new();
        for (m, name) in [(Modifiers::SUPER, "SUPER"), (Modifiers::CONTROL, "CTRL"), (Modifiers::ALT, "ALT"), (Modifiers::SHIFT, "SHIFT")] {
            if hk.mods.contains(m) {
                mods.push(name);
            }
        }
        let key = keysym(hk.key).ok_or_else(|| format!("{shortcut} can't be bound in Hyprland; choose another key"))?;
        Ok((mods, key))
    }

    /// A key binding Find added to the running compositor.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Binding {
        mods: Vec<&'static str>,
        key: String,
    }

    impl Binding {
        fn lua_keys(&self) -> String {
            let mut parts: Vec<&str> = self.mods.clone();
            parts.push(&self.key);
            lua_string(&parts.join(" + "))
        }

        fn legacy_keys(&self) -> String {
            format!("{}, {}", self.mods.join(" "), self.key)
        }

        pub fn remove(&self) {
            let _ = if lua() { hyprctl(&["eval", &format!("hl.unbind({})", self.lua_keys())]) } else { hyprctl(&["keyword", "unbind", &self.legacy_keys()]) };
        }
    }

    /// Binds `shortcut` to run the shell command `command`.
    pub fn bind(shortcut: &str, command: &str) -> Result<Binding, String> {
        let (mods, key) = combo(shortcut)?;
        let b = Binding { mods, key };
        // Drop an earlier copy (a restart, or a reload race) before binding.
        b.remove();
        if lua() {
            let description = lua_string(&format!("{OWN_DESCRIPTION} {command}"));
            hyprctl(&["eval", &format!("hl.bind({}, hl.dsp.exec_cmd({}), {{ description = {description} }})", b.lua_keys(), lua_string(command))])?;
        } else {
            hyprctl(&["keyword", "bind", &format!("{}, exec, {command}", b.legacy_keys())])?;
        }
        Ok(b)
    }

    /// The manual line for `hyprland.conf` (documented, never written).
    pub fn config_line(shortcut: &str, command: &str) -> Option<String> {
        let (mods, key) = combo(shortcut).ok()?;
        Some(format!("bind = {}, {key}, exec, {command}", mods.join(" ")))
    }

    #[cfg(unix)]
    fn socket_dir() -> Option<std::path::PathBuf> {
        use std::path::PathBuf;
        let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("hypr").join(&sig));
        runtime.filter(|d| d.exists()).or_else(|| Some(PathBuf::from("/tmp/hypr").join(sig)))
    }

    /// Calls `f` on a background thread whenever Hyprland reloads its config.
    pub fn on_config_reloaded(f: impl Fn() + Send + 'static) {
        #[cfg(unix)]
        {
            use std::io::{BufRead, BufReader};
            use std::os::unix::net::UnixStream;
            let Some(dir) = socket_dir() else { return };
            let _ = std::thread::Builder::new().name("control-hyprland".into()).spawn(move || {
                let Ok(stream) = UnixStream::connect(dir.join(".socket2.sock")) else { return };
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if line.starts_with("configreloaded>>") {
                        f();
                    }
                }
            });
        }
        #[cfg(not(unix))]
        let _ = f;
    }

    #[cfg(test)]
    mod tests {
        /// The shape `hyprctl -j binds` prints (Hyprland 5c9377c, src/debug/HyprCtl.cpp `bindsRequest`): a Lua
        /// bind is `__lua` with a reference number, so only its description says whose it is.
        fn bind(modmask: u32, key: &str, dispatcher: &str, arg: &str, description: &str) -> String {
            format!(
                r#"{{"locked": false, "mouse": false, "release": false, "repeat": false, "longPress": false, "non_consuming": false, "auto_consuming": false, "has_description": {}, "modmask": {modmask}, "submap": "", "submap_universal": "false", "key": "{key}", "keycode": 0, "catch_all": false, "description": "{description}", "allow_input_capture": false, "dispatcher": "{dispatcher}", "arg": "{arg}"}}"#,
                !description.is_empty()
            )
        }

        #[test]
        fn own_binds_are_not_conflicts() {
            let exe = "/home/u/Applications/Arcade-Control.AppImage";
            let json = format!(
                "[{},{},{},{}]",
                bind(64, "U", "__lua", "12", &format!("{} {exe} --toggle apps", super::OWN_DESCRIPTION)),
                bind(12, "P", "exec", &format!("{exe} --toggle processes"), ""),
                bind(64, "Q", "__lua", "3", ""),
                bind(64, "Return", "exec", "kitty", "Terminal"),
            );
            let b = super::parse_bindings(json.as_bytes(), exe).unwrap();
            assert_eq!(b.conflict("Super+U"), None);
            assert_eq!(b.conflict("Ctrl+Alt+P"), None);
            assert_eq!(b.conflict("Super+Q").as_deref(), Some("Hyprland: __lua 3"));
            assert_eq!(b.conflict("Super+Enter").as_deref(), Some("Hyprland: Terminal"));
        }
    }
}
