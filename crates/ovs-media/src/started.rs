//! What this core has started (Chrome, ffmpeg, the model engine's Python), noted so that the next core can end what
//! was left running when this one was ended by force. A noted process is ended only if its pid, its start time and its
//! program's path all match. Nothing that may outlive the core is noted: the updater, installers, an agent, `ovs mcp`.
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

static NOTES: Mutex<Option<File>> = Mutex::new(None);

/// How much earlier than its note a process may have started, in seconds: on a busy PC (or with a virus scan) starting
/// one takes a moment.
const BEFORE: u64 = 30;

/// Keeps the notes in `file` from now on. Without it (the command line, tests) nothing is noted. Blocking.
pub fn note_in(file: &Path) {
    let opened = File::options().create(true).append(true).open(file).ok();
    *NOTES.lock().unwrap_or_else(|e| e.into_inner()) = opened;
}

/// Notes a process this core just started from `program`. Blocking (one short line).
pub fn note(program: &Path, pid: Option<u32>) {
    #[cfg(not(windows))]
    if let Some(pid) = pid {
        crate::aside::hold_back(pid);
    }
    let mut notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(f), Some(pid)) = (notes.as_mut(), pid) {
        // In one write: whatever happens to the core, a line is whole or missing.
        let _ = f.write_all(line(program, pid, now()).as_bytes());
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn line(program: &Path, pid: u32, at: u64) -> String {
    format!("{pid}\t{at}\t{}\n", program.display())
}

/// A path as it is compared: links resolved, and on Windows without regard to case.
fn plain(p: &Path) -> PathBuf {
    let p = crate::platform::strip_verbatim(std::fs::canonicalize(p).unwrap_or_else(|_| p.into()));
    if cfg!(windows) {
        p.to_string_lossy().to_lowercase().into()
    } else {
        p
    }
}

/// Ends the processes noted in `file` that still run, each with what it started itself, and removes the file. Only for
/// the notes of a core that is gone. Says how many were ended. Blocking.
pub fn end_left(file: &Path) -> usize {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    let noted: Vec<(Pid, u64, &str)> = (text.lines())
        .filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let pid = Pid::from_u32(parts.next()?.parse().ok()?);
            Some((pid, parts.next()?.parse().ok()?, parts.next()?))
        })
        .collect();
    if noted.is_empty() {
        return 0;
    }
    let Ok(mut sys) = System::new() else {
        return 0;
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    let mut found: Vec<&Process> = Vec::new();
    for (pid, at, program) in noted {
        let Some(p) = sys.process(pid) else { continue };
        let then = (at.saturating_sub(BEFORE)..=at + 1).contains(&p.start_time());
        let same = p
            .exe()
            .is_some_and(|e| plain(e) == plain(Path::new(program)));
        if then && same && !found.iter().any(|f| f.pid() == pid) {
            found.push(p);
        }
    }
    let mut i = 0;
    while i < found.len() {
        // The parent runs, so a pid that names it as its parent and is younger is its own child.
        let children = sys.processes().values().filter(|c| {
            c.parent() == Some(found[i].pid()) && c.start_time() >= found[i].start_time()
        });
        let children: Vec<&Process> = children.collect();
        for c in children {
            if !found.iter().any(|f| f.pid() == c.pid()) {
                found.push(c);
            }
        }
        i += 1;
    }
    found.iter().filter(|p| p.kill()).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};

    /// A program that runs until it is ended, and writes nothing.
    fn long(ffmpeg: &Path) -> Child {
        let args = "-v error -re -f lavfi -i anullsrc -f null -";
        Command::new(ffmpeg)
            .args(args.split(' '))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn only_what_matches_in_all_three_is_ended() {
        let ffmpeg = crate::ffmpeg_path().unwrap();
        let mut c: Vec<Child> = (0..4).map(|_| long(&ffmpeg)).collect();
        let file = std::env::temp_dir().join(format!("ovs-started-{:08x}", fastrand::u32(..)));
        let at = now();
        let other = std::env::current_exe().unwrap();
        let notes = [
            line(&ffmpeg, c[0].id(), at),
            line(&ffmpeg, c[1].id(), at - 1000),
            line(&other, c[2].id(), at),
            "not a line\n".to_string(),
            line(&ffmpeg, u32::MAX - 3, at),
        ];
        std::fs::write(&file, notes.concat()).unwrap();
        assert_eq!(end_left(&file), 1);
        assert!(!file.exists());
        c[0].wait().unwrap();
        for c in &mut c[1..] {
            assert!(c.try_wait().unwrap().is_none(), "ended without a match");
            c.kill().unwrap();
            c.wait().unwrap();
        }
        assert_eq!(end_left(&file), 0, "no notes, nothing to end");
    }
}
