//! Project folder persistence: port of `packages/project/src/store.ts`. Blocking file IO (the server calls it
//! from `spawn_blocking`).
//!
//! Layout: project.json, sequences/<id>.json, assets/, scenes/, history/history.jsonl, history/base.json, cache/. Every
//! JSON file is written to a temp file, flushed to the disk and then renamed over the target, so a crash or a power cut
//! leaves the old file; a history line is flushed before the save counts as done.
//!
//! `history/base.json` is the project as it was last opened, with the number of history entries it already holds. A
//! project or sequence file that a power cut left empty or full of zeros is put back from it by applying the entries
//! recorded since ([`Store::open`]); the damaged file stays beside it as `<name>.damaged-<time>`.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Value, json};

use crate::error::SchemaError;
use crate::history::{History, HistoryJson, HistoryRecord};
use crate::ops::{ApplyOpts, State, apply_json};
use crate::schema::{
    CreateProjectOpts, Project, SCHEMA_VERSIONS, Schema, Sequence, create_project, parse_json,
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path}: {message}")]
    Json { path: PathBuf, message: String },
    #[error("{path}: {source}")]
    Schema { path: PathBuf, source: SchemaError },
    /// A history.jsonl line is not valid JSON (and is not the torn last line), or is not a valid record.
    #[error("history.jsonl line {line} is corrupt: {message}")]
    CorruptHistory { line: usize, message: String },
    /// The project was saved by a later OVS, in a version this one does not read.
    #[error(
        "{path} was made with a newer Open VFX Studio (project schema {schema}). Update Open VFX Studio to open it."
    )]
    Newer { path: PathBuf, schema: i64 },
    /// A project or sequence file holds nothing (as a power cut leaves it), and the history could not put it back.
    #[error(
        "{path} is damaged: {what}. A power cut can do this. The project's history could not put it back ({why}), so \
         the file was left as it is."
    )]
    Damaged {
        path: PathBuf,
        what: &'static str,
        why: String,
    },
}

type R<T> = Result<T, StoreError>;

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// A loaded project folder.
#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub state: State,
    pub history: History,
    /// The damaged files [`Store::open`] put back.
    pub restored: Vec<Restored>,
}

/// A damaged file that was put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Restored {
    pub file: PathBuf,
    /// The damaged file, kept beside it.
    pub kept: PathBuf,
    pub to: RestoredTo,
}

/// How far a damaged file was put back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RestoredTo {
    /// To the last edit in the history.
    LastSave,
    /// The history since the project was last opened was lost too: to what it was then.
    LastOpened,
}

/// What a file that is not whole JSON holds instead, when nobody could have written it so: nothing, zeros, or a part.
fn damage(bytes: &[u8]) -> Option<&'static str> {
    if bytes.trim_ascii().is_empty() {
        return Some("it is empty");
    }
    if bytes.iter().all(|b| *b == 0) {
        return Some("it holds only zeros");
    }
    if bytes.contains(&0) {
        return Some("a part of it is zeros");
    }
    let text = String::from_utf8_lossy(bytes);
    serde_json::from_str::<serde::de::IgnoredAny>(text.trim_start_matches('\u{feff}'))
        .is_err_and(|e| e.is_eof())
        .then_some("its end is missing")
}

/// Fault injection for tests (the TS `__testHooks`).
#[derive(Default)]
pub struct TestHooks {
    /// Runs after a temp file is written and before it is renamed over `target`; an error aborts the write.
    #[allow(clippy::type_complexity)]
    pub before_rename: Option<Box<dyn Fn(&Path) -> io::Result<()> + Send + Sync>>,
    /// Makes the next history append write only this many bytes and then fail.
    pub fail_append_after: Option<usize>,
}

