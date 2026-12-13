//! Arcade Control's core: the model every other crate shares. Nothing here
//! starts a program or touches the OS beyond reading and writing Control's own
//! files, so all of it is tested on every runner.

pub mod activity;
pub mod aliases;
pub mod cache;
pub mod files;
pub mod frecency;
pub mod icons;
pub mod jobs;
pub mod merge;
pub mod model;
pub mod onboarding;
pub mod ops;
pub mod perf;
pub mod plan;
pub mod protected;
pub mod search;
pub mod settings;
pub mod snapshot;
pub mod text;

pub use model::{App, Available, Kind, Record, SourceId, Update};
pub use ops::Op;
pub use plan::{Check, Cmd, Effects, Elevation, Plan, Review, Step};

/// The Link id (SPEC §1).
pub const APP_ID: &str = "arcade.control";
/// Desktop id, window class / Wayland app_id and icon name.
pub const DESKTOP_ID: &str = "dev.arcade.Control";
pub const NAME: &str = "Arcade Control";
