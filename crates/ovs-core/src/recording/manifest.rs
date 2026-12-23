//! The recording manifest (`recording.json`, written by the shell and the core) and the folders a crash left behind.
use super::state::{SourceKind, Voice};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

/// Where recordings live, relative to the project folder.
pub const RECORDINGS_DIR: &str = "media/recordings";
pub const MANIFEST: &str = "recording.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestSource {
    pub kind: SourceKind,
    /// File name inside the recording's folder.
    pub file: String,
    pub mime: String,
    /// MediaRecorder start time on the recorder's clock (ms); unknown until the first chunk.
    pub start_ms: Option<f64>,
    /// Epoch ms at which the file's first sound was made (a voice: its microphone's own delay taken off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<f64>,
    pub bytes: u64,
    pub ended_early: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    /// Always 1.
    pub version: u32,
    pub id: String,
    /// `recording`, `stopped` or `done`.
    pub state: String,
    /// Epoch ms.
    pub started_at: i64,
    /// Minutes east of UTC at the start (the core has no time zone database).
    pub utc_offset_min: i32,
    pub sources: Vec<ManifestSource>,
    /// The sequence it was started for (recovery places it there unless asked otherwise); none in older manifests:
    /// the main sequence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<String>,
    /// Whether it was to go on the timeline (`Put on the timeline`); none in older manifests: yes. Recovery's
    /// "Put it on the timeline" places it either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<bool>,
    /// A voice recorded while the timeline played: where it goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<Voice>,
}

impl Manifest {
    /// A voice's frame, and how much of the file (ms) was recorded before the timeline played: the clip begins after it.
    pub fn voice_place(&self) -> Option<(i64, f64)> {
        let v = self.voice?;
        let captured = self
            .sources
            .iter()
            .find(|s| s.kind == SourceKind::Mic)?
            .captured_at;
        let before = match (v.played_at, captured) {
            (Some(p), Some(c)) => (p - c).max(0.0),
            _ => 0.0,
        };
        Some((v.at, before))
    }
}

/// A recording folder whose manifest says it never finished (`GET /api/recovery`'s `recordings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Interrupted {
    /// The folder name.
    pub id: String,
    /// Project-relative folder.
    pub dir: String,
    pub started_at: i64,
    pub sources: Vec<SourceKind>,
    pub bytes: u64,
    /// `recording` (a recorder may still be capturing it) or `stopped`. Not sent.
    #[serde(skip)]
    pub state: String,
    /// The manifest's recording id. Not sent.
    #[serde(skip)]
    pub recording_id: String,
}

/// (year, month, day, seconds into the day) of an epoch-ms instant shifted by a UTC offset.
fn civil(epoch_ms: i64, utc_offset_min: i32) -> (i64, i64, i64, i64) {
    let secs = epoch_ms.div_euclid(1000) + i64::from(utc_offset_min) * 60;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    // Days since 1970-01-01 to a civil date (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, sod)
}

