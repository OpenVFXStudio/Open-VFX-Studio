//! Project folder persistence: port of `packages/project/src/store.ts`. Blocking file IO (the server calls it
//! from `spawn_blocking`).
//!
//! Layout: project.json, sequences/<id>.json, assets/, scenes/, history/history.jsonl, cache/. Every JSON file is
//! written to a temp file first and then renamed over the target, so a crash leaves the old file.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::Value;

use crate::error::SchemaError;
use crate::history::{History, HistoryJson, HistoryRecord};
use crate::ops::State;
use crate::schema::{CreateProjectOpts, Project, Sequence, create_project, parse_json};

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

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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
    fn legacy_history(&self) -> PathBuf {
        self.dir.join("history").join("history.json")
    }

    fn mkdir(&self, sub: &str) -> R<()> {
        let p = self.dir.join(sub);
        fs::create_dir_all(&p).map_err(io_err(&p))
    }

    fn write_text_atomic(&self, file: &Path, text: &[u8]) -> R<()> {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = file.as_os_str().to_owned();
        name.push(format!(".{}.{n}.tmp", std::process::id()));
        let tmp = PathBuf::from(name);
        fs::write(&tmp, text).map_err(io_err(&tmp))?;
        let res = match &self.hooks.before_rename {
            Some(hook) => hook(file),
            None => Ok(()),
        }
        .and_then(|()| fs::rename(&tmp, file));
        if let Err(e) = res {
            let _ = fs::remove_file(&tmp);
            return Err(io_err(file)(e));
        }
        Ok(())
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
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| StoreError::Json {
            path: path.to_path_buf(),
            message: e.to_string(),
        })
    }

    /// Loads project.json, its sequences and the history. `missing` is derived from whether each asset file
    /// exists (asset paths are absolute or relative to the project folder).
    pub fn load(&self) -> R<LoadedProject> {
        let pj = self.dir.join("project.json");
        let mut project: Project =
            parse_json(Self::read_json(&pj)?).map_err(|source| StoreError::Schema {
                path: pj.clone(),
                source,
            })?;
        let mut sequences: Vec<Sequence> = Vec::with_capacity(project.sequence_ids.len());
        for id in &project.sequence_ids {
            let f = self.seq_file(id);
            let seq: Sequence =
                parse_json(Self::read_json(&f)?).map_err(|source| StoreError::Schema {
                    path: f.clone(),
                    source,
                })?;
            sequences.push(seq);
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
        // `missing` is derived at load time, never persisted; the schema version follows what the sequences use.
        let mut project = state.project.clone();
        for a in project.assets.values_mut() {
            a.missing = None;
        }
        project.schema = crate::schema::schema_version(state.sequences.values());
        self.write_json_atomic(&self.dir.join("project.json"), &project)?;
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

    /// Appends history changes ([`History::drain`]) to the log: cost proportional to the change. If the write
    /// fails part way, the file is cut back to its previous length so no torn line is left behind.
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
            None => f.write_all(&text).and_then(|()| f.flush()),
        };
        if let Err(e) = res {
            // Best effort: if even the truncate fails, load() cuts the torn line off next time.
            let _ = f.set_len(len);
            return Err(io_err(&file)(e));
        }
        Ok(())
    }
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
