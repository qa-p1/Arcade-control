//! Storage (SPEC §4.5) and Cleanup (§4.6).

pub mod cleanup;
pub mod scan;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Drive {
    pub name: String,
    pub mount: std::path::PathBuf,
    pub fs: String,
    pub total: u64,
    pub available: u64,
    pub removable: bool,
}

/// Mounted drives, minus pseudo and container filesystems.
pub fn drives() -> Vec<Drive> {
    const SKIP: &[&str] = &["tmpfs", "devtmpfs", "overlay", "squashfs", "proc", "sysfs", "efivarfs", "fuse.portal", "ramfs", "autofs", "nsfs"];
    let mut v: Vec<Drive> = sysinfo::Disks::new_with_refreshed_list()
        .list()
        .iter()
        .filter(|d| {
            let fs = d.file_system().to_string_lossy();
            let m = d.mount_point().to_string_lossy();
            d.total_space() > 0
                && !SKIP.contains(&fs.as_ref())
                && !m.starts_with("/snap/")
                && !m.starts_with("/var/lib/")
                && !m.starts_with("/boot")
                && !m.starts_with("/System/Volumes/")
                || m == "/System/Volumes/Data"
        })
        .map(|d| Drive {
            name: d.name().to_string_lossy().to_string(),
            mount: d.mount_point().to_path_buf(),
            fs: d.file_system().to_string_lossy().to_string(),
            total: d.total_space(),
            available: d.available_space(),
            removable: d.is_removable(),
        })
        .collect();
    // btrfs subvolumes mount the same device several times: keep the first.
    let mut seen = std::collections::HashSet::new();
    v.retain(|d| seen.insert((d.name.clone(), d.total)));
    v
}
