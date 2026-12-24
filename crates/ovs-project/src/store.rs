//! Project folder persistence: port of `packages/project/src/store.ts`. Blocking file IO (the server calls it
//! from `spawn_blocking`).
//!
//! Layout: project.json, sequences/<id>.json, assets/, scenes/, history/history.jsonl, history/base.json, cache/. Every
//! JSON file is written to a temp file, flushed to the disk and then renamed over the target, so a crash or a power cut
//! leaves the old file; a history line is flushed before the save counts as done.
//!
//! A save that changes several files writes them all beside first, then history/saving.json, which says what belongs
//! together, and only then gives them their names ([`Store::save_with`]). Whoever opens the project meanwhile waits
//! (history/saving.lock); after a crash there, that save is ended first ([`Store::load`]): never a part of one.
//!
//! `history/base.json` is the project as it was last opened, with the number of history entries it already holds. A
//! project or sequence file that a power cut left empty or full of zeros is put back from it by applying the entries
//! recorded since ([`Store::open`]); the damaged file stays beside it as `<name>.damaged-<time>`.
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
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
    /// What of it is not in its files yet: a save was cut off and could not be ended now. To be saved again with the next
    /// edits: the sequences and history lines, as [`Store::save_with`] takes them.
    pub unsaved: (Vec<String>, Vec<HistoryRecord>),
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
    /// Nothing was put back: `file` is the list of a save that was cut off and could not be ended.
    AsItIs,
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

/// `history/saving.json`: a save under way, whose files are all written beside theirs.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Saving {
    /// The files that change, in the order they get their names.
    files: Vec<Part>,
    /// The sequence files that go, each with the mark of what it held.
    removed: Vec<(String, u64)>,
    /// How long the history was, and the lines that come after that.
    history: u64,
    lines: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Part {
    /// `project.json` or `sequences/<id>.json`.
    file: String,
    /// The temporary file beside it.
    tmp: String,
    /// The mark of what the file held before the save; none when it is new.
    was: Option<u64>,
    /// The mark of what it is to hold.
    now: u64,
}

impl Saving {
    /// Whether it names only files of the project itself: a project may come from somebody else.
    fn is_ours(&self) -> bool {
        let sequence = |f: &str| {
            f.strip_prefix("sequences/").is_some_and(|n| {
                n.ends_with(".json") && n.len() > 5 && !n.contains(['/', '\\', ':'])
            })
        };
        self.files.iter().all(|p| {
            (p.file == "project.json" || sequence(&p.file))
                && p.tmp.starts_with(&format!("{}.", p.file))
                && p.tmp.ends_with(".tmp")
                && !p.tmp[p.file.len()..].contains(['/', '\\', ':'])
        }) && self.removed.iter().all(|(f, _)| sequence(f))
    }
}

impl Saving {
    /// The history as this save leaves it, from the log it found.
    fn whole_log(&self, log: &[u8]) -> Vec<u8> {
        let before = log.get(..self.history as usize).unwrap_or(log);
        [before, self.lines.as_bytes()].concat()
    }

    /// What it was to write, for another save ([`LoadedProject::unsaved`]).
    fn to_save(&self) -> R<(Vec<String>, Vec<HistoryRecord>)> {
        let files = self.files.iter().map(|p| &p.file);
        let ids = files
            .chain(self.removed.iter().map(|(f, _)| f))
            .filter_map(|f| f.strip_prefix("sequences/")?.strip_suffix(".json"));
        let lines = self.lines.lines().enumerate().map(|(n, l)| {
            serde_json::from_str(l).map_err(|e| StoreError::CorruptHistory {
                line: n + 1,
                message: e.to_string(),
            })
        });
        Ok((ids.map(str::to_string).collect(), lines.collect::<R<_>>()?))
    }
}

/// How the list of a save fits the files that are there.
enum Fit {
    /// Every file is as that save found it or left it.
    Cut(Saving),
    /// It was ended, and work went on: only its list came back.
    Ended(Saving),
    /// Neither: something else wrote here since, or a part of it is gone.
    Not,
}

