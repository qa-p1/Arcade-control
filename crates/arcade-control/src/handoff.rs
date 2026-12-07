//! Single instance (RT-1): the first start holds the lock and serves Link; a
//! second start hands its command line to it over Link and exits 0.

use std::time::Duration;

use arcade_link::runtime;

pub fn instance_dir() -> std::path::PathBuf {
    crate::dirs().cache.join("instance")
}

pub fn acquire() -> std::io::Result<Option<runtime::InstanceLock>> {
    runtime::acquire_instance(&instance_dir(), "control")
}

pub fn running() -> bool {
    matches!(acquire(), Ok(None))
}

/// Sends `args` to the running instance. Retries briefly: the first instance
/// may still be starting its Link server.
pub fn send(args: &[String]) -> Result<(), String> {
    let loc = arcade_link::Locations::discover();
    let me = arcade_link::PeerInfo { id: format!("{}.cli", crate::ID), version: crate::VERSION.into() };
    let mut last = String::new();
    for _ in 0..20 {
        match arcade_link::Client::connect_with(&loc, crate::ID, &me, Duration::from_millis(500)) {
            Ok(mut c) => {
                let req = arcade_link::InvokeRequest { action: "control.cli".into(), options: serde_json::json!({"args": args}), ..Default::default() };
                return c.invoke(&req, &mut |_| {}, None).map(|_| ()).map_err(|e| e.to_string());
            }
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(last)
}
