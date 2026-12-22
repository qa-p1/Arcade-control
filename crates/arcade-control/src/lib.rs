//! Arcade Control: the binary's pieces (CLI, Link, jobs, hotkeys, UI).

pub mod cli;
pub mod exec;
pub mod handoff;
pub mod history;
pub mod host;
pub mod hotkey;
pub mod icons;
pub mod installer;
pub mod link;
pub mod motion;
pub mod resident;
pub mod sounds;
pub mod store;
pub mod theme;
pub mod timer;
pub mod ui;

pub use control_core::{APP_ID as ID, DESKTOP_ID, NAME};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Control's folders under `arcade/control` (FS-1).
pub fn dirs() -> control_core::files::Dirs {
    let d = arcade_link::paths::app_dirs(ID);
    control_core::files::Dirs { config: d.config, cache: d.cache, data: d.data }
}

/// Settings for this run (`control_core::files::settings_for`: macOS pins its shortcut family on first start).
pub fn settings() -> control_core::settings::Settings {
    control_core::files::settings_for(&dirs(), control_core::settings::current_os())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
