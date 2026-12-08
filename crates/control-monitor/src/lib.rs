//! Processes (SPEC §4.3): sampling, grouping by app, quit and force quit,
//! per-app network and the header's sensors.

pub mod group;
pub mod history;
pub mod net;
pub mod quit;
pub mod sample;

pub use group::{group, Group, GroupKind, Hints};
pub use sample::{Proc, Sampler, Snapshot};
