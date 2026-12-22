//! Crash reports, kept on this computer only: `<OVS home>/crashes/<id>.json` (newest [`MAX_REPORTS`] kept).
//!
//! Two ways a crash is caught:
//! - a Rust panic in the core: the panic hook ([`install_panic_hook`], the `ovs core` command only) writes a report
//!   with the message, where it happened and a backtrace;
//! - anything else that kills the core (a native crash, the process killed, the PC losing power): each running core
//!   holds an OS lock on its marker in `<OVS home>/running`. The OS drops the lock when the process ends however it
//!   ends, so the next core to start finds a marker nobody holds and reports an unclean exit. A clean shutdown removes
//!   its marker.
//!
//! Beside its marker a core notes what it starts (`.started`, [`ovs_media::started`]); the next one ends what a dead
//! core left running.
//!
//! The marker also carries what the core was doing (open project, running jobs: [`Session::note`]), which goes into
//! either kind of report. The desktop shell writes window crashes into the same folder with the same shape.
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const MAX_REPORTS: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashReport {
    pub id: String,
    /// `core-panic`, `unclean-exit`, `core-exit` (the shell saw its core die) or `window` (the studio window died).
    pub kind: String,
    pub at: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backtrace: Option<String>,
    /// What was going on: `project`, `jobs`, `pid`, ...
    #[serde(default)]
    pub context: Map<String, Value>,
    #[serde(default)]
    pub seen: bool,
}

impl CrashReport {
    pub fn new(kind: &str, message: impl Into<String>) -> CrashReport {
        let at = ovs_project::history::now_iso();
        CrashReport {
            id: format!(
                "{}-{kind}-{}",
                at.replace([':', '.'], "-"),
                &crate::jobs::random_uuid()[..8]
            ),
            kind: kind.to_string(),
            at,
            version: crate::VERSION.to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            message: message.into(),
            location: None,
            backtrace: None,
            context: Map::new(),
            seen: false,
        }
    }
}

pub fn crashes_dir(home: &Path) -> PathBuf {
    home.join("crashes")
}

fn report_file(home: &Path, id: &str) -> PathBuf {
    crashes_dir(home).join(format!("{id}.json"))
}

/// Writes `r` and drops the oldest reports beyond [`MAX_REPORTS`]. Blocking.
pub fn write_report(home: &Path, r: &CrashReport) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(crashes_dir(home))?;
    let file = report_file(home, &r.id);
    ovs_disk::write_whole(&file, serde_json::to_vec_pretty(r)?)?;
    let all = list_reports(home);
    for old in all.iter().skip(MAX_REPORTS) {
        let _ = std::fs::remove_file(report_file(home, &old.id));
    }
    Ok(file)
}

/// Every readable report, newest first. Blocking.
pub fn list_reports(home: &Path) -> Vec<CrashReport> {
    let Ok(dir) = std::fs::read_dir(crashes_dir(home)) else {
        return Vec::new();
    };
    let mut out: Vec<CrashReport> = dir
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .collect();
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
    out
}

/// The report as JSON plus `file` (its path, for "Show in folder").
pub fn report_json(home: &Path, r: &CrashReport) -> Value {
    let mut v = json!(r);
    v["file"] = json!(report_file(home, &r.id).to_string_lossy());
    v
}

/// Marks a report seen (the studio stops showing it). False when there is no such report. Blocking.
pub fn mark_seen(home: &Path, id: &str) -> bool {
    if id.contains(['/', '\\']) || id.contains("..") {
        return false;
    }
    let file = report_file(home, id);
    let Some(mut r) = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice::<CrashReport>(&b).ok())
    else {
        return false;
    };
    r.seen = true;
    serde_json::to_vec_pretty(&r)
        .ok()
        .is_some_and(|b| ovs_disk::write_whole(&file, b).is_ok())
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Marker {
    pid: u32,
    started_at: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    context: Map<String, Value>,
}

/// This core's running marker (locked while the core lives) and what it is doing.
pub struct Session {
    home: PathBuf,
    path: PathBuf,
    inner: Mutex<(Option<File>, Marker)>,
    /// Reports written at start for cores that died before this one.
    pub found: Vec<CrashReport>,
    /// Other cores running on the same home when this one started (their markers were locked, or could not be
    /// opened): work of theirs may be in progress there.
    pub others_running: usize,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").field("path", &self.path).finish()
    }
}