/// A project folder.
pub struct Store {
    dir: PathBuf,
    #[doc(hidden)]
    pub hooks: TestHooks,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Store {
            dir: dir.into(),
            hooks: TestHooks::default(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn seq_file(&self, id: &str) -> PathBuf {
        self.dir.join("sequences").join(format!("{id}.json"))
    }
    fn history_log(&self) -> PathBuf {
        self.dir.join("history").join("history.jsonl")
    }
    fn base_file(&self) -> PathBuf {
        self.dir.join("history").join("base.json")
    }
    fn legacy_history(&self) -> PathBuf {
        self.dir.join("history").join("history.json")
    }

    fn mkdir(&self, sub: &str) -> R<()> {
        let p = self.dir.join(sub);
        fs::create_dir_all(&p).map_err(io_err(&p))
    }

    fn write_text_atomic(&self, file: &Path, text: &[u8]) -> R<()> {
        ovs_disk::write_whole_then(file, text, || match &self.hooks.before_rename {
            Some(hook) => hook(file),
            None => Ok(()),
        })
        .map_err(io_err(file))
    }

    fn write_json_atomic<T: Serialize>(&self, file: &Path, data: &T) -> R<()> {
        let text = serde_json::to_vec_pretty(data).map_err(|e| StoreError::Json {
            path: file.to_path_buf(),
            message: e.to_string(),
        })?;
        self.write_text_atomic(file, &text)
    }

    /// Creates the folder layout and a new project with one sequence.
    pub fn init(&self, name: &str, opts: CreateProjectOpts) -> R<()> {
        for sub in ["sequences", "assets", "scenes", "history", "cache"] {
            self.mkdir(sub)?;
        }
        let (project, sequence) = create_project(name, opts);
        self.write_json_atomic(&self.seq_file(&sequence.id), &sequence)?;
        self.write_json_atomic(&self.dir.join("project.json"), &project)
    }

    fn read_json(path: &Path) -> R<Value> {
        let bytes = fs::read(path).map_err(io_err(path))?;
        let text = String::from_utf8_lossy(&bytes);
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
            match damage(&bytes) {
                Some(what) => StoreError::Damaged {
                    path: path.to_path_buf(),
                    what,
                    why: String::new(),
                },
                None => StoreError::Json {
                    path: path.to_path_buf(),
                    message: e.to_string(),
                },
            }
        })
    }

