//! System pages: startup and services (SPEC §4.4), system info, sensors,
//! health and logs (§4.7), permissions links (§4.8) and snapshots (§4.9).

pub mod health;
pub mod info;
pub mod logs;
pub mod sensors;
pub mod services;
pub mod snapshots;
pub mod startup;

pub use control_sources::ScanCx;
