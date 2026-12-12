//! What this PC has for running models: the GPU (from [`super::gpu`]), system RAM (for offloading weights) and the
//! free space on the drive that holds the OVS home (where models download). The model store's verdicts read it.
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::gpu::Gpu;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    /// `windows`, `linux` or `macos`.
    pub os: String,
    pub gpu: Gpu,
    pub ram_gb: f64,
    pub free_disk_gb: f64,
}

/// The free bytes of the disk whose mount point is the longest prefix of `path` (0 when none holds it).
pub fn free_space_of(path: &Path, disks: &[(PathBuf, u64)]) -> u64 {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    let target = norm(path);
    disks
        .iter()
        .filter(|(m, _)| {
            let mount = norm(m);
            let mount = mount.trim_end_matches('/');
            target == mount || target.starts_with(&format!("{mount}/"))
        })
        .max_by_key(|(m, _)| norm(m).trim_end_matches('/').len())
        .map(|(_, free)| *free)
        .unwrap_or(0)
}

/// RAM and the free space for `home`, read now (they change while the app runs).
pub fn read(home: &Path, gpu: Gpu) -> SystemInfo {
    // Both can fail (a locked-down system): then 0, and the verdict says the space or memory is unknown-short.
    let ram = sysinfo::System::new()
        .map(|mut s| {
            s.refresh_memory();
            s.total_memory()
        })
        .unwrap_or(0);
    let list: Vec<(PathBuf, u64)> = sysinfo::Disks::new_with_refreshed_list()
        .map(|disks| {
            disks
                .iter()
                .map(|d| (d.mount_point().to_path_buf(), d.available_space()))
                .collect()
        })
        .unwrap_or_default();
    // The home may not exist yet: measure the nearest folder that does.
    let mut probe = home.to_path_buf();
    while !probe.exists() {
        match probe.parent() {
            Some(p) => probe = p.to_path_buf(),
            None => break,
        }
    }
    let gb = |b: u64| (b as f64 / 1_073_741_824.0 * 10.0).round() / 10.0;
    SystemInfo {
        os: std::env::consts::OS.to_string(),
        gpu,
        ram_gb: gb(ram),
        free_disk_gb: gb(free_space_of(&probe, &list)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_picks_the_drive_holding_the_path() {
        let disks = vec![
            (PathBuf::from("C:\\"), 300_000_000_000),
            (PathBuf::from("D:\\"), 6_000_000_000_000),
        ];
        assert_eq!(
            free_space_of(Path::new("D:\\ovs"), &disks),
            6_000_000_000_000
        );
        assert_eq!(
            free_space_of(Path::new("C:\\Users\\me\\.ovs"), &disks),
            300_000_000_000
        );
        assert_eq!(free_space_of(Path::new("E:\\x"), &disks), 0);
        let unix = vec![(PathBuf::from("/"), 10), (PathBuf::from("/home"), 20)];
        assert_eq!(free_space_of(Path::new("/home/me/.ovs"), &unix), 20);
        assert_eq!(free_space_of(Path::new("/opt"), &unix), 10);
    }

    #[test]
    fn reads_this_pc() {
        let s = read(&std::env::temp_dir(), Gpu::none());
        assert!(s.ram_gb > 0.5, "{s:?}");
        assert!(s.free_disk_gb > 0.0, "{s:?}");
    }
}