    fn read<T: Schema>(path: &Path) -> R<T> {
        parse_json(Self::read_json(path)?).map_err(|source| StoreError::Schema {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Opens the project: [`load`](Self::load), with damaged files put back from the history when that can be done,
    /// and the project as it is now kept as the base for the next time.
    pub fn open(&self) -> R<LoadedProject> {
        let loaded = match self.load() {
            Err(StoreError::Damaged { path, what, .. }) => {
                let restored =
                    self.restore()
                        .map_err(|why| StoreError::Damaged { path, what, why })?;
                LoadedProject {
                    restored,
                    ..self.load()?
                }
            }
            other => other?,
        };
        if let Err(e) = self.keep_base(&loaded) {
            eprintln!("warning: could not keep the project's base: {e}");
        }
        Ok(loaded)
    }

    /// Puts every damaged project and sequence file back; on an error (why it cannot be done) nothing was changed.
    fn restore(&self) -> Result<Vec<Restored>, String> {
        let history = self.load_history().map_err(|e| e.to_string())?;
        let (state, to) = self.replay(&history)?;
        let pj = self.dir.join("project.json");
        let mut bad: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        let pretty = |v: Result<Vec<u8>, serde_json::Error>| v.map_err(|e| e.to_string());
        let project = match Self::read::<Project>(&pj) {
            Ok(p) => p,
            Err(StoreError::Damaged { .. }) => {
                let p = saved_project(&state);
                bad.push((pj, pretty(serde_json::to_vec_pretty(&p))?));
                p
            }
            Err(e) => return Err(e.to_string()),
        };
        for id in &project.sequence_ids {
            let f = self.seq_file(id);
            match Self::read::<Sequence>(&f) {
                Ok(_) => {}
                Err(StoreError::Damaged { .. }) => {
                    let q = state
                        .sequences
                        .get(id)
                        .ok_or_else(|| format!("it does not hold the sequence {id}"))?;
                    bad.push((f, pretty(serde_json::to_vec_pretty(q))?));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        // Every damaged file is kept before any is replaced.
        let stamp: String = crate::history::now_iso()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let mut restored = Vec::new();
        for (file, _) in &bad {
            let mut kept = file.as_os_str().to_owned();
            kept.push(format!(".damaged-{stamp}"));
            let kept = PathBuf::from(kept);
            fs::copy(file, &kept)
                .and_then(|_| ovs_disk::flush(&kept))
                .map_err(|e| format!("the damaged file could not be kept: {e}"))?;
            restored.push(Restored {
                file: file.clone(),
                kept,
                to,
            });
        }
        for (file, text) in &bad {
            self.write_text_atomic(file, text)
                .map_err(|e| e.to_string())?;
        }
        Ok(restored)
    }

    /// The project from its base and the history entries recorded since.
    fn replay(&self, history: &History) -> Result<(State, RestoredTo), String> {
        let file = self.base_file();
        let base = Self::read_json(&file).map_err(|e| match e {
            StoreError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound => {
                "it was last opened by an older OVS, which kept no copy to start from".into()
            }
            e => e.to_string(),
        })?;
        let project: Project = parse_json(base["project"].clone()).map_err(|e| e.to_string())?;
        let sequences = base["sequences"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|q| parse_json::<Sequence>(q.clone()).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut state = State::new(project, sequences);
        let entries = history.entries();
        let held = base["entries"].as_u64().unwrap_or(0) as usize;
        let last = held.checked_sub(1).and_then(|i| entries.get(i));
        // A history that no longer reaches the base lost its end: nothing to apply, and it says so.
        if held > 0 && last.map(|e| e.id.as_str()) != base["lastEntry"].as_str() {
            return Ok((state, RestoredTo::LastOpened));
        }
        // An all-new history that is empty although the files are damaged cannot tell whether edits were lost.
        if entries.is_empty() {
            return Ok((state, RestoredTo::LastOpened));
        }
        for e in &entries[held..] {
            apply_json(&mut state, &e.actor, &e.ops, ApplyOpts::default())
                .map_err(|x| format!("its step \"{}\" does not apply: {x}", e.description))?;
        }
        Ok((state, RestoredTo::LastSave))
    }

    /// Keeps the project as it is now as the base ([`replay`](Self::replay)); nothing is written when it is the same.
    fn keep_base(&self, l: &LoadedProject) -> R<()> {
        let file = self.base_file();
        let entries = l.history.entries();
        let base = json!({
            "entries": entries.len(),
            "lastEntry": entries.last().map(|e| &e.id),
            "project": saved_project(&l.state),
            "sequences": l.state.sequences.values().collect::<Vec<_>>(),
        });
        let text = serde_json::to_vec(&base).map_err(|e| StoreError::Json {
            path: file.clone(),
            message: e.to_string(),
        })?;
        if fs::read(&file).is_ok_and(|old| old == text) {
            return Ok(());
        }
        self.write_text_atomic(&file, &text)
    }

    /// Loads project.json, its sequences and the history. `missing` is derived from whether each asset file
    /// exists (asset paths are absolute or relative to the project folder).
    pub fn load(&self) -> R<LoadedProject> {
        let file = self.dir.join("project.json");
        let json = Self::read_json(&file)?;
        // Before anything else in it: what a later version added may not even parse here.
        if let Some(schema) = json["schema"].as_i64()
            && SCHEMA_VERSIONS.iter().all(|v| schema > *v)
        {
            return Err(StoreError::Newer { path: file, schema });
        }
        let mut project: Project =
            parse_json(json).map_err(|source| StoreError::Schema { path: file, source })?;
        let mut sequences: Vec<Sequence> = Vec::with_capacity(project.sequence_ids.len());
        for id in &project.sequence_ids {
            sequences.push(Self::read(&self.seq_file(id))?);
        }
        for a in project.assets.values_mut() {
            a.missing = if self.dir.join(&a.path).exists() {
                None
            } else {
                Some(true)
            };
        }
        // `new Map(ids.map(...))`: a duplicated id keeps its first position and its last value.
        let mut map: IndexMap<String, Sequence> = IndexMap::new();
        for s in sequences {
            map.insert(s.id.clone(), s);
        }
        Ok(LoadedProject {
            state: State {
                project,
                sequences: map,
            },
            history: self.load_history()?,
            restored: Vec::new(),
        })
    }

    /// I6: history is an append-only JSON-lines log. A torn last line (crash mid-append) is cut off so the file
    /// is valid again; a complete last line without its newline gets one; a legacy history/history.json is
    /// migrated once.
    fn load_history(&self) -> R<History> {
        let file = self.history_log();
        let bytes = match fs::read(&file) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return self.migrate_legacy(),
            Err(e) => return Err(io_err(&file)(e)),
        };
        // Lines with their byte offsets; parse failures only allowed on the last non-blank line.
        let mut lines: Vec<(usize, &[u8])> = Vec::new();
        let mut start = 0;
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'\n' {
                lines.push((start, &bytes[start..i]));
                start = i + 1;
            }
        }
        if start < bytes.len() {
            lines.push((start, &bytes[start..]));
        }
        let last_content = lines.iter().rposition(|(_, l)| !l.trim_ascii().is_empty());
        let mut records = Vec::new();
        let mut torn_at: Option<usize> = None;
        for (n, (offset, line)) in lines.iter().enumerate() {
            if line.trim_ascii().is_empty() {
                continue;
            }
            // Only a JSON syntax failure on the last non-blank line is a torn append (a torn line is never a
            // complete JSON value). A complete line the record types reject is always an error and the file is
            // left as it is: truncating it would destroy a real record.
            let value = std::str::from_utf8(line)
                .map_err(|e| e.to_string())
                .and_then(|s| serde_json::from_str::<Value>(s).map_err(|e| e.to_string()));
            let value = match value {
                Ok(v) => v,
                Err(_) if Some(n) == last_content => {
                    torn_at = Some(*offset);
                    continue;
                }
                Err(message) => {
                    return Err(StoreError::CorruptHistory {
                        line: n + 1,
                        message,
                    });
                }
            };
            let record = serde_json::from_value::<HistoryRecord>(value).map_err(|e| {
                StoreError::CorruptHistory {
                    line: n + 1,
                    message: e.to_string(),
                }
            })?;
            records.push(record);
        }
        let h = History::from_records(records);
        if let Some(offset) = torn_at {
            truncate(&file, offset as u64)?;
        } else if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            // Flushed: with the next line, and without it this newline is only added again.
            let mut f = OpenOptions::new()
                .append(true)
                .open(&file)
                .map_err(io_err(&file))?;
            f.write_all(b"\n").map_err(io_err(&file))?;
        }
        Ok(h)
    }

    fn migrate_legacy(&self) -> R<History> {
        let legacy = self.legacy_history();
        let json = match fs::read(&legacy) {
            Ok(_) => Self::read_json(&legacy)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(History::default()),
            Err(e) => return Err(io_err(&legacy)(e)),
        };
        let HistoryJson { entries, runs } =
            serde_json::from_value(json).map_err(|e| StoreError::Json {
                path: legacy.clone(),
                message: e.to_string(),
            })?;
        let h = History::new(entries, runs);
        self.save_history(&h)?;
        match fs::remove_file(&legacy) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_err(&legacy)(e)),
            _ => Ok(h),
        }
    }

    /// Writes project.json and only the dirty sequence files; a dirty id missing from the state was removed, so
    /// its file is deleted.
    pub fn save(&self, state: &State, dirty_sequences: &[String]) -> R<()> {
        self.mkdir("sequences")?;
        let mut dirty: Vec<&str> = Vec::new();
        for id in dirty_sequences {
            if !dirty.contains(&id.as_str()) {
                dirty.push(id);
            }
        }
        // Order matters for crash safety: new sequence files first, then project.json (the index), then
        // deletions. A crash in between leaves at worst an orphan file, never a project.json pointing at a missing
        // one.
        for id in &dirty {
            if let Some(seq) = state.sequences.get(*id) {
                self.write_json_atomic(&self.seq_file(id), seq)?;
            }
        }
        self.write_json_atomic(&self.dir.join("project.json"), &saved_project(state))?;
        for id in &dirty {
            if !state.sequences.contains_key(*id) {
                let f = self.seq_file(id);
                match fs::remove_file(&f) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_err(&f)(e)),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Rewrites the whole history log (migration, repair, tests). Normal saves use [`Store::append_history`].
    pub fn save_history(&self, history: &History) -> R<()> {
        self.mkdir("history")?;
        let text = jsonl(&history.snapshot_records(), &self.history_log())?;
        self.write_text_atomic(&self.history_log(), &text)
    }

    /// Appends history changes ([`History::drain`]) to the log, on the disk when it returns: cost proportional to the
    /// change. If the write fails part way, the file is cut back to its previous length so no torn line is left behind.
    pub fn append_history(&self, records: &[HistoryRecord]) -> R<()> {
        if records.is_empty() {
            return Ok(());
        }
        self.mkdir("history")?;
        let file = self.history_log();
        let text = jsonl(records, &file)?;
        // Not O_APPEND: an append-only handle cannot truncate on Windows. The core is the only writer.
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&file)
            .map_err(io_err(&file))?;
        let len = f.seek(SeekFrom::End(0)).map_err(io_err(&file))?;
        let res = match self.hooks.fail_append_after {
            Some(n) => f
                .write_all(&text[..n.min(text.len())])
                .and_then(|()| Err(io::Error::other("injected append failure"))),
            None => f.write_all(&text).and_then(|()| ovs_disk::sync(&f, &file)),
        };
        if let Err(e) = res {
            // Best effort: if even the truncate fails, load() cuts the torn line off next time.
            let _ = f.set_len(len);
            return Err(io_err(&file)(e));
        }
        Ok(())
    }
}

/// `project.json` of a state: `missing` is derived at load time, never persisted; the schema version follows what the
/// sequences use, and is 3 with folders in the media library or an export
/// loudness of the project's own.
fn saved_project(state: &State) -> Project {
    let mut project = state.project.clone();
    for a in project.assets.values_mut() {
        a.missing = None;
    }
    let loudness = project.settings.export_loudness() == Some(crate::sound::LOUDNESS_FIRST);
    project.schema = if project.bins.is_empty() && loudness {
        crate::schema::schema_version(state.sequences.values())
    } else {
        3
    };
    project
}

fn jsonl(records: &[HistoryRecord], path: &Path) -> R<Vec<u8>> {
    let mut out = Vec::new();
    for r in records {
        serde_json::to_writer(&mut out, r).map_err(|e| StoreError::Json {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        out.push(b'\n');
    }
    Ok(out)
}

fn truncate(path: &Path, len: u64) -> R<()> {
    let f: File = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(io_err(path))?;
    f.set_len(len).map_err(io_err(path))
}