/// `2026-12-09_14-32-05`: the local time, as a folder name.
pub fn folder_name(epoch_ms: i64, utc_offset_min: i32) -> String {
    let (y, m, d, s) = civil(epoch_ms, utc_offset_min);
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

/// `14:32`: the local time of day.
pub fn local_hm(epoch_ms: i64, utc_offset_min: i32) -> String {
    let (_, _, _, s) = civil(epoch_ms, utc_offset_min);
    format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
}

/// The file a voice take is kept as, `Voice 11-49-16.webm`: several lie on one timeline, and in Media, each by its name.
/// `file` is the name any other source would get.
pub fn voice_file(m: &Manifest, file: &str) -> String {
    let (_, _, _, s) = civil(m.started_at, m.utc_offset_min);
    let ext = file.rsplit_once('.').map_or("webm", |(_, e)| e);
    format!(
        "Voice {:02}-{:02}-{:02}.{ext}",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

/// Creates `media/recordings/<name>` (or `<name>-2`, `-3`...) and returns it project-relative.
pub fn new_folder(project: &Path, name: &str) -> io::Result<String> {
    std::fs::create_dir_all(project.join(RECORDINGS_DIR))?;
    for n in 1u32.. {
        let leaf = if n == 1 {
            name.to_string()
        } else {
            format!("{name}-{n}")
        };
        let rel = format!("{RECORDINGS_DIR}/{leaf}");
        match std::fs::create_dir(project.join(&rel)) {
            Ok(()) => return Ok(rel),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

pub fn read(dir: &Path) -> io::Result<Manifest> {
    let text = std::fs::read_to_string(dir.join(MANIFEST))?;
    serde_json::from_str(&text).map_err(io::Error::other)
}

/// Writes `recording.json` whole ([`ovs_disk::write_whole`]).
pub fn write(dir: &Path, m: &Manifest) -> io::Result<()> {
    let text = serde_json::to_string_pretty(m).map_err(io::Error::other)?;
    ovs_disk::write_whole(&dir.join(MANIFEST), text)
}

/// Whether the folder's manifest says `recording` (no readable manifest: no).
pub fn says_recording(dir: &Path) -> bool {
    read(dir).is_ok_and(|m| m.state == "recording")
}

/// Removes a recording folder that holds nothing recorded: only `recording.json`, its `.tmp`, and empty files (the
/// disk is the record: the manifest's byte counts may lag). Anything else (a file with bytes, a folder) keeps it.
/// Returns whether it was removed.
pub fn remove_if_unused(folder: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    for e in entries {
        let Ok(e) = e else { return false };
        let Ok(meta) = e.metadata() else { return false };
        if !meta.is_file() {
            return false;
        }
        let name = e.file_name();
        let name = name.to_string_lossy();
        let ours = name
            .strip_prefix(MANIFEST)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with(".tmp"));
        if !ours && meta.len() > 0 {
            return false;
        }
    }
    std::fs::remove_dir_all(folder).is_ok()
}

/// Folders whose manifest says `recording` or `stopped`, minus `active` (a project-relative folder), newest first.
pub fn interrupted(project: &Path, active: Option<&str>) -> Vec<Interrupted> {
    let Ok(entries) = std::fs::read_dir(project.join(RECORDINGS_DIR)) else {
        return vec![];
    };
    let mut out: Vec<Interrupted> = entries
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            let dir = format!("{RECORDINGS_DIR}/{id}");
            if active == Some(dir.as_str()) {
                return None;
            }
            let m = read(&e.path()).ok()?;
            if m.state != "recording" && m.state != "stopped" {
                return None;
            }
            Some(Interrupted {
                id,
                dir,
                started_at: m.started_at,
                sources: m.sources.iter().map(|s| s.kind).collect(),
                bytes: m.sources.iter().map(|s| s.bytes).sum(),
                state: m.state.clone(),
                recording_id: m.id.clone(),
            })
        })
        .collect();
    out.sort_by(|a, b| b.started_at.cmp(&a.started_at).then(b.id.cmp(&a.id)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::random_uuid;
    use std::path::PathBuf;

    fn temp_project() -> PathBuf {
        let p = std::env::temp_dir()
            .join(format!("ovs-rec-{}", random_uuid()))
            .join("녹화 테스트 프로젝트");
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn manifest(id: &str, state: &str, started_at: i64) -> Manifest {
        Manifest {
            version: 1,
            id: id.into(),
            state: state.into(),
            started_at,
            utc_offset_min: 540,
            sources: vec![ManifestSource {
                kind: SourceKind::Screen,
                file: "screen.webm".into(),
                mime: "video/webm".into(),
                start_ms: Some(12.5),
                captured_at: None,
                bytes: 100,
                ended_early: false,
            }],
            sequence: None,
            timeline: None,
            voice: None,
        }
    }

    fn make(project: &Path, name: &str, state: &str, at: i64) -> String {
        let rel = new_folder(project, name).unwrap();
        write(&project.join(&rel), &manifest(name, state, at)).unwrap();
        rel
    }

    #[test]
    fn a_voices_clip_begins_when_the_timeline_did() {
        let mut m = manifest("v", "stopped", 0);
        assert_eq!(m.voice_place(), None);
        m.voice = Some(Voice {
            at: 90,
            played_at: Some(5_250.0),
        });
        // Not the mic's file.
        assert_eq!(m.voice_place(), None);
        m.sources[0].kind = SourceKind::Mic;
        // The mic's own time is not known: the file's start.
        assert_eq!(m.voice_place(), Some((90, 0.0)));
        m.sources[0].captured_at = Some(5_000.0);
        assert_eq!(m.voice_place(), Some((90, 250.0)));
        m.sources[0].captured_at = Some(5_300.0);
        assert_eq!(m.voice_place(), Some((90, 0.0)));
        // As the shell writes it.
        let v: Manifest = serde_json::from_value(serde_json::json!({
            "version": 1, "id": "x", "state": "stopped", "startedAt": 1, "utcOffsetMin": 0,
            "sources": [{ "kind": "mic", "file": "mic.rec.webm", "mime": "audio/webm", "startMs": 3.5, "capturedAt": 100.5, "bytes": 1, "endedEarly": false }],
            "sequence": "s", "timeline": true, "voice": { "at": 12, "playedAt": 200.5 }
        }))
        .unwrap();
        assert_eq!(v.voice_place(), Some((12, 100.0)));
    }

    #[test]
    fn folder_names_do_not_collide() {
        let p = temp_project();
        let a = new_folder(&p, "2026-12-09_14-32-05").unwrap();
        let b = new_folder(&p, "2026-12-09_14-32-05").unwrap();
        assert_eq!(a, "media/recordings/2026-12-09_14-32-05");
        assert_eq!(b, "media/recordings/2026-12-09_14-32-05-2");
        assert!(p.join(&a).is_dir() && p.join(&b).is_dir());
    }

    #[test]
    fn local_time_names() {
        // 2026-12-09 05:32:05 UTC = 14:32:05 at +09:00.
        let ms = 1_796_794_325_000;
        assert_eq!(folder_name(ms, 540), "2026-12-09_14-32-05");
        assert_eq!(local_hm(ms, 540), "14:32");
        assert_eq!(folder_name(ms, 0), "2026-12-09_05-32-05");
        // 23:30 UTC on the 9th is already the 10th at +09:00, and still the 9th at -05:00.
        let late = 1_796_859_000_000;
        assert_eq!(folder_name(late, 540), "2026-12-10_08-30-00");
        assert_eq!(folder_name(late, -300), "2026-12-09_18-30-00");
        // Before 1970 and a leap day.
        assert_eq!(folder_name(-1000, 0), "1969-12-31_23-59-59");
        assert_eq!(folder_name(1_709_164_800_000, 0), "2024-02-29_00-00-00");
        assert_eq!(local_hm(1_709_164_800_000 - 60_000, 0), "23:59");
    }

    #[test]
    fn manifest_round_trips() {
        let p = temp_project();
        let m = manifest("a", "recording", 5);
        write(&p, &m).unwrap();
        let mut left = std::fs::read_dir(&p).unwrap().flatten();
        assert!(!left.any(|e| e.path().extension().is_some_and(|x| x == "tmp")));
        let text = std::fs::read_to_string(p.join(MANIFEST)).unwrap();
        for key in ["startedAt", "utcOffsetMin", "startMs", "endedEarly"] {
            assert!(text.contains(key), "{key} in {text}");
        }
        assert_eq!(read(&p).unwrap(), m);
    }

    #[test]
    fn interrupted_lists_recording_and_stopped_not_done_or_active() {
        let p = temp_project();
        let a = make(&p, "a", "recording", 100);
        let _done = make(&p, "b", "done", 200);
        let c = make(&p, "c", "stopped", 300);
        let active = make(&p, "d", "recording", 400);
        let junk = new_folder(&p, "junk").unwrap();
        std::fs::write(p.join(&junk).join(MANIFEST), "not json").unwrap();
        let list = interrupted(&p, Some(&active));
        let ids: Vec<_> = list.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["c", "a"]);
        assert_eq!(list[0].dir, c);
        assert_eq!(list[1].dir, a);
        assert_eq!(list[0].sources, [SourceKind::Screen]);
        assert_eq!(list[0].bytes, 100);
        assert_eq!(interrupted(&p, None).len(), 3);
    }

    #[test]
    fn only_a_folder_with_nothing_recorded_is_removed() {
        let p = temp_project();
        let empty = p.join(new_folder(&p, "empty").unwrap());
        assert!(remove_if_unused(&empty));
        assert!(!empty.exists());
        // The shell's initial manifest and empty files: nothing recorded.
        let initial = p.join(new_folder(&p, "initial").unwrap());
        let mut m = manifest("initial", "recording", 1);
        m.sources[0].bytes = 0;
        write(&initial, &m).unwrap();
        std::fs::write(initial.join("screen.rec.webm"), b"").unwrap();
        assert!(remove_if_unused(&initial));
        assert!(!initial.exists());
        // The disk decides, not the manifest's (lagging) byte counts.
        let counted = p.join(new_folder(&p, "counted").unwrap());
        write(&counted, &manifest("counted", "recording", 1)).unwrap();
        std::fs::write(counted.join("screen.rec.webm"), b"").unwrap();
        assert!(remove_if_unused(&counted));
        // Bytes in any file, or a folder, keep it.
        let kept = p.join(new_folder(&p, "kept").unwrap());
        write(&kept, &m).unwrap();
        std::fs::write(kept.join("screen.rec.webm"), b"x").unwrap();
        assert!(!remove_if_unused(&kept));
        let nested = p.join(new_folder(&p, "nested").unwrap());
        std::fs::create_dir(nested.join("x")).unwrap();
        assert!(!remove_if_unused(&nested));
        assert!(kept.is_dir() && nested.is_dir());
    }
}
