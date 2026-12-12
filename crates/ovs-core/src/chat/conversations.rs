//! The in-app agent's conversations, kept as files in OVS's home (spec: 2026-12-08-agent-conversations-design.md):
//! `<home>/chats/<project id>/` (or `<home>/chats/desk/` for the welcome screen) holds one `<id>.json` per conversation
//! (the transcript and the agent's session id) and `index.json` (the list: title, times, agent, message count, and
//! which one is open). Writes go through a temp file and a rename. Nothing here fails the caller's work: a broken index
//! is rebuilt from the files, and a conversation is never dropped because its index entry is missing.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ChatEntry, EntryRole};

/// Whose conversations: a project's, or the welcome screen's (no project open).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Project(String),
    Desk,
}

/// One conversation in the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMeta {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    /// The agent setting it was held with (`claude`, `codex`, `custom`); `None` before the first message.
    pub agent: Option<String>,
    pub entries: usize,
}

/// A scope's list: newest used first, and the open one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    pub current: Option<String>,
    pub conversations: Vec<ConversationMeta>,
}

/// One conversation's file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub session_id: Option<String>,
    pub entries: Vec<ChatEntry>,
}

/// The title of a conversation with no message from the user yet (the studio shows its own words for it).
pub const UNTITLED: &str = "New conversation";
const TITLE_CHARS: usize = 60;
const INDEX: &str = "index.json";

/// Only safe characters in file and folder names (as the old single-file layout did).
fn safe(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// An id made only of the characters [`safe`] keeps (so it is never a path).
pub fn is_plain_id(id: &str) -> bool {
    !id.is_empty() && safe(id) == id
}

pub fn folder(home: &Path, scope: &Scope) -> PathBuf {
    let chats = home.join("chats");
    match scope {
        Scope::Project(id) => chats.join(safe(id)),
        Scope::Desk => chats.join("desk"),
    }
}

fn file(home: &Path, scope: &Scope, id: &str) -> PathBuf {
    folder(home, scope).join(format!("{}.json", safe(id)))
}

/// A new conversation's id: time-ordered, safe characters.
pub fn new_id() -> String {
    format!("c{:013}{:04x}", crate::jobs::now_ms(), fastrand::u16(..))
}

/// The first message the user wrote, on one line, cut at 60 characters.
pub fn title_of(entries: &[ChatEntry]) -> String {
    let Some(first) = entries.iter().find(|e| e.role == EntryRole::User) else {
        return UNTITLED.to_string();
    };
    let line = first.text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return UNTITLED.to_string();
    }
    if line.chars().count() <= TITLE_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(TITLE_CHARS).collect();
    cut.push('…');
    cut
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

fn modified_iso(path: &Path) -> String {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map(ovs_project::history::iso_of)
        .unwrap_or_else(|_| ovs_project::history::now_iso())
}

fn read_kept(path: &Path) -> Option<Kept> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    Some(Kept {
        session_id: v["sessionId"].as_str().map(str::to_string),
        // Entries this build cannot read (another build's file): not this conversation as empty, which the next save
        // would write over.
        entries: serde_json::from_value(v["entries"].clone()).ok()?,
    })
}

fn meta_of(id: &str, kept: &Kept, at: String) -> ConversationMeta {
    ConversationMeta {
        id: id.to_string(),
        title: title_of(&kept.entries),
        created_at: kept
            .entries
            .first()
            .map(|e| e.at.clone())
            .unwrap_or_else(|| at.clone()),
        updated_at: at,
        agent: None,
        entries: kept.entries.len(),
    }
}

fn write_index(home: &Path, scope: &Scope, idx: &Index) -> std::io::Result<()> {
    let text = serde_json::to_string(idx).map_err(std::io::Error::other)?;
    write_atomic(&folder(home, scope).join(INDEX), &text)
}

/// The old layout: one `<home>/chats/<project id>.json` per project. Copied into the folder as its first conversation;
/// the old file goes only once the new ones are written.
fn migrate(home: &Path, scope: &Scope) {
    let Scope::Project(pid) = scope else { return };
    let old = home.join("chats").join(format!("{}.json", safe(pid)));
    if !old.is_file() {
        return;
    }
    // A fixed id: a migration cut short and run again writes the same file, not a second copy.
    let id = "c0000000000000old".to_string();
    // Already moved (and maybe continued since): the old file only goes, it never overwrites the conversation.
    if file(home, scope, &id).is_file() {
        let _ = std::fs::remove_file(&old);
        return;
    }
    let Some(kept) = read_kept(&old) else { return };
    if kept.entries.is_empty() {
        let _ = std::fs::remove_file(&old);
        return;
    }
    let dir = folder(home, scope);
    if std::fs::create_dir_all(&dir).is_err() || !dir.is_dir() {
        return;
    }
    let at = modified_iso(&old);
    let mut idx = read_index(home, scope);
    let text = match serde_json::to_string(&kept) {
        Ok(t) => t,
        Err(_) => return,
    };
    if write_atomic(&file(home, scope, &id), &text).is_err() {
        return;
    }
    idx.conversations.retain(|c| c.id != id);
    idx.conversations.push(meta_of(&id, &kept, at));
    idx.current = Some(id);
    if write_index(home, scope, &idx).is_ok() {
        let _ = std::fs::remove_file(&old);
    }
}

