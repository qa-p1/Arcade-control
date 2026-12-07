//! A fast parallel folder scan (SPEC §4.5): stays on one filesystem unless
//! asked, counts hard links once, notes btrfs subvolumes, keeps apparent and
//! on-disk sizes, and is cached in `cache/storage/`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;

/// Files smaller than this are summed into one "Other files" row per folder
/// (keeps memory and the cache small on trees with millions of files).
pub const SMALL: u64 = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Node {
    pub name: String,
    /// On-disk (allocated) size.
    pub size: u64,
    pub apparent: u64,
    pub files: u64,
    pub dir: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
    /// "btrfs subvolume", "Other filesystem (not scanned)", "Permission denied", "Other files".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scan {
    pub schema: u32,
    pub root: PathBuf,
    pub at_ms: i64,
    pub tree: Node,
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub cancel: AtomicBool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Opts {
    pub cross_filesystems: bool,
}

#[cfg_attr(not(unix), allow(dead_code))]
struct Ctx<'a> {
    dev: u64,
    opts: Opts,
    links: Mutex<HashSet<(u64, u64)>>,
    p: &'a Progress,
}

pub fn scan(root: &Path, opts: Opts, p: &Progress) -> Scan {
    let dev = meta_dev(&std::fs::metadata(root).ok());
    let cx = Ctx { dev, opts, links: Mutex::new(HashSet::new()), p };
    let name = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| root.display().to_string());
    let mut tree = walk(root, name, &cx);
    tree.note = tree.note.filter(|n| n != "btrfs subvolume");
    Scan { schema: SCHEMA, root: root.to_path_buf(), at_ms: now_ms(), tree }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn walk(dir: &Path, name: String, cx: &Ctx) -> Node {
    let mut node = Node { name, size: 0, apparent: 0, files: 0, dir: true, children: Vec::new(), note: None };
    if cx.p.cancel.load(Ordering::Relaxed) {
        return node;
    }
    let entries: Vec<std::fs::DirEntry> = match std::fs::read_dir(dir) {
        Ok(rd) => rd.flatten().collect(),
        Err(e) => {
            node.note = Some(if e.kind() == std::io::ErrorKind::PermissionDenied { "Permission denied".into() } else { e.to_string() });
            return node;
        }
    };
    let mut other = Node { name: "Other files".into(), size: 0, apparent: 0, files: 0, dir: false, children: Vec::new(), note: Some("Other files".into()) };
    let mut subdirs = Vec::new();
    for e in entries {
        let Ok(m) = e.metadata() else { continue };
        let ft = m.file_type();
        if ft.is_symlink() || reparse(&m) {
            continue;
        }
        if ft.is_dir() {
            subdirs.push(e);
            continue;
        }
        if hard_link_seen(&m, cx) {
            continue;
        }
        let (size, apparent) = (on_disk(&m), m.len());
        cx.p.files.fetch_add(1, Ordering::Relaxed);
        cx.p.bytes.fetch_add(size, Ordering::Relaxed);
        if apparent >= SMALL {
            node.children.push(Node { name: e.file_name().to_string_lossy().into(), size, apparent, files: 1, dir: false, children: Vec::new(), note: None });
        } else {
            other.size += size;
            other.apparent += apparent;
            other.files += 1;
        }
    }
    let kids: Vec<Node> = subdirs
        .par_iter()
        .map(|e| {
            let path = e.path();
            let m = e.metadata().ok();
            let name = e.file_name().to_string_lossy().to_string();
            if !cx.opts.cross_filesystems && meta_dev(&m) != cx.dev {
                return Node { name, size: 0, apparent: 0, files: 0, dir: true, children: Vec::new(), note: Some("Other filesystem (not scanned)".into()) };
            }
            let mut n = walk(&path, name, cx);
            if btrfs_subvolume(&m) {
                n.note = Some("btrfs subvolume".into());
            }
            n
        })
        .collect();
    node.children.extend(kids);
    if other.files > 0 {
        node.children.push(other);
    }
    for c in &node.children {
        node.size += c.size;
        node.apparent += c.apparent;
        node.files += c.files;
    }
    node.children.sort_by(|a, b| b.size.cmp(&a.size));
    node
}

#[cfg(unix)]
fn meta_dev(m: &Option<std::fs::Metadata>) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.as_ref().map(|m| m.dev()).unwrap_or(0)
}