/// A mark of a file's bytes: tells what a save wrote from everything else (FNV-1a over eight bytes at a time).
fn mark(bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x100_0000_01b3;
    let mut h = 0xcbf2_9ce4_8422_2325 ^ bytes.len() as u64;
    let (words, rest) = bytes.as_chunks::<8>();
    for w in words {
        h = (h ^ u64::from_le_bytes(*w)).wrapping_mul(PRIME);
        h ^= h >> 32;
    }
    for b in rest {
        h = (h ^ u64::from(*b)).wrapping_mul(PRIME);
    }
    h
}

/// The mark of a file; none when it is not there.
fn mark_of(file: &Path) -> R<Option<u64>> {
    match fs::read(file) {
        Ok(b) => Ok(Some(mark(&b))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(file)(e)),
    }
}

/// What the history log needs before the next line can follow.
enum Mend {
    Nothing,
    /// A torn last line starts here.
    Cut(u64),
    /// The last line has no newline.
    EndLine,
    /// It is still the old history.json.
    Migrate,
}

/// How long a save or an opening waits for another one of the same project, in this OVS or in a second one.
const TURN: Duration = Duration::from_secs(10);
/// The same where the disk knows no locks: a list still there after this is taken for one that was cut off.
const NO_LOCK: Duration = Duration::from_secs(1);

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
    fn saving_file(&self) -> PathBuf {
        self.dir.join("history").join("saving.json")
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
        self.write_text_atomic(file, &pretty(file, data)?)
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
        let mut told = Vec::new();
        let mut loaded = match self.load_told(&mut told) {
            Err(StoreError::Damaged { path, what, .. }) => {
                let restored =
                    self.restore()
                        .map_err(|why| StoreError::Damaged { path, what, why })?;
                told.extend(restored);
                self.load_told(&mut told)?
            }
            other => other?,
        };
        loaded.restored = told;
        if let Err(e) = self.keep_base(&loaded) {
            eprintln!("warning: could not keep the project's base: {e}");
        }
        Ok(loaded)
    }

    /// Puts every damaged project and sequence file back; on an error (why it cannot be done) nothing was changed.
    fn restore(&self) -> Result<Vec<Restored>, String> {
        let _turn = self.turn().map_err(|e| e.to_string())?;
        let history = self.load_history().map_err(|e| e.to_string())?;
        let (state, to) = self.replay(&history)?;
        let pj = self.dir.join("project.json");
        let mut bad: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        let project = match Self::read::<Project>(&pj) {
            Ok(p) => p,
            Err(StoreError::Damaged { .. }) => {
                let p = saved_project(&state);
                let text = pretty(&pj, &p).map_err(|e| e.to_string())?;
                bad.push((pj, text));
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
                    let text = pretty(&f, q).map_err(|e| e.to_string())?;
                    bad.push((f, text));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        // Every damaged file is kept before any is replaced.
        let mut restored = Vec::new();
        for (file, _) in &bad {
            let kept = aside(file);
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

    /// Loads project.json, its sequences and the history, all of one save: one under way is waited for, one that was cut
    /// off is ended first, or read as if it were where nothing can be written. When it cannot be ended (the files are
    /// not those it left), the project is read as it is and `restored` says so. `missing` is derived from whether each
    /// asset file exists (asset paths are absolute or relative to the project folder), and a name whose letters were put
    /// together or taken apart on the way from another computer is the one on the disk (names.rs).
    pub fn load(&self) -> R<LoadedProject> {
        let mut told = Vec::new();
        let mut loaded = self.load_told(&mut told)?;
        loaded.restored = told;
        Ok(loaded)
    }

    /// [`load`](Self::load); what it did to the files is in `told`, also when the project cannot be read.
    fn load_told(&self, told: &mut Vec<Restored>) -> R<LoadedProject> {
        let turn = self.turn()?;
        let mut over = None;
        match (self.settled(&turn)?, &turn) {
            (None, Some(_)) => self.sweep(),
            (None, None) => {}
            (Some(Fit::Cut(s)), Some(_)) => {
                if self.end_save(&s, true).is_err() {
                    over = Some(s);
                }
            }
            (Some(Fit::Ended(s)), Some(_)) => {
                let _ = self.forget(&s);
            }
            (Some(Fit::Not), Some(_)) => told.push(self.set_aside()),
            // Without the lock it may be another's, under way: only read.
            (Some(Fit::Cut(s)), None) => over = Some(s),
            (Some(Fit::Ended(_)), None) => {}
            (Some(Fit::Not), None) => told.push(Restored {
                file: self.saving_file(),
                kept: self.saving_file(),
                to: RestoredTo::AsItIs,
            }),
        }
        let (mut loaded, mend) = self.read_all(over.as_ref())?;
        if let Some(s) = over {
            loaded.unsaved = s.to_save()?;
        } else if turn.is_some() {
            self.mend_history(mend, &loaded.history)?;
        }
        Ok(loaded)
    }

    /// The save that was cut off, when there is one ([`cut_save`](Self::cut_save)). Without the lock a list may belong to a
    /// save that goes on: it gets a moment to end.
    fn settled(&self, turn: &Option<File>) -> R<Option<Fit>> {
        let since = Instant::now();
        loop {
            let fit = self.cut_save()?;
            if fit.is_none() || turn.is_some() || since.elapsed() > NO_LOCK {
                return Ok(fit);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The project's files are this caller's until the handle goes: a save and an opening never meet, in one OVS or in
    /// two. The system lets go of it when a process ends, however it ends, so a list of a save that lies there while
    /// nobody holds this was cut off. None where nothing can be written or the disk knows no locks: an opening then writes
    /// nothing over a list, and a save can only guess that one which stays was cut off ([`NO_LOCK`]).
    fn turn(&self) -> R<Option<File>> {
        let file = self.dir.join("history").join("saving.lock");
        let Ok(f) = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&file)
        else {
            return Ok(None);
        };
        let since = Instant::now();
        loop {
            match f.try_lock() {
                Ok(()) => return Ok(Some(f)),
                Err(TryLockError::Error(_)) => return Ok(None),
                Err(TryLockError::WouldBlock) if since.elapsed() > TURN => {
                    return Err(io_err(&file)(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "another Open VFX Studio is saving this project",
                    )));
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    /// The files as they are, or with `over` as they are once that save is ended.
    fn read_all(&self, over: Option<&Saving>) -> R<(LoadedProject, Mend)> {
        let of = |name: &str| -> R<PathBuf> {
            let file = self.dir.join(name);
            match over.and_then(|s| s.files.iter().find(|p| p.file == name)) {
                Some(p) if mark_of(&file)? != Some(p.now) => Ok(self.dir.join(&p.tmp)),
                _ => Ok(file),
            }
        };
        let file = of("project.json")?;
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
            sequences.push(Self::read(&of(&format!("sequences/{id}.json"))?)?);
        }
        crate::names::as_on_disk(&self.dir, &mut project, &mut sequences);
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
        let (history, mend) = self.read_history(over)?;
        Ok((
            LoadedProject {
                state: State {
                    project,
                    sequences: map,
                },
                history,
                restored: Vec::new(),
                unsaved: Default::default(),
            },
            mend,
        ))
    }

    /// I6: history is an append-only JSON-lines log. A torn last line (crash mid-append) is cut off so the file
    /// is valid again; a complete last line without its newline gets one; a legacy history/history.json is
    /// migrated once.
    fn load_history(&self) -> R<History> {
        let (history, mend) = self.read_history(None)?;
        self.mend_history(mend, &history)?;
        Ok(history)
    }

    /// Before new lines: the log ends with a whole one. An opening without the lock leaves a torn end as it is.
    fn mend_log(&self) -> R<()> {
        let file = self.history_log();
        let whole = File::open(&file).and_then(|mut f| {
            let mut last = *b"\n";
            if f.metadata()?.len() > 0 {
                f.seek(SeekFrom::End(-1))?;
                f.read_exact(&mut last)?;
            }
            Ok(last == *b"\n")
        });
        match whole {
            Ok(true) => Ok(()),
            Ok(false) => self.load_history().map(drop),
            Err(e) if e.kind() == io::ErrorKind::NotFound => match self.legacy_history().exists() {
                true => self.load_history().map(drop),
                false => Ok(()),
            },
            Err(e) => Err(io_err(&file)(e)),
        }
    }

    fn mend_history(&self, mend: Mend, history: &History) -> R<()> {
        let file = self.history_log();
        match mend {
            Mend::Nothing => Ok(()),
            Mend::Cut(at) => truncate(&file, at),
            Mend::EndLine => {
                // Flushed: below, by its handle.
                let mut f = OpenOptions::new()
                    .append(true)
                    .open(&file)
                    .map_err(io_err(&file))?;
                f.write_all(b"\n")
                    .and_then(|()| ovs_disk::sync(&f, &file))
                    .map_err(io_err(&file))
            }
            Mend::Migrate => {
                self.save_history(history)?;
                gone(&self.legacy_history())
            }
        }
    }

    /// The history, and what its file needs; nothing is written.
    fn read_history(&self, over: Option<&Saving>) -> R<(History, Mend)> {
        let file = self.history_log();
        let bytes = match (fs::read(&file), over) {
            (Ok(b), Some(s)) => s.whole_log(&b),
            (Ok(b), None) => b,
            (Err(e), Some(s)) if e.kind() == io::ErrorKind::NotFound => s.whole_log(&[]),
            (Err(e), None) if e.kind() == io::ErrorKind::NotFound => return self.read_legacy(),
            (Err(e), _) => return Err(io_err(&file)(e)),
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
        let mend = match torn_at {
            Some(offset) => Mend::Cut(offset as u64),
            None if !bytes.is_empty() && !bytes.ends_with(b"\n") => Mend::EndLine,
            None => Mend::Nothing,
        };
        Ok((History::from_records(records), mend))
    }

    fn read_legacy(&self) -> R<(History, Mend)> {
        let legacy = self.legacy_history();
        let json = match fs::read(&legacy) {
            Ok(_) => Self::read_json(&legacy)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok((History::default(), Mend::Nothing));
            }
            Err(e) => return Err(io_err(&legacy)(e)),
        };
        let HistoryJson { entries, runs } =
            serde_json::from_value(json).map_err(|e| StoreError::Json {
                path: legacy.clone(),
                message: e.to_string(),
            })?;
        Ok((History::new(entries, runs), Mend::Migrate))
    }

    /// [`save_with`](Self::save_with) without history lines.
    pub fn save(&self, state: &State, dirty_sequences: &[String]) -> R<()> {
        self.save_with(state, dirty_sequences, &[])
    }

    /// Writes project.json, only the dirty sequence files (a dirty id missing from the state was removed, so its file
    /// is deleted) and the history lines that go with them: all of it or nothing, for a crash and for whoever opens
    /// the project meanwhile. One that fails may have kept everything already: tried again with the same lines (and
    /// newer ones after them), each line is in the history once.
    pub fn save_with(
        &self,
        state: &State,
        dirty_sequences: &[String],
        records: &[HistoryRecord],
    ) -> R<()> {
        self.mkdir("sequences")?;
        self.mkdir("history")?;
        let turn = self.turn()?;
        let stuck = self.end_cut_save(&turn)?;
        self.mend_log()?;
        let mut saving = Saving::default();
        let all = self
            .write_beside(state, dirty_sequences, records, &mut saving)
            .and_then(|names| match &stuck {
                // An earlier one that still cannot be ended: this one takes its place when it holds all of it.
                Some((old, why)) if !self.takes_over(&mut saving, &names, old)? => {
                    Err(io_err(&self.saving_file())(io::Error::new(
                        why.kind(),
                        format!("an earlier save cannot be ended: {why}"),
                    )))
                }
                _ => Ok(()),
            })
            .and_then(|()| self.write_json_atomic(&self.saving_file(), &saving));
        if let Err(e) = all {
            self.drop_beside(&saving);
            return Err(e);
        }
        if let Some((old, _)) = &stuck {
            self.drop_beside(old);
        }
        self.end_save(&saving, false)
    }

    /// Whether a save holds everything of the earlier `old`: it looked at each of its files (`names`), and has its
    /// lines or finds them kept.
    fn takes_over(&self, saving: &mut Saving, names: &[String], old: &Saving) -> R<bool> {
        let files = old.files.iter().map(|p| &p.file);
        if !files
            .chain(old.removed.iter().map(|(f, _)| f))
            .all(|f| names.contains(f))
        {
            return Ok(false);
        }
        if saving.lines.starts_with(&old.lines) {
            // A part of them may be there.
            saving.history = old.history;
            return Ok(true);
        }
        let log = fs::read(self.history_log()).map_err(io_err(&self.history_log()))?;
        let since = log.get(old.history as usize..);
        Ok(since.is_some_and(|l| l.starts_with(old.lines.as_bytes())))
    }

    fn drop_beside(&self, saving: &Saving) {
        for p in &saving.files {
            let _ = fs::remove_file(self.dir.join(&p.tmp));
        }
    }

    /// Every file of a save, beside the one it takes the place of, and what the list says of it. Gives the files looked
    /// at: one that is as it should be already is in no list.
    fn write_beside(
        &self,
        state: &State,
        dirty_sequences: &[String],
        records: &[HistoryRecord],
        saving: &mut Saving,
    ) -> R<Vec<String>> {
        let mut names = Vec::new();
        let part = |name: String, text: &[u8], was: Option<u64>| -> R<Part> {
            let file = self.dir.join(&name);
            let tmp = ovs_disk::write_beside(&file, text).map_err(io_err(&file))?;
            let tail = tmp.to_string_lossy()[file.to_string_lossy().len()..].to_string();
            Ok(Part {
                tmp: format!("{name}{tail}"),
                file: name,
                was,
                now: mark(text),
            })
        };
        for (i, id) in dirty_sequences.iter().enumerate() {
            if dirty_sequences[..i].contains(id) {
                continue;
            }
            let file = self.seq_file(id);
            let (name, was) = (format!("sequences/{id}.json"), mark_of(&file)?);
            names.push(name.clone());
            match (state.sequences.get(id), was) {
                (Some(q), was) => {
                    let text = pretty(&file, q)?;
                    if was != Some(mark(&text)) {
                        saving.files.push(part(name, &text, was)?);
                    }
                }
                (None, Some(was)) => saving.removed.push((name, was)),
                (None, None) => {}
            }
        }
        let file = self.dir.join("project.json");
        let text = pretty(&file, &saved_project(state))?;
        let was = mark_of(&file)?;
        // Most edits change a sequence only.
        if was != Some(mark(&text)) {
            saving.files.push(part("project.json".into(), &text, was)?);
        }
        names.push("project.json".into());
        (saving.history, saving.lines) = new_lines(&self.history_log(), records)?;
        Ok(names)
    }

    /// The save `history/saving.json` tells of, when there is one, and how it fits.
    fn cut_save(&self) -> R<Option<Fit>> {
        let list = self.saving_file();
        let bytes = match fs::read(&list) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(&list)(e)),
        };
        let saving = serde_json::from_slice::<Saving>(&bytes)
            .ok()
            .filter(Saving::is_ours);
        Ok(Some(match saving {
            Some(s) => self.fit(s)?,
            None => Fit::Not,
        }))
    }

    fn fit(&self, saving: Saving) -> R<Fit> {
        let log = match fs::read(self.history_log()) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(io_err(&self.history_log())(e)),
        };
        let lines = saving.lines.as_bytes();
        let Some(since) = log.get(saving.history as usize..) else {
            return Ok(Fit::Not);
        };
        if since.len() > lines.len() {
            // The lines come last in a save, and the next one only after it.
            return Ok(match since.starts_with(lines) && !lines.is_empty() {
                true => Fit::Ended(saving),
                false => Fit::Not,
            });
        }
        // A power cut in the middle of the lines leaves a part of them, or zeros where they were to come.
        if since.iter().zip(lines).any(|(a, b)| a != b && *a != 0) {
            return Ok(Fit::Not);
        }
        for p in &saving.files {
            let there = match fs::read(self.dir.join(&p.file)) {
                Ok(b) => Some(b),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(io_err(&self.dir.join(&p.file))(e)),
            };
            let is = there.as_deref().map(mark);
            // What a power cut emptied holds nothing newer.
            let old = is == p.was || there.as_deref().is_some_and(|b| damage(b).is_some());
            if is != Some(p.now) && !(old && mark_of(&self.dir.join(&p.tmp))? == Some(p.now)) {
                return Ok(Fit::Not);
            }
        }
        for (f, was) in &saving.removed {
            if mark_of(&self.dir.join(f))?.is_some_and(|there| there != *was) {
                return Ok(Fit::Not);
            }
        }
        Ok(Fit::Cut(saving))
    }

    /// Before a save: an earlier one that was cut off is ended. Given back when that cannot be done now, with why.
    fn end_cut_save(&self, turn: &Option<File>) -> R<Option<(Saving, io::Error)>> {
        match self.settled(turn)? {
            None => {}
            Some(Fit::Ended(s)) => self.forget(&s)?,
            Some(Fit::Cut(s)) => {
                if let Err(e) = self.end_save(&s, true) {
                    return match e {
                        StoreError::Io { source, .. } => Ok(Some((s, source))),
                        e => Err(e),
                    };
                }
            }
            Some(Fit::Not) => {
                self.set_aside();
            }
        }
        Ok(None)
    }

    /// A list that does not fit: nothing is touched but itself, which gets another name.
    fn set_aside(&self) -> Restored {
        let list = self.saving_file();
        let mut kept = aside(&list);
        // Not flushed: it was; only its name changes, and an old name is set aside again.
        if fs::rename(&list, &kept).is_err() {
            kept = list.clone();
        }
        eprintln!(
            "warning: a save that was cut off does not fit the project's files: they are left as they are, its list is {}",
            kept.display()
        );
        Restored {
            file: list,
            kept,
            to: RestoredTo::AsItIs,
        }
    }

    /// The list of a save that was ended, and what may still lie beside.
    fn forget(&self, saving: &Saving) -> R<()> {
        self.drop_beside(saving);
        gone(&self.saving_file())
    }

    /// The files written beside get their names, the history its lines, and the list goes. Doing it twice is doing it
    /// once. `cut`: some of it may have been done.
    fn end_save(&self, saving: &Saving, cut: bool) -> R<()> {
        // The order that is safest for an OVS that does not know the list: project.json is the index.
        for p in &saving.files {
            let (tmp, file) = (self.dir.join(&p.tmp), self.dir.join(&p.file));
            if cut && mark_of(&file)? == Some(p.now) {
                let _ = fs::remove_file(&tmp);
                continue;
            }
            self.before(&file)?;
            ovs_disk::put(&tmp, &file).map_err(io_err(&file))?;
        }
        for (f, _) in &saving.removed {
            let f = self.dir.join(f);
            self.before(&f)?;
            gone(&f)?;
        }
        if !saving.lines.is_empty() {
            self.before(&self.history_log())?;
            self.write_history_at(saving.history, saving.lines.as_bytes())?;
        }
        let list = self.saving_file();
        self.before(&list)?;
        gone(&list)
    }

    /// Removes what saves cut off before their list was there left beside: `<name>.json.<n>.<n>.tmp`, a day old. What a
    /// list that was set aside names stays: it can be the only copy of an edit.
    fn sweep(&self) {
        let mut named = None;
        let mut is_named = |n: &str| {
            named
                .get_or_insert_with(|| self.lists_aside())
                .iter()
                .any(|l| l.contains(n))
        };
        let old = |m: fs::Metadata| {
            let age = m.modified().ok().and_then(|t| t.elapsed().ok());
            m.is_file() && age.is_some_and(|a| a > Duration::from_secs(24 * 3600))
        };
        let ours = |n: &str| {
            let mut parts = n.rsplit('.');
            let number = |p: Option<&str>| {
                p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            };
            parts.next() == Some("tmp")
                && number(parts.next())
                && number(parts.next())
                && parts.next() == Some("json")
        };
        for d in ["", "sequences", "history"] {
            for e in fs::read_dir(self.dir.join(d))
                .into_iter()
                .flatten()
                .flatten()
            {
                let name = e.file_name().to_string_lossy().into_owned();
                if ours(&name) && e.metadata().is_ok_and(old) && !is_named(&name) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
    }

    /// What stands in the lists that were set aside.
    fn lists_aside(&self) -> Vec<String> {
        let dir = fs::read_dir(self.dir.join("history"));
        dir.into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                let n = e.file_name();
                n.to_string_lossy().starts_with("saving.json.damaged-")
            })
            .filter_map(|e| fs::read(e.path()).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .collect()
    }

    fn before(&self, file: &Path) -> R<()> {
        match &self.hooks.before_rename {
            Some(hook) => hook(file).map_err(io_err(file)),
            None => Ok(()),
        }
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
        let turn = self.turn()?;
        if let Some((_, why)) = self.end_cut_save(&turn)? {
            return Err(io_err(&self.saving_file())(why));
        }
        self.mend_log()?;
        let (at, text) = new_lines(&self.history_log(), records)?;
        self.write_history_at(at, text.as_bytes())
    }

    fn write_history_at(&self, at: u64, text: &[u8]) -> R<()> {
        let file = self.history_log();
        // Not O_APPEND: an append-only handle cannot truncate on Windows. The core is the only writer.
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&file)
            .map_err(io_err(&file))?;
        f.seek(SeekFrom::Start(at)).map_err(io_err(&file))?;
        let res = match self.hooks.fail_append_after {
            Some(n) => f
                .write_all(&text[..n.min(text.len())])
                .and_then(|()| Err(io::Error::other("injected append failure"))),
            None => f.write_all(text).and_then(|()| ovs_disk::sync(&f, &file)),
        };
        if let Err(e) = res {
            // Best effort: if even the truncate fails, load() cuts the torn line off next time.
            let _ = f.set_len(at);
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

/// The name a file that cannot be used is kept under, beside it.
fn aside(file: &Path) -> PathBuf {
    let stamp: String = crate::history::now_iso()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let mut kept = file.as_os_str().to_owned();
    kept.push(format!(".damaged-{stamp}"));
    PathBuf::from(kept)
}

/// Removes a file; one that is not there is gone.
fn gone(file: &Path) -> R<()> {
    match fs::remove_file(file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_err(file)(e)),
        _ => Ok(()),
    }
}

fn pretty<T: Serialize>(file: &Path, data: &T) -> R<Vec<u8>> {
    serde_json::to_vec_pretty(data).map_err(|e| StoreError::Json {
        path: file.to_path_buf(),
        message: e.to_string(),
    })
}

/// Where the history log ends, and the lines of `records` to add there: without the first ones when the log ends with
/// them already (a save that failed after it had kept them, tried again).
fn new_lines(log: &Path, records: &[HistoryRecord]) -> R<(u64, String)> {
    let text = jsonl(records, log)?;
    let mut end = Vec::new();
    let len = match File::open(log) {
        Ok(mut f) => {
            let len = f.metadata().map_err(io_err(log))?.len();
            let from = len.saturating_sub(text.len() as u64);
            f.seek(SeekFrom::Start(from))
                .and_then(|_| f.read_to_end(&mut end))
                .map_err(io_err(log))?;
            len
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        Err(e) => return Err(io_err(log)(e)),
    };
    let kept = (1..=text.len())
        .rev()
        .find(|n| text[n - 1] == b'\n' && end.ends_with(&text[..*n]))
        .unwrap_or(0);
    let text = String::from_utf8_lossy(&text[kept..]).into_owned();
    Ok((len, text))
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
    f.set_len(len)
        .and_then(|()| ovs_disk::sync(&f, path))
        .map_err(io_err(path))
}
