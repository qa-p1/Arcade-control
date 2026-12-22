//! Control's Link endpoint while the app runs. The "Connect with other Arcade
//! apps" switch applies at once: off stops the listener, says so in the
//! manifest (peers grey Control out instead of failing to reach it) and hands
//! the tray icon back; on brings all three back.

use std::sync::{Arc, Mutex, OnceLock};

use arcade_link::server::{Handler, Server, ServerConfig};
use arcade_link::{Locations, PeerInfo};
use serde_json::Value;

pub struct LinkHost {
    locations: Locations,
    handler: Arc<dyn Handler>,
    server: Mutex<Option<Server>>,
}

static HOST: OnceLock<Arc<LinkHost>> = OnceLock::new();

impl LinkHost {
    pub fn new(locations: Locations, handler: Arc<dyn Handler>) -> Arc<LinkHost> {
        Arc::new(LinkHost { locations, handler, server: Mutex::new(None) })
    }

    /// Starts or stops serving and publishes the manifest to match. May block on the socket: not for the UI thread.
    pub fn set_enabled(&self, on: bool) -> std::io::Result<()> {
        let mut server = self.server.lock().unwrap_or_else(|e| e.into_inner());
        if !on {
            // Unlink first: a peer that sees the manifest change must not find the endpoint still answering.
            if let Some(s) = server.take() {
                s.stop();
            }
        }
        let mut doc = crate::link::document();
        doc.manifest.settings.link_enabled = on;
        arcade_link::manifest::write_document(&self.locations, &doc)?;
        if on && server.is_none() {
            let app = PeerInfo { id: crate::ID.into(), version: crate::VERSION.into() };
            *server = Some(Server::start(ServerConfig { app, locations: self.locations.clone() }, self.handler.clone())?);
        }
        Ok(())
    }

    pub fn serving(&self) -> bool {
        self.server.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub fn publish_event(&self, event: &str, data: Value) {
        if let Some(s) = self.server.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            s.publish_event(event, data);
        }
    }

    pub fn publish_shortcut_used(&self, id: &str) {
        if let Some(s) = self.server.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            s.publish_shortcut_used(id);
        }
    }

    /// The process is ending or handing over: stop answering, leave the manifest as it is.
    pub fn stop(&self) {
        if let Some(s) = self.server.lock().unwrap_or_else(|e| e.into_inner()).take() {
            s.stop();
        }
    }
}

/// Makes `host` the one Settings and `app.settings.import` switch.
pub fn install(host: Arc<LinkHost>) {
    let _ = HOST.set(host);
}

/// The switch in Settings changed. Works off the UI thread and always applies the latest saved value, so quick
/// toggles can't finish out of order.
pub fn settings_changed() {
    let Some(host) = HOST.get().cloned() else { return };
    let _ = std::thread::Builder::new().name("control-link".into()).spawn(move || {
        static ORDER: Mutex<()> = Mutex::new(());
        let _one = ORDER.lock().unwrap_or_else(|e| e.into_inner());
        let on = crate::settings().link_enabled;
        crate::resident::set_link_enabled(on);
        if let Err(e) = host.set_enabled(on) {
            eprintln!("arcade-control: Arcade Link: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_link::client::Client;
    use arcade_link::server::{InvokeContext, Reply};
    use arcade_link::{Action, InvokeRequest, LinkError};

    struct Nothing;
    impl Handler for Nothing {
        fn describe(&self) -> Vec<Action> {
            Vec::new()
        }
        fn invoke(&self, _: InvokeRequest, _: &InvokeContext) -> Result<Reply, LinkError> {
            Err(LinkError::unsupported("no"))
        }
    }

    #[test]
    fn the_switch_applies_at_once_both_ways() {
        let root = std::env::temp_dir().join(format!("ac-host-{}", std::process::id()));
        let loc = Locations::under(&root);
        let host = LinkHost::new(loc.clone(), Arc::new(Nothing));
        let me = PeerInfo { id: "arcade.tools".into(), version: "1".into() };
        let published = || {
            let text = std::fs::read_to_string(loc.manifest(crate::ID)).unwrap();
            serde_json::from_str::<Value>(&text).unwrap()["settings"]["linkEnabled"].clone()
        };
        host.set_enabled(true).unwrap();
        assert!(host.serving() && Client::connect(&loc, crate::ID, &me).is_ok());
        assert_eq!(published(), true);
        host.set_enabled(false).unwrap();
        assert!(!host.serving() && Client::connect(&loc, crate::ID, &me).is_err());
        assert_eq!(published(), false, "peers are told, not left with a dead endpoint");
        host.set_enabled(true).unwrap();
        assert!(Client::connect(&loc, crate::ID, &me).is_ok(), "and it comes back without a restart");
        host.stop();
        let _ = std::fs::remove_dir_all(root);
    }
}