#[cfg(not(unix))]
fn meta_dev(_m: &Option<std::fs::Metadata>) -> u64 {
    0
}

#[cfg(unix)]
fn on_disk(m: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.blocks() * 512
}

#[cfg(not(unix))]
fn on_disk(m: &std::fs::Metadata) -> u64 {
    // Rounded up to the 4 KiB cluster NTFS uses by default.
    m.len().div_ceil(4096) * 4096
}

#[cfg(unix)]
fn hard_link_seen(m: &std::fs::Metadata, cx: &Ctx) -> bool {
    use std::os::unix::fs::MetadataExt;
    m.nlink() > 1 && !cx.links.lock().map(|mut s| s.insert((m.dev(), m.ino()))).unwrap_or(true)
}

#[cfg(not(unix))]
fn hard_link_seen(_m: &std::fs::Metadata, _cx: &Ctx) -> bool {
    false
}

#[cfg(unix)]
fn btrfs_subvolume(m: &Option<std::fs::Metadata>) -> bool {
    use std::os::unix::fs::MetadataExt;
    cfg!(target_os = "linux") && m.as_ref().map(|m| m.ino() == 256).unwrap_or(false)
}

#[cfg(not(unix))]
fn btrfs_subvolume(_m: &Option<std::fs::Metadata>) -> bool {
    false
}

#[cfg(windows)]
fn reparse(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn reparse(_m: &std::fs::Metadata) -> bool {
    false
}

/// The node at `rel` (path components below the scan root).
pub fn find<'a>(tree: &'a Node, rel: &[String]) -> Option<&'a Node> {
    let mut n = tree;
    for c in rel {
        n = n.children.iter().find(|x| &x.name == c)?;
    }
    Some(n)
}

/// Removes a node after its Trash job finished, updating the sums above it.
pub fn remove(tree: &mut Node, rel: &[String]) -> Option<Node> {
    let gone = match rel {
        [] => return None,
        [last] => {
            let i = tree.children.iter().position(|x| &x.name == last)?;
            tree.children.remove(i)
        }
        [first, rest @ ..] => remove(tree.children.iter_mut().find(|x| &x.name == first)?, rest)?,
    };
    tree.size = tree.size.saturating_sub(gone.size);
    tree.apparent = tree.apparent.saturating_sub(gone.apparent);
    tree.files = tree.files.saturating_sub(gone.files);
    Some(gone)
}

/// Cache file for a scan root.
pub fn cache_path(cache_dir: &Path, root: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut h);
    cache_dir.join("storage").join(format!("{:016x}.json", h.finish()))
}

pub fn save(cache_dir: &Path, s: &Scan) -> std::io::Result<()> {
    let p = cache_path(cache_dir, &s.root);
    control_core::files::write_atomic(&p, serde_json::to_vec(s).map_err(std::io::Error::other)?.as_slice())
}

pub fn load(cache_dir: &Path, root: &Path) -> Option<Scan> {
    let s: Scan = serde_json::from_slice(&std::fs::read(cache_path(cache_dir, root)).ok()?).ok()?;
    (s.schema == SCHEMA).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_links_and_cache() {
        let root = control_sources::temp_root("storage");
        let d = root.join("data");
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::write(d.join("a/big.bin"), vec![1u8; 1_000_000]).unwrap();
        std::fs::write(d.join("a/b/small.txt"), b"hello").unwrap();
        std::fs::write(d.join("tiny"), b"x").unwrap();
        #[cfg(unix)]
        std::fs::hard_link(d.join("a/big.bin"), d.join("a/b/same.bin")).unwrap();
        let s = scan(&d, Opts::default(), &Progress::default());
        assert_eq!(s.tree.apparent, 1_000_000 + 5 + 1, "hard link counted once");
        assert_eq!(s.tree.children[0].name, "a");
        assert!(find(&s.tree, &["a".into(), "big.bin".into()]).is_some());
        let cache = root.join("cache");
        save(&cache, &s).unwrap();
        let mut back = load(&cache, &d).unwrap();
        assert_eq!(back.tree, s.tree);
        remove(&mut back.tree, &["a".into(), "big.bin".into()]).unwrap();
        assert_eq!(back.tree.apparent, 6);
    }
}
