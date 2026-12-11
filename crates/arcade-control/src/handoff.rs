//! Single instance (RT-1): the first start holds the lock and listens on a
//! private local socket; a second start hands its command line to it and
//! exits 0. The channel is Control's own (as Arcade Find's is), so it works
//! with "Connect with other Arcade apps" off: that switch stops the Link
//! listener, not the app talking to itself. Each request carries the token
//! the holder wrote to a 0600 file in a 0700 folder.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[cfg(unix)]
use interprocess::local_socket::GenericFilePath;
#[cfg(windows)]
use interprocess::local_socket::GenericNamespaced;
use interprocess::local_socket::{prelude::*, ListenerOptions, Stream};
use serde::{Deserialize, Serialize};

use arcade_link::runtime;

pub fn instance_dir() -> PathBuf {
    crate::dirs().cache.join("instance")
}

#[derive(Serialize, Deserialize)]
struct Info {
    pid: u32,
    token: String,
}

#[derive(Serialize, Deserialize)]
struct Request {
    token: String,
    args: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    ok: bool,
    #[serde(default)]
    error: String,
    #[serde(default)]
    data: serde_json::Value,
}

/// Held for the life of the process that owns the window.
pub struct Instance {
    _lock: runtime::InstanceLock,
    token: String,
}

fn info_path() -> PathBuf {
    instance_dir().join("control.json")
}

#[cfg(unix)]
fn socket_path() -> std::io::Result<PathBuf> {
    let path = instance_dir().join("control.sock");
    // sun_path holds ~104 bytes: fall back to a private folder under the temp dir.
    if path.as_os_str().len() <= 100 {
        return Ok(path);
    }
    // SAFETY: getuid has no preconditions.
    let dir = std::env::temp_dir().join(format!("arcade-control-{}", unsafe { libc::getuid() }));
    arcade_link::paths::ensure_private_dir(&dir)?;
    Ok(dir.join("control.sock"))
}

#[cfg(unix)]
fn socket_name(_pid: u32) -> std::io::Result<interprocess::local_socket::Name<'static>> {
    socket_path()?.to_fs_name::<GenericFilePath>().map(|n| n.into_owned())
}

#[cfg(windows)]
fn socket_name(pid: u32) -> std::io::Result<interprocess::local_socket::Name<'static>> {
    // One pipe per user profile and process: avoids Windows Named Pipe
    // PermissionDenied races during rapid close/reopen handoffs.
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    instance_dir().hash(&mut h);
    format!("arcade-control-{:016x}-{pid}", h.finish()).to_ns_name::<GenericNamespaced>().map(|n| n.into_owned())
}

fn new_token() -> String {
    let mut b = [0u8; 32];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Tries to become the instance. `None` if another one holds the lock.
pub fn acquire() -> std::io::Result<Option<Instance>> {
    let Some(lock) = runtime::acquire_instance(&instance_dir(), "control")? else { return Ok(None) };
    let token = new_token();
    let info = Info { pid: std::process::id(), token: token.clone() };
    arcade_link::paths::write_atomic(&info_path(), serde_json::to_string(&info).unwrap_or_default().as_bytes(), true)?;
    Ok(Some(Instance { _lock: lock, token }))
}

pub fn running() -> bool {
    matches!(runtime::acquire_instance(&instance_dir(), "control"), Ok(None))
}

pub type Handler = Arc<dyn Fn(Vec<String>) -> Result<serde_json::Value, String> + Send + Sync>;

/// Listens for hand-offs on one accept thread.
pub fn serve(inst: &Instance, handler: Handler) -> std::io::Result<()> {
    #[cfg(unix)]
    let _ = std::fs::remove_file(socket_path()?);
    let listener = ListenerOptions::new().name(socket_name(std::process::id())?).create_sync()?;
    let token = inst.token.clone();
    std::thread::Builder::new().name("control-handoff".into()).spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            let (handler, token) = (handler.clone(), token.clone());
            let _ = std::thread::Builder::new().name("control-handoff-conn".into()).spawn(move || answer(conn, &token, handler));
        }
    })?;
    Ok(())
}

fn answer(conn: Stream, token: &str, handler: Handler) {
    let _ = conn.set_recv_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    // One request per connection, at most 64 KiB.
    let mut limited = std::io::Read::take(BufReader::new(&conn), 64 * 1024);
    if BufRead::read_line(&mut BufReader::new(&mut limited), &mut line).unwrap_or(0) == 0 {
        return;
    }
    let a = match serde_json::from_str::<Request>(&line) {
        Ok(r) if constant_eq(r.token.as_bytes(), token.as_bytes()) => match handler(r.args) {
            Ok(data) => Answer { ok: true, error: String::new(), data },
            Err(e) => Answer { ok: false, error: e, data: serde_json::Value::Null },
        },
        Ok(_) => Answer { ok: false, error: "denied".into(), data: serde_json::Value::Null },
        Err(e) => Answer { ok: false, error: format!("bad request: {e}"), data: serde_json::Value::Null },
    };
    let mut out = serde_json::to_string(&a).unwrap_or_default();
    out.push('\n');
    let _ = (&conn).write_all(out.as_bytes());
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn send_once(args: &[String]) -> std::io::Result<Answer> {
    let info: Info = serde_json::from_slice(&std::fs::read(info_path())?).map_err(std::io::Error::other)?;
    let conn = Stream::connect(socket_name(info.pid)?)?;
    let _ = conn.set_recv_timeout(Some(Duration::from_secs(10)));
    let mut line = serde_json::to_string(&Request { token: info.token, args: args.to_vec() }).map_err(std::io::Error::other)?;
    line.push('\n');
    (&conn).write_all(line.as_bytes())?;
    let mut reply = String::new();
    BufReader::new(&conn).read_line(&mut reply)?;
    serde_json::from_str(&reply).map_err(std::io::Error::other)
}

/// Sends `args` to the running instance and returns its answer. Retries for
/// about a second: the holder may still be starting its listener.
pub fn send(args: &[String]) -> Result<serde_json::Value, String> {
    let mut last = String::new();
    for _ in 0..20 {
        match send_once(args) {
            Ok(a) if a.ok => return Ok(a.data),
            Ok(a) => return Err(a.error),
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_roundtrip_and_token() {
        let root = std::env::temp_dir().join(format!("ac-handoff-{}", std::process::id()));
        std::env::set_var("XDG_CACHE_HOME", root.join("cache"));
        std::env::set_var("LOCALAPPDATA", root.join("cache"));
        std::env::set_var("HOME", &root);
        let inst = acquire().unwrap().expect("first holder");
        assert!(acquire().unwrap().is_none(), "second holder refused");
        assert!(running());
        let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
        let tx = std::sync::Mutex::new(tx);
        serve(&inst, Arc::new(move |a| tx.lock().unwrap().send(a).map(|_| serde_json::Value::Null).map_err(|e| e.to_string()))).unwrap();
        send(&["--toggle".into(), "apps".into()]).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), vec!["--toggle".to_string(), "apps".into()]);
        // A wrong token is refused.
        let conn = Stream::connect(socket_name(std::process::id()).unwrap()).unwrap();
        (&conn).write_all(b"{\"token\":\"x\",\"args\":[]}\n").unwrap();
        let mut reply = String::new();
        BufReader::new(&conn).read_line(&mut reply).unwrap();
        assert!(reply.contains("denied"));
        drop(inst);
        let _ = std::fs::remove_dir_all(root);
    }
}
