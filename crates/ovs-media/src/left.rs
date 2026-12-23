//! What an OVS that was ended by force (a crash, a power cut) left behind: Chrome profiles and work files in the
//! temporary folder, half-made files in a project's cache. Whoever starts next removes them: only names OVS gives, only
//! after a day, and never those of a process that still runs.
use std::path::Path;
use std::time::{Duration, SystemTime};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

const OLD: Duration = Duration::from_secs(24 * 60 * 60);

/// Clears the temporary folder. Blocking: it lists the folder.
pub fn clear_temp() {
    clear_in(&std::env::temp_dir(), SystemTime::now(), of_temp);
}

/// Clears the cache of a project (its folder `cache` and the ones in it). Blocking.
pub fn clear_cache(cache: &Path) {
    let now = SystemTime::now();
    for e in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir())
            && of_cache(&e.file_name().to_string_lossy()).is_none()
        {
            clear_in(&e.path(), now, of_cache);
        }
    }
    clear_in(cache, now, of_cache);
}

/// Whose a file or folder is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Of {
    Process(u32),
    /// An OVS its name does not say.
    Some,
}

/// `ovs-chrome-<pid>-<random>`, `ovs-shapes-<pid>-<n>.png`, `ovs-trial-<id>`, `ovs-find-<id>`, `ovs-style-ref-<id>.png`.
fn of_temp(name: &str) -> Option<Of> {
    for made in ["ovs-chrome-", "ovs-shapes-"] {
        if let Some((pid, _)) = name.strip_prefix(made).and_then(|r| r.split_once('-')) {
            return pid.parse().ok().map(Of::Process);
        }
    }
    let id = |r: &str| r.len() >= 32 && r.bytes().take(8).all(|b| b.is_ascii_hexdigit());
    ["ovs-trial-", "ovs-find-", "ovs-style-ref-"]
        .iter()
        .any(|made| name.strip_prefix(made).is_some_and(id))
        .then_some(Of::Some)
}

/// `<name>.part-<pid>-<random>.<ext>` ([`crate::with_temp_output`]) and `.<name>-<pid>-<random>` ([`crate::TempDir`]).
fn of_cache(name: &str) -> Option<Of> {
    let rest = match name.rsplit_once(".part-") {
        Some((_, r)) => r.split('.').next()?,
        None => name.strip_prefix('.')?,
    };
    let (rest, random) = rest.rsplit_once('-')?;
    if random.len() != 8 || !random.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    rest.rsplit('-').next()?.parse().ok().map(Of::Process)
}

fn clear_in(dir: &Path, now: SystemTime, of: fn(&str) -> Option<Of>) {
    let old = |m: std::fs::Metadata| {
        !m.is_symlink()
            && (m.modified().ok()).is_some_and(|t| now.duration_since(t).is_ok_and(|d| d > OLD))
    };
    let left: Vec<_> = (std::fs::read_dir(dir).into_iter().flatten().flatten())
        .filter_map(|e| Some((of(&e.file_name().to_string_lossy())?, e.path())))
        .filter(|(_, p)| std::fs::symlink_metadata(p).is_ok_and(old))
        .collect();
    if left.is_empty() {
        return;
    }
    let Ok(mut sys) = System::new() else {
        return;
    };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    for (of, p) in left {
        // A pid may be another program's by now: then it goes another time.
        if matches!(of, Of::Process(pid) if sys.process(Pid::from_u32(pid)).is_some()) {
            continue;
        }
        let _ = if p.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No process has it: Windows' pids are multiples of four, Linux's are smaller.
    const GONE: u32 = 4_194_303;

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[tokio::test]
    async fn only_our_own_that_nobody_uses_go_and_only_after_a_day() {
        let tmp = crate::TempDir::new_in(&std::env::temp_dir(), "left 남은")
            .await
            .unwrap();
        let t = tmp.path();
        let here = std::process::id();
        let id = "0a1b2c3d-0000-4000-8000-000000000000";
        let goes = [
            format!("ovs-chrome-{GONE}-0a1b2c3d"),
            format!("ovs-shapes-{GONE}-0.png"),
            format!("ovs-trial-{id}"),
            format!("ovs-style-ref-{id}.png"),
        ];
        let stays = [
            format!("ovs-chrome-{here}-0a1b2c3d"),
            format!("ovs-chrome-test-{GONE}-0a1b2c3d"),
            "ovs-find-my-photos".to_string(),
            "ovs-hdr".to_string(),
            "somebody-else".to_string(),
        ];
        for n in goes.iter().chain(&stays) {
            if n.ends_with(".png") {
                std::fs::write(t.join(n), "x").unwrap();
            } else {
                std::fs::create_dir_all(t.join(n).join("Default")).unwrap();
            }
        }
        let now = SystemTime::now();
        clear_in(t, now + OLD / 2, of_temp);
        assert_eq!(names(t).len(), goes.len() + stays.len());
        clear_in(t, now + OLD * 2, of_temp);
        assert_eq!(names(t), stays);
    }

    #[test]
    fn a_half_made_file_says_whose_it_is() {
        let p = Some(Of::Process(4120));
        assert_eq!(of_cache("5f0c.part-4120-0a1b2c3d.mkv"), p);
        assert_eq!(of_cache(".reverse-4120-0a1b2c3d"), p);
        assert_eq!(of_cache(".작업 폴더-4120-0a1b2c3d"), p);
        for no in ["5f0c.mkv", ".gitignore", ".x-y-z", "a.part-1.wav", "speed"] {
            assert_eq!(of_cache(no), None, "{no}");
        }
        assert!(of_cache(&format!(".x-{}-{:08x}", 7, 1)).is_some());
    }
}