/// The index as written, repaired against the files: entries whose file is gone are dropped; files with no entry are
/// added (title and count from the file, time from its modified time).
fn read_index(home: &Path, scope: &Scope) -> Index {
    read_index_checked(home, scope).0
}

/// The index, and whether it had to be repaired (so the repair is written back once, not redone on every read).
fn read_index_checked(home: &Path, scope: &Scope) -> (Index, bool) {
    let dir = folder(home, scope);
    let text = std::fs::read_to_string(dir.join(INDEX)).ok();
    let parsed: Option<Index> = text.as_deref().and_then(|t| serde_json::from_str(t).ok());
    let mut repaired = text.is_some() && parsed.is_none();
    let mut idx = parsed.unwrap_or_default();
    let before = idx.conversations.len();
    idx.conversations
        .retain(|c| file(home, scope, &c.id).is_file());
    repaired |= idx.conversations.len() != before;
    if let Ok(read) = std::fs::read_dir(&dir) {
        for f in read.flatten() {
            let p = f.path();
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if p.extension().and_then(|e| e.to_str()) != Some("json") || stem == "index" {
                continue;
            }
            if idx.conversations.iter().any(|c| c.id == stem) {
                continue;
            }
            if let Some(kept) = read_kept(&p)
                && !kept.entries.is_empty()
            {
                idx.conversations
                    .push(meta_of(stem, &kept, modified_iso(&p)));
                repaired = true;
            }
        }
    }
    if idx
        .current
        .as_ref()
        .is_some_and(|c| !idx.conversations.iter().any(|x| &x.id == c))
    {
        idx.current = None;
        repaired = true;
    }
    idx.conversations
        .sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    (idx, repaired)
}

/// The scope's list (migrating the old single file first). Never fails. A repaired index is written back.
pub fn load_index(home: &Path, scope: &Scope) -> Index {
    migrate(home, scope);
    let (idx, repaired) = read_index_checked(home, scope);
    if repaired {
        let _ = write_index(home, scope, &idx);
    }
    idx
}

pub fn load(home: &Path, scope: &Scope, id: &str) -> Option<Kept> {
    read_kept(&file(home, scope, id))
}

/// Writes a conversation and its index entry, and makes it the open one; returns the index as written. A conversation
/// with no entries is not written (`None`).
pub fn save(
    home: &Path,
    scope: &Scope,
    id: &str,
    kept: &Kept,
    agent: Option<&str>,
) -> std::io::Result<Option<Index>> {
    if kept.entries.is_empty() {
        return Ok(None);
    }
    let text = serde_json::to_string(kept).map_err(std::io::Error::other)?;
    write_atomic(&file(home, scope, id), &text)?;
    let mut idx = read_index(home, scope);
    let now = ovs_project::history::now_iso();
    match idx.conversations.iter_mut().find(|c| c.id == id) {
        Some(c) => {
            c.title = title_of(&kept.entries);
            c.updated_at = now;
            c.entries = kept.entries.len();
            if let Some(a) = agent {
                c.agent = Some(a.to_string());
            }
        }
        None => {
            let mut m = meta_of(id, kept, now);
            m.agent = agent.map(str::to_string);
            idx.conversations.push(m);
        }
    }
    idx.current = Some(id.to_string());
    idx.conversations
        .sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    write_index(home, scope, &idx)?;
    Ok(Some(idx))
}

/// Which conversation is open (`None`: a new, unsaved one).
pub fn set_current(home: &Path, scope: &Scope, id: Option<&str>) -> std::io::Result<()> {
    let mut idx = read_index(home, scope);
    if idx.current.as_deref() == id {
        return Ok(());
    }
    idx.current = id.map(str::to_string);
    write_index(home, scope, &idx)
}

pub fn delete(home: &Path, scope: &Scope, id: &str) -> std::io::Result<()> {
    // The list's own file is never a conversation.
    if safe(id) == "index" {
        return Ok(());
    }
    let f = file(home, scope, id);
    if f.exists() {
        std::fs::remove_file(&f)?;
    }
    let mut idx = read_index(home, scope);
    idx.conversations.retain(|c| c.id != id);
    if idx.current.as_deref() == Some(id) {
        idx.current = None;
    }
    write_index(home, scope, &idx)
}
