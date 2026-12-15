//! Control's sounds (Arcade Link SPEC §8.8): one when a job the user started
//! succeeds, and one when a process is ended. Refreshes, scans and failures
//! make no sound; the toast already says what went wrong.

use arcade_link::sound::{AppOverride, Sounds};
use control_core::settings::SoundSetting;
use std::sync::{Arc, Mutex, OnceLock};

/// Control's player, started on the first sound: the sound library (libcanberra on Linux) stays out of
/// the cold start and out of a hidden Keep ready process that never plays anything (SPEC §8 budgets).
#[derive(Clone)]
pub struct Player {
    cell: Arc<OnceLock<Sounds>>,
    app: Arc<Mutex<AppOverride>>,
    start: fn() -> Sounds,
}

impl Player {
    /// The player for Control, through the system's sound output.
    pub fn system(setting: &SoundSetting) -> Player {
        Player::new(setting, || {
            let dirs = crate::dirs();
            let _ = arcade_link::sound::register(crate::ID, crate::NAME, &dirs.data);
            Sounds::start(crate::ID, &arcade_link::Locations::discover())
        })
    }

    pub fn new(setting: &SoundSetting, start: fn() -> Sounds) -> Player {
        Player { cell: Arc::new(OnceLock::new()), app: Arc::new(Mutex::new(app_override(setting))), start }
    }

    /// The started player.
    pub fn get(&self) -> &Sounds {
        self.cell.get_or_init(|| {
            let s = (self.start)();
            s.set_override(*self.app.lock().unwrap_or_else(|e| e.into_inner()));
            s
        })
    }

    pub fn started(&self) -> bool {
        self.cell.get().is_some()
    }

    /// Control's own Sounds setting changed.
    pub fn set(&self, setting: &SoundSetting) {
        let o = app_override(setting);
        *self.app.lock().unwrap_or_else(|e| e.into_inner()) = o;
        if let Some(s) = self.cell.get() {
            s.set_override(o);
        }
    }
}

/// The event (and its variant) for a finished job, from the plan's title.
pub fn job_event(title: &str, ok: bool, cancelled: bool) -> Option<(&'static str, Option<u8>)> {
    if !ok || cancelled {
        return None;
    }
    let t = title.to_ascii_lowercase();
    if t.starts_with("don't start") {
        Some(("control.toggle", Some(0)))
    } else if t.starts_with("start ") && (t.contains(" at login") || t.contains(" at sign-in")) {
        Some(("control.toggle", Some(1)))
    } else if t.starts_with("uninstall") || t.starts_with("remove") {
        Some(("control.uninstall", None))
    } else if t.starts_with("clean") {
        Some(("control.clean", None))
    } else {
        None
    }
}

/// Plays [`job_event`].
pub fn job_finished(player: &Player, title: &str, ok: bool, cancelled: bool) {
    match job_event(title, ok, cancelled) {
        Some((id, Some(n))) => player.get().play_arg(id, n),
        Some((id, None)) => player.get().play(id),
        None => {}
    }
}

/// Plays the sound for ending a process.
pub fn process_ended(player: &Player) {
    player.get().play("control.end");
}

/// Control's own Sounds setting as Link reads it.
pub fn app_override(s: &SoundSetting) -> AppOverride {
    AppOverride { enabled: s.enabled, volume: s.volume.map(|v| v.min(100)), frequent: s.frequent }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_link::sound::testing::Recorder;
    use arcade_link::sound::{Options, OsGates};
    use std::time::{Duration, Instant};

    thread_local! {
        static REC: std::cell::RefCell<Option<(Recorder, String)>> = const { std::cell::RefCell::new(None) };
    }

    fn recorded() -> Sounds {
        REC.with(|r| {
            let (rec, tag) = r.borrow().clone().expect("a recorder for this test");
            let dir = std::env::temp_dir().join(format!("control-sounds-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let options = Options { started: Instant::now() - Duration::from_secs(5), os: OsGates::default, ..Options::default() };
            Sounds::with("arcade.control", &arcade_link::Locations::under(&dir), Box::new(rec), options)
        })
    }

    fn player(tag: &str) -> (Recorder, Player) {
        let rec = Recorder::default();
        REC.with(|r| *r.borrow_mut() = Some((rec.clone(), tag.to_string())));
        (rec, Player::new(&SoundSetting::default(), recorded))
    }

    fn clips(rec: &Recorder) -> Vec<String> {
        rec.events().into_iter().map(|e| e.0).collect()
    }

    #[test]
    fn end_process() {
        let (rec, s) = player("end");
        process_ended(&s);
        s.get().sync();
        assert_eq!(clips(&rec), ["snip"]);
    }

    #[test]
    fn toggle() {
        let (rec, s) = player("toggle");
        job_finished(&s, "Start Discord at login", true, false);
        std::thread::sleep(Duration::from_millis(80));
        job_finished(&s, "Don't start Discord at login", true, false);
        s.get().sync();
        assert_eq!(clips(&rec), ["switch-on", "switch-off"]);
        assert_eq!(job_event("Don't start Steam at sign-in", true, false), Some(("control.toggle", Some(0))));
    }

    #[test]
    fn clean_and_uninstall() {
        assert_eq!(job_event("Clean 3 caches", true, false), Some(("control.clean", None)));
        assert_eq!(job_event("Uninstall Firefox", true, false), Some(("control.uninstall", None)));
        assert_eq!(job_event("Remove 2 apps", true, false), Some(("control.uninstall", None)));
        let (rec, s) = player("uninstall");
        job_finished(&s, "Uninstall Firefox", true, false);
        s.get().sync();
        assert_eq!(clips(&rec), ["success"]);
    }

    #[test]
    fn refresh_is_silent() {
        assert_eq!(job_event("Uninstall Firefox", false, false), None, "failures are told by the toast");
        assert_eq!(job_event("Uninstall Firefox", true, true), None, "a cancel is the user's own choice");
        assert_eq!(job_event("Update 12 packages", true, false), None);
        assert_eq!(job_event("Refresh package lists", true, false), None);
    }

    #[test]
    fn starts_on_the_first_sound_only() {
        let (rec, s) = player("lazy");
        job_finished(&s, "Refresh package lists", true, false);
        s.set(&SoundSetting { enabled: Some(true), volume: Some(40), frequent: None });
        assert!(!s.started(), "a silent job leaves the sound library unloaded");
        process_ended(&s);
        s.get().sync();
        assert!(s.started());
        assert_eq!(clips(&rec), ["snip"]);
        assert!((rec.events()[0].1 - 0.4).abs() < 0.05, "the setting made before the start applies: {:?}", rec.events());
    }

    #[test]
    fn own_setting_maps_to_link() {
        let s = SoundSetting { enabled: Some(false), volume: None, frequent: Some(true) };
        let o = app_override(&s);
        assert_eq!((o.enabled, o.volume, o.frequent), (Some(false), None, Some(true)));
    }
}
