//! The session file tells local clients (MCP server, CLI, the desktop shell) where the running core is
//! (port of `session.ts`): `<OVS home>/session.json` = `{ port, token, pid }`, plus an additive
//! `version` (the writing core's [`crate::VERSION`]; absent in files written by older cores).
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    /// The writing core's version; `None` for a core older than this field (then not written at all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// `~/.ovs`, overridable with env `OVS_HOME` (non-empty).
pub fn ovs_home() -> PathBuf {
    match std::env::var_os("OVS_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => std::env::home_dir().unwrap_or_default().join(".ovs"),
    }
}

pub fn session_file(home: &Path) -> PathBuf {
    home.join("session.json")
}

/// Writes a temp file in the same folder (new, private: mode 0600 on Unix) and renames it over `session.json`, so
/// readers never see a half-written file and an existing `session.json` (or whatever it links to) is never rewritten
/// in place. Blocking.
pub fn write_session(home: &Path, s: &Session) -> io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(home)?;
    let text = serde_json::to_string_pretty(s).map_err(io::Error::other)?;
    let tmp = home.join(format!(
        ".session.json.{}.{:016x}.tmp",
        std::process::id(),
        fastrand::u64(..)
    ));
    let mut opts = std::fs::OpenOptions::new();
    // Flushed: below. Its own, not `ovs_disk`'s, for a file only its owner may read from the start.
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = opts.open(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    // Flushed: above.
    let done = written.and_then(|()| std::fs::rename(&tmp, session_file(home)));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// `None` when absent or unreadable. Blocking.
pub fn read_session(home: &Path) -> Option<Session> {
    let text = std::fs::read_to_string(session_file(home)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Removes the session file only if it is still ours (another core may have replaced it). Blocking.
pub fn remove_session(home: &Path, token: &str) -> io::Result<()> {
    if let Some(s) = read_session(home)
        && s.token != token
    {
        return Ok(());
    }
    match std::fs::remove_file(session_file(home)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