/// The ending of a marker being made (created and locked, not yet renamed to `.json`).
const STARTING: &str = ".json.new";
/// How long a marker may stay [`STARTING`] before it is taken for a start that died.
const STARTING_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// Reports cores that died without shutting down (their markers are no longer locked), then writes and locks this
/// core's own marker. Blocking.
pub fn begin_session(home: &Path) -> std::io::Result<Session> {
    let running = home.join("running");
    std::fs::create_dir_all(&running)?;
    let panicked: Vec<u32> = list_reports(home)
        .iter()
        .filter(|r| r.kind == "core-panic")
        .filter_map(|r| r.context.get("pid").and_then(Value::as_u64))
        .map(|p| p as u32)
        .collect();
    let mut found = Vec::new();
    let mut others_running = 0;
    for e in std::fs::read_dir(&running)?.flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().ends_with(STARTING) {
            // Another core starting (its marker is renamed to `.json` once locked): running. One that stayed this way
            // for a minute, unlocked, is a start that died between the two steps: it goes.
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age >= STARTING_FOR);
            let unlocked = old
                && File::options()
                    .read(true)
                    .write(true)
                    .open(&p)
                    .is_ok_and(|f| f.try_lock().is_ok());
            if unlocked {
                let _ = std::fs::remove_file(&p);
            } else {
                others_running += 1;
            }
            continue;
        }
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Ok(mut f) = File::options().read(true).write(true).open(&p) else {
            others_running += 1; // cannot tell: counted as running
            continue;
        };
        if f.try_lock().is_err() {
            others_running += 1;
            continue; // a live core holds it
        }
        // Read through the locking handle: Windows refuses other handles while the lock is held.
        let mut bytes = Vec::new();
        let marker: Option<Marker> = std::io::Read::read_to_end(&mut f, &mut bytes)
            .ok()
            .and_then(|_| serde_json::from_slice(&bytes).ok());
        let _ = f.unlock();
        drop(f);
        let _ = std::fs::remove_file(&p);
        // What it had started and could not end any more (Chrome, ffmpeg, the engine).
        ovs_media::started::end_left(&p.with_extension("started"));
        let Some(m) = marker else { continue };
        if m.pid != std::process::id() {
            ovs_render::scene::clear_left_of(m.pid);
        }
        if panicked.contains(&m.pid) {
            continue; // its panic hook already wrote the report
        }
        let mut r = CrashReport::new(
            "unclean-exit",
            "Open VFX Studio's core closed unexpectedly (it was not shut down).",
        );
        r.context = m.context;
        r.context.insert("pid".into(), json!(m.pid));
        r.context.insert("startedAt".into(), json!(m.started_at));
        if !m.version.is_empty() {
            r.version = m.version;
        }
        if write_report(home, &r).is_ok() {
            found.push(r);
        }
    }
    // Made under a name no other core reads as a marker, locked, then renamed: a `.json` marker is always locked
    // while its core lives, so a core starting beside this one never takes it for a dead core's and removes it.
    let name = format!(
        "{}-{}",
        std::process::id(),
        &crate::jobs::random_uuid()[..8]
    );
    let path = running.join(format!("{name}.json"));
    let starting = running.join(format!("{name}{STARTING}"));
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&starting)?;
    file.lock()?;
    // Not flushed: it only says this core runs; whatever is left of it means the core died.
    if let Err(e) = std::fs::rename(&starting, &path) {
        let _ = file.unlock();
        drop(file);
        let _ = std::fs::remove_file(&starting);
        return Err(e);
    }
    let marker = Marker {
        pid: std::process::id(),
        started_at: ovs_project::history::now_iso(),
        version: crate::VERSION.to_string(),
        context: Map::new(),
    };
    let s = Session {
        home: home.to_path_buf(),
        path,
        inner: Mutex::new((Some(file), marker)),
        found,
        others_running,
    };
    s.rewrite();
    Ok(s)
}

impl Session {
    /// Whether another core runs on this home now. Blocking.
    pub fn others_now(&self) -> bool {
        let Ok(dir) = std::fs::read_dir(self.home.join("running")) else {
            return false;
        };
        dir.flatten().map(|e| e.path()).any(|p| {
            let name = p.to_string_lossy();
            p != self.path
                && (name.ends_with(STARTING) || name.ends_with(".json"))
                && match File::options().read(true).write(true).open(&p) {
                    Ok(f) => f.try_lock().is_err(),
                    Err(e) => e.kind() != std::io::ErrorKind::NotFound,
                }
        })
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Where this core notes what it starts, beside its marker.
    pub fn started_file(&self) -> PathBuf {
        self.path.with_extension("started")
    }

    /// Records what the core is doing (`project`, `jobs`, ...); `Value::Null` removes the key. Blocking (tiny write).
    pub fn note(&self, key: &str, value: Value) {
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if value.is_null() {
                g.1.context.remove(key);
            } else {
                g.1.context.insert(key.to_string(), value);
            }
        }
        self.rewrite();
    }

    pub fn context(&self) -> Map<String, Value> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .context
            .clone()
    }

    fn rewrite(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(bytes) = serde_json::to_vec(&g.1) else {
            return;
        };
        if let Some(f) = g.0.as_mut() {
            // Through the locking handle: other handles may not write a locked file on Windows.
            let _ = f
                .seek(SeekFrom::Start(0))
                .and_then(|_| f.set_len(0))
                .and_then(|_| f.write_all(&bytes))
                .and_then(|_| f.flush());
        }
    }

    /// A clean shutdown: unlock and remove the marker, so the next start does not report a crash.
    pub fn end(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = g.0.take() {
            let _ = f.unlock();
            drop(f);
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_file(self.started_file());
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Dropped without `end` (a test, an early return): the lock goes with the handle, which is what a crash
        // looks like. Only `end` removes the marker.
    }
}

static PANIC_SESSION: OnceLock<Arc<Session>> = OnceLock::new();

/// Writes a `core-panic` report for any panic in this process (the `ovs core` command; tests leave it off). The
/// default hook still runs after it.
pub fn install_panic_hook(session: Arc<Session>) {
    if PANIC_SESSION.set(session).is_err() {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(s) = PANIC_SESSION.get() {
            let message = info
                .payload()
                .downcast_ref::<&str>()
                .map(|m| m.to_string())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".to_string());
            let mut r = CrashReport::new("core-panic", message);
            r.location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
            r.backtrace = Some(std::backtrace::Backtrace::force_capture().to_string());
            r.context = s.context();
            r.context.insert("pid".into(), json!(std::process::id()));
            r.context.insert(
                "thread".into(),
                json!(std::thread::current().name().unwrap_or("unnamed")),
            );
            let _ = write_report(s.home(), &r);
        }
        previous(info);
    }));
}
