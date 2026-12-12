//! The suite's motion spec v2 for Control's window: content enters in 160 ms with ease-out
//! cubic-bezier(0.23, 1, 0.32, 1), from scale 0.97 and opacity 0 to 1, when the popup opens and when Ctrl+Enter grows
//! it into the full app (or shrinks it back). It is purely visual on top of a frame that is already drawn and accepts
//! keys: nothing waits for it. Keyboard changes (selection, typing) are never animated.
//!
//! Reduced motion turns it off: the OS setting where it can be read (Windows' client-area animation, GNOME's
//! enable-animations, macOS' Reduce motion) and Hyprland's animations switch. On Hyprland the compositor already
//! animates a window opening, so Control doesn't stack its own entrance on top (only grow and shrink animate).

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{Color32, Context, Id, LayerId, Order};
use eframe::emath::TSTransform;

pub const ENTER: Duration = Duration::from_millis(160);
const FROM_SCALE: f32 = 0.97;

/// What starts an animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The window opened.
    Open,
    /// Ctrl+Enter grew or shrank the window.
    Grow,
}

/// One running entrance.
#[derive(Debug, Clone, Copy)]
pub struct Motion {
    started: Instant,
}

impl Motion {
    /// Starts an entrance, or none when motion is off for this kind.
    pub fn start(kind: Kind) -> Option<Motion> {
        enabled(kind).then(|| Motion { started: Instant::now() })
    }

    /// Paints this frame's step over what the frame drew; returns false once it has finished.
    pub fn paint(&self, ctx: &Context, background: Color32) -> bool {
        let x = self.started.elapsed().as_secs_f32() / ENTER.as_secs_f32();
        if x >= 1.0 {
            return false;
        }
        let (scale, opacity) = step(x);
        let rect = ctx.viewport_rect();
        let c = rect.center().to_vec2();
        let t = TSTransform::from_translation(c) * TSTransform::from_scaling(scale) * TSTransform::from_translation(-c);
        // Panels draw on the background layer; this frame's shapes only (input is untouched).
        ctx.transform_layer_shapes(LayerId::background(), t);
        // Opacity: the window's own background over the content, fading out.
        let veil = background.gamma_multiply(1.0 - opacity);
        ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("control-motion-veil"))).rect_filled(rect, 0.0, veil);
        ctx.request_repaint();
        true
    }
}

/// Scale and opacity at progress `x` in 0..=1.
pub fn step(x: f32) -> (f32, f32) {
    let e = ease_out(x.clamp(0.0, 1.0));
    (FROM_SCALE + (1.0 - FROM_SCALE) * e, e)
}

/// cubic-bezier(0.23, 1, 0.32, 1): solve x(t) = x by bisection, return y(t).
pub fn ease_out(x: f32) -> f32 {
    let (x1, y1, x2, y2) = (0.23f32, 1.0f32, 0.32f32, 1.0f32);
    let bez = |t: f32, a: f32, b: f32| 3.0 * (1.0 - t) * (1.0 - t) * t * a + 3.0 * (1.0 - t) * t * t * b + t * t * t;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if bez(mid, x1, x2) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez((lo + hi) / 2.0, y1, y2)
}

const UNKNOWN: u8 = 0;
const ON: u8 = 1;
const OFF: u8 = 2;
/// The OS reduced-motion answer, read once per process off the UI thread.
static OS_MOTION: AtomicU8 = AtomicU8::new(UNKNOWN);
static HYPRLAND: AtomicU8 = AtomicU8::new(UNKNOWN);

/// Starts reading the OS setting in the background, once per process (after the first frame, so it never competes
/// with it; until it answers, motion follows the default).
pub fn probe() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let mut first = false;
    STARTED.call_once(|| first = true);
    if !first {
        return;
    }
    let _ = std::thread::Builder::new().name("control-motion".into()).spawn(|| {
        OS_MOTION.store(if os_reduced() { OFF } else { ON }, Ordering::Relaxed);
    });
}

fn enabled(kind: Kind) -> bool {
    if std::env::var_os("ARCADE_REDUCED_MOTION").is_some_and(|v| v != "0") || OS_MOTION.load(Ordering::Relaxed) == OFF {
        return false;
    }
    !(kind == Kind::Open && on_hyprland())
}

fn on_hyprland() -> bool {
    match HYPRLAND.load(Ordering::Relaxed) {
        UNKNOWN => {
            let h = cfg!(target_os = "linux") && std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
            HYPRLAND.store(if h { ON } else { OFF }, Ordering::Relaxed);
            h
        }
        v => v == ON,
    }
}

#[cfg(target_os = "linux")]
fn os_reduced() -> bool {
    let out = |prog: &str, args: &[&str]| {
        arcade_link::process::command(prog)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        // {"option": "animations:enabled", "int": 0, ...}
        if let Some(v) = out("hyprctl", &["-j", "getoption", "animations:enabled"]).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
            if v["int"].as_i64() == Some(0) {
                return true;
            }
        }
    }
    out("gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"]).is_some_and(|s| s == "false")
}

#[cfg(windows)]
fn os_reduced() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
    let mut on: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the pointer we pass.
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
    ok != 0 && on == 0
}

#[cfg(target_os = "macos")]
fn os_reduced() -> bool {
    arcade_link::process::command("defaults")
        .args(["read", "com.apple.universalaccess", "reduceMotion"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn os_reduced() -> bool {
    false
}

/// For the frame: the colour the veil fades from.
pub fn background(ctx: &Context) -> Color32 {
    ctx.style().visuals.panel_fill
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_is_monotonic_and_fast_early() {
        let mut last = -1.0;
        for i in 0..=100 {
            let y = ease_out(i as f32 / 100.0);
            assert!(y >= last - 1e-4, "monotonic at {i}");
            last = y;
        }
        assert!(ease_out(0.0).abs() < 1e-3);
        assert!((ease_out(1.0) - 1.0).abs() < 1e-3);
        // Ease-out: most of the change happens early.
        assert!(ease_out(0.3) > 0.7);
    }

    #[test]
    fn steps_from_097_and_transparent_to_full() {
        let (s0, o0) = step(0.0);
        assert!((s0 - 0.97).abs() < 1e-3 && o0.abs() < 1e-3);
        let (s1, o1) = step(1.0);
        assert!((s1 - 1.0).abs() < 1e-3 && (o1 - 1.0).abs() < 1e-3);
        // Never scales from 0.
        assert!((0..=10).all(|i| step(i as f32 / 10.0).0 >= 0.97));
    }

    #[test]
    fn reduced_motion_turns_it_off() {
        std::env::set_var("ARCADE_REDUCED_MOTION", "1");
        assert!(Motion::start(Kind::Grow).is_none());
        std::env::remove_var("ARCADE_REDUCED_MOTION");
    }
}
