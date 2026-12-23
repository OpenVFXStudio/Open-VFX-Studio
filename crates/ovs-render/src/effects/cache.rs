//! The effect cache (stage 3 Task 9): a clip's frames after its page effects, kept per clip span under
//! `<project>/cache/effects/` as `<key>-<a>-<b>.(mkv|mp4)` (clip frames `[a, b)`) with a `.json` beside it, written once
//! the picture is whole. A request inside a span a file of the same key holds is read from it (at an offset); any other
//! is rendered (`super::pump`). Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Cache unit: a clip span").
//!
//! The key ([`effect_key`]) is a hash of all a span's frames depend on, none of it the span: so a setting change
//! (keys and all) makes only that clip's spans anew, and the same clip used twice (a nested sequence's item in two
//! places) shares them. Pruned when a render ends and a project opens: nothing while a render is live, nothing younger
//! than ten minutes; a one-frame span (a frame preview's) once a longer span of its key holds its frame; then, past
//! [`EFFECT_CACHE_BYTES`] for all spans, the least recently used (a hit touches its files): those of clips no longer on
//! a sequence first, then those of clips still on one.
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::scene::{file_stamp, sha};
use crate::speed_media::touch;

/// Bytes of effect spans a project keeps, all of them counted (those of clips still on a sequence first, then the
/// most recently used): 10 GiB.
pub const EFFECT_CACHE_BYTES: u64 = 10 << 30;
/// A span this young is never pruned (a render that just made it has not placed it yet).
const MIN_AGE: Duration = Duration::from_secs(600);
/// How spans are made: a new value when that changes, so older files are not read as new ones.
pub(crate) const FORMAT: &str = "effect-span-1";

/// `<project>/cache/effects`.
pub fn effects_dir(project_dir: &Path) -> PathBuf {
    ovs_media::cache_of(project_dir).join("effects")
}

/// A span of a clip after its page effects, ready to place: `file` holds clip frames from `first` (file frame `k` is
/// clip frame `first + k`), `picture` is the clip's own picture size (after rotation; the crop on an effect layer works
/// in it), and `clip_start` the timeline frame of clip frame 0 for the layer use this was asked for (one cached file
/// serves every use of the clip).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectFile {
    pub file: String,
    pub first: i64,
    pub picture: (f64, f64),
    pub clip_start: i64,
}

/// The `.json` beside a span's file: what [`covering`] needs to use it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SpanInfo {
    pub first: i64,
    pub end: i64,
    pub picture: (f64, f64),
    pub encoder: String,
    /// The project files the pages loaded themselves (`[path relative to the project, stamp]`): a span whose loads
    /// changed on disk is not used.
    #[serde(default)]
    pub loads: Vec<(String, Option<String>)>,
    /// [`effect_use_key`] of the span's key: what pruning counts it in use by, whatever size it was drawn at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_key: Option<String>,
}

/// The hash of an effect's page: of the file, or of every file of the folder with its path in it (`/` separated,
/// sorted), so any change to the effect is a new hash. Links and junctions are not followed. Blocking.
pub fn page_hash(project_dir: &Path, rel: &str) -> io::Result<String> {
    let root = project_dir.join(rel.trim_end_matches('/'));
    let meta = std::fs::symlink_metadata(&root)?;
    let mut h = Sha256::new();
    if meta.is_file() {
        h.update(b"file\0");
        h.update(std::fs::read(&root)?);
    } else if meta.is_dir() {
        let mut files = vec![];
        walk(&root, "", &mut files)?;
        files.sort();
        h.update(b"folder\0");
        for f in files {
            h.update(f.as_bytes());
            h.update([0u8]);
            let bytes = std::fs::read(root.join(&f))?;
            h.update((bytes.len() as u64).to_le_bytes());
            h.update(bytes);
        }
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{rel} is neither a file nor a folder"),
        ));
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let t = e.file_type()?;
        if t.is_dir() {
            walk(&e.path(), &rel, out)?;
        } else if t.is_file() {
            out.push(rel);
        }
    }
    Ok(())
}

/// Everything a clip span's frames depend on, besides the span itself.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectKey {
    /// Stamps (path, size, time) of the files the picture is read from: the source (or proxy, or reversed
    /// intermediate) and the mask.
    pub stamps: Vec<String>,
    /// The layer's source part over its whole length (inputs and filters), as the graph decodes it.
    pub source_part: String,
    /// The clip: its source, time map, mask and where the layer lies against the clip's first frame (JSON).
    pub clip: String,
    /// Each page effect that is on, in order: its path, [`page_hash`] and settings (JSON, keys and all).
    pub pages: Vec<(String, String, String)>,
    /// The effect host and runtime scripts (a hash): pages run in them.
    pub runtime: String,
    pub fps: f64,
    pub size: (u32, u32),
    /// Drawn pixels per project pixel (pages that read `ovs_scale` draw by it).
    pub scale: f64,
    /// The encoder the span is written with (`utvideo` or `h264_nvenc`).
    pub encoder: String,
}

/// The parts of [`EffectKey`] every size the frames are drawn at shares: all but the size, the scale and the encoder
/// (which follows the size).
fn use_parts(k: &EffectKey) -> Vec<Vec<u8>> {
    let mut parts: Vec<Vec<u8>> = vec![
        FORMAT.into(),
        k.stamps.join("\n").into(),
        k.source_part.clone().into(),
        k.clip.clone().into(),
    ];
    for (path, hash, settings) in &k.pages {
        parts.push(format!("{path}\n{hash}\n{settings}").into());
    }
    parts.push(k.runtime.clone().into());
    parts.push(crate::js::js_num(k.fps).into());
    parts
}

/// The key the spans of [`EffectKey`] drawn at any size share (its size, scale and encoder left out): a clip still on a
/// sequence keeps its spans of every render size in use (a render at an output size of its own too). 64 hex
/// characters, never one [`effect_key`] gives.
pub fn effect_use_key(k: &EffectKey) -> String {
    let mut parts = use_parts(k);
    parts.push(b"any size".to_vec());
    sha(&parts.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

/// The cache key of [`EffectKey`]: 64 hex characters.
pub fn effect_key(k: &EffectKey) -> String {
    let mut parts = use_parts(k);
    parts.push(format!("{}x{}", k.size.0, k.size.1).into());
    parts.push(crate::js::js_num(k.scale).into());
    parts.push(k.encoder.clone().into());
    sha(&parts.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

/// The file name of span `[a, b)` of `key`, without its extension.
pub(crate) fn span_stem(key: &str, (a, b): (i64, i64)) -> String {
    format!("{key}-{a}-{b}")
}

/// `<key>-<a>-<b>` back into `(key, a, b)`; `None` for any other name.
fn parse_stem(stem: &str) -> Option<(&str, i64, i64)> {
    let (key, rest) = stem.split_at_checked(64)?;
    if !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    // The first frame can lie before the clip's own (a transition): the name then has a minus of its own.
    let rest = rest.strip_prefix('-')?;
    let at = rest.get(1..)?.find('-')? + 1;
    let (a, b) = (rest[..at].parse().ok()?, rest[at + 1..].parse().ok()?);
    (a < b).then_some((key, a, b))
}

/// The cached span of `key` that holds clip frames `span` (the shortest, when several do), its files touched; `None`
/// when none does, or the files a page loaded changed since. `clip_start` goes into the answer. Blocking.
pub fn covering(dir: &Path, key: &str, span: (i64, i64), clip_start: i64) -> Option<EffectFile> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut found: Vec<(i64, PathBuf, SpanInfo)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_str()?;
            let (k, a, b) = parse_stem(name.strip_suffix(".json")?)?;
            if k != key || a > span.0 || span.1 > b {
                return None;
            }
            let info: SpanInfo = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
            Some((b - a, p, info))
        })
        .collect();
    found.sort_by_key(|f| f.0);
    found.into_iter().find_map(|(_, json, info)| {
        let video = json.with_extension(ext_of(&info.encoder));
        // (Its name alone, after a power cut, is not the span.)
        if !ovs_disk::has_bytes(&video) {
            return None;
        }
        let project = dir.parent()?.parent()?;
        let same = info
            .loads
            .iter()
            .all(|(rel, stamp)| file_stamp(&project.join(rel)) == *stamp);
        if !same {
            return None;
        }
        touch(&video);
        touch(&json);
        Some(EffectFile {
            file: video.to_string_lossy().into_owned(),
            first: info.first,
            picture: info.picture,
            clip_start,
        })
    })
}

/// The file extension a span written with `encoder` has.
pub(crate) fn ext_of(encoder: &str) -> &'static str {
    if encoder == "utvideo" { "mkv" } else { "mp4" }
}

/// Prunes `<project>/cache/effects` after a render ends or a project opens (nothing while a render is `live`): the
/// spans that fit in [`EFFECT_CACHE_BYTES`] stay, those whose key or use key ([`effect_use_key`], in its `.json`) is in
/// `in_use` (the use keys of the clips with page effects still on a sequence) counted first, then the most recently
/// used; see [`prune_effect_files`].
pub async fn prune_effect_cache(project_dir: &Path, in_use: &HashSet<String>, live: bool) {
    if live {
        return;
    }
    let (dir, keep) = (effects_dir(project_dir), in_use.clone());
    let _ = tokio::task::spawn_blocking(move || {
        prune_effect_files(&dir, &keep, EFFECT_CACHE_BYTES, MIN_AGE)
    })
    .await;
}

/// The spans in use right now, by effects folder and key (once per use): a render holds every span it places from
/// before it first looks one up until it ends, a frame preview the spans its frame reads. Pruning never removes a span
/// whose key is held (in any folder: a superset is safe), nor the temp files and work folders of a folder with spans
/// held (a held span may be being made).
static HELD: std::sync::Mutex<Vec<(PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

fn held() -> std::sync::MutexGuard<'static, Vec<(PathBuf, String)>> {
    HELD.lock().unwrap_or_else(|p| p.into_inner())
}

/// Spans held in use (see [`HELD`]) until this is dropped.
#[derive(Debug, Default)]
pub struct SpanHold {
    held: Vec<(PathBuf, String)>,
}

impl SpanHold {
    /// Holds span key `key` of effects folder `dir`: pruning leaves it alone from now on.
    pub fn hold(&mut self, dir: &Path, key: &str) {
        let k = (dir.to_path_buf(), key.to_string());
        held().push(k.clone());
        self.held.push(k);
    }
}

impl Drop for SpanHold {
    fn drop(&mut self) {
        if self.held.is_empty() {
            return;
        }
        let mut all = held();
        for k in self.held.drain(..) {
            if let Some(i) = all.iter().position(|h| *h == k) {
                all.swap_remove(i);
            }
        }
    }
}

/// How many span holds of effects folder `dir` are taken now.
#[doc(hidden)]
pub fn spans_held_in(dir: &Path) -> usize {
    held().iter().filter(|(d, _)| d == dir).count()
}

/// [`prune_effect_cache`]'s work on `dir`, with its limits given. Nothing younger than `min_age` goes. A one-frame
/// span (a frame preview's) goes once a longer span of the same key holds its frame. Then the spans (a picture and its
/// `.json` together) are counted, those whose key or use key (in its `.json`) is in `in_use` first, each group most
/// recently used first, and those past `max_bytes` go: a project's spans in use are capped too. A `.json` or picture
/// without the other (a span cut short) goes once it is `min_age` old, and so do temp files (`.part`) and work folders
/// (`.pump-*`) left by a span that never finished; younger ones may be in use. A span held in use ([`SpanHold`]) never
/// goes, nor one used since it was looked at: [`prune_plan`] picks, [`prune_remove`] removes. Blocking.
pub fn prune_effect_files(dir: &Path, in_use: &HashSet<String>, max_bytes: u64, min_age: Duration) {
    let picked = prune_plan(dir, in_use, max_bytes, min_age);
    prune_remove(picked, min_age);
}

/// A span [`prune_plan`] picked: its key and files.
#[derive(Debug, Clone)]
pub struct Picked {
    key: String,
    files: Vec<PathBuf>,
}

/// The first half of [`prune_effect_files`]: looks at `dir` and picks the spans to remove, by their times now
/// (removing at once only the leftovers of spans that never finished). Blocking.
pub fn prune_plan(
    dir: &Path,
    in_use: &HashSet<String>,
    max_bytes: u64,
    min_age: Duration,
) -> Vec<Picked> {
    let mut picked = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else {
        return picked;
    };
    let now = SystemTime::now();
    let old = |t: SystemTime| now.duration_since(t).is_ok_and(|age| age >= min_age);
    // Each span's files, by stem.
    let mut spans: std::collections::HashMap<String, Vec<(PathBuf, SystemTime, u64)>> =
        Default::default();
    for e in rd.flatten() {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let at = m.modified().unwrap_or(now);
        // What a span that never finished left (a process killed before it cleaned up): its temp file, its work
        // folder. Young ones may still be in use.
        if name.contains(".part") || (m.is_dir() && name.starts_with(".pump-")) {
            // Not while a span of this folder is held: it may be the one being made.
            if old(at) && spans_held_in(dir) == 0 {
                let _ = if m.is_dir() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
            }
            continue;
        }
        if !m.is_file() {
            continue;
        }
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        if !matches!(ext, "json" | "mkv" | "mp4") || parse_stem(stem).is_none() {
            continue;
        }
        spans
            .entry(stem.to_string())
            .or_default()
            .push((p, at, m.len()));
    }
    // Whole spans: (in use, newest, bytes, key, [a, b), files).
    type Whole = (bool, SystemTime, u64, String, (i64, i64), Vec<PathBuf>);
    let mut whole: Vec<Whole> = vec![];
    for (stem, files) in spans {
        let Some((key, a, b)) = parse_stem(&stem) else {
            continue;
        };
        let newest = files.iter().map(|f| f.1).max().unwrap_or(now);
        if files.len() < 2 {
            // A picture without its `.json` (or the reverse): never usable (or being written: then held).
            if old(newest) {
                picked.push(Picked {
                    key: key.to_string(),
                    files: files.into_iter().map(|f| f.0).collect(),
                });
            }
            continue;
        }
        let bytes = files.iter().map(|f| f.2).sum();
        let key = key.to_string();
        let used = in_use.contains(&key)
            || files
                .iter()
                .find(|f| f.0.extension().is_some_and(|e| e == "json"))
                .and_then(|f| span_use_key(&f.0))
                .is_some_and(|u| in_use.contains(&u));
        whole.push((
            used,
            newest,
            bytes,
            key,
            (a, b),
            files.into_iter().map(|f| f.0).collect(),
        ));
    }
    // A one-frame span a longer span of its key holds: the longer one serves that frame.
    let held = |w: &Whole| {
        let (a, b) = w.4;
        b - a == 1
            && whole
                .iter()
                .any(|o| o.3 == w.3 && o.4.1 - o.4.0 > 1 && o.4.0 <= a && b <= o.4.1)
    };
    let (gone, mut whole): (Vec<Whole>, Vec<Whole>) =
        whole.clone().into_iter().partition(|w| held(w) && old(w.1));
    for w in gone {
        picked.push(Picked {
            key: w.3,
            files: w.5,
        });
    }
    whole.sort_by_key(|w| (std::cmp::Reverse(w.0), std::cmp::Reverse(w.1)));
    let mut bytes: u64 = 0;
    for (_, at, len, key, _, files) in whole {
        bytes = bytes.saturating_add(len);
        if bytes > max_bytes && old(at) {
            picked.push(Picked { key, files });
        }
    }
    picked
}

/// The use key ([`effect_use_key`]) a span's `.json` holds; `None` when it holds none or cannot be read. Blocking.
fn span_use_key(json: &Path) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct UseKey {
        use_key: Option<String>,
    }
    serde_json::from_slice::<UseKey>(&std::fs::read(json).ok()?)
        .ok()?
        .use_key
}

/// The second half of [`prune_effect_files`]: removes each picked span unless, at that moment, a use holds its key
/// or one of its files is younger than `min_age` (touched since it was picked: a render that started meanwhile). The
/// check and the removal hold the hold list's lock, so a use taking a hold waits for them. Blocking.
pub fn prune_remove(picked: Vec<Picked>, min_age: Duration) {
    let now = SystemTime::now();
    for Picked { key, files } in picked {
        let all = held();
        if all.iter().any(|(_, k)| *k == key) {
            continue;
        }
        let young = files.iter().any(|f| {
            std::fs::metadata(f)
                .and_then(|m| m.modified())
                .is_ok_and(|t| now.duration_since(t).map_or(true, |age| age < min_age))
        });
        if !young {
            remove_span(files);
        }
        drop(all);
    }
}

/// A span's files, the picture first: a `.json` left alone is pruned next time, a picture without one never read.
fn remove_span(mut files: Vec<PathBuf>) {
    files.sort_by_key(|f| f.extension().is_some_and(|e| e == "json"));
    for f in files {
        let _ = std::fs::remove_file(f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_names_round_trip() {
        let key = "ab".repeat(32);
        assert_eq!(
            parse_stem(&span_stem(&key, (10, 70))),
            Some((key.as_str(), 10, 70))
        );
        assert_eq!(
            parse_stem(&span_stem(&key, (-12, 0))),
            Some((key.as_str(), -12, 0))
        );
        assert_eq!(parse_stem(&format!("{key}-5-5")), None);
        assert_eq!(parse_stem("short-1-2"), None);
        assert_eq!(parse_stem(&format!("{key}-x-2")), None);
    }

    #[test]
    fn the_key_changes_with_each_part() {
        let base = EffectKey {
            stamps: vec!["a.mp4|1|2".into()],
            source_part: "[0:v]fps=30".into(),
            clip: "{}".into(),
            pages: vec![("effects/a.html".into(), "h".into(), "{}".into())],
            runtime: "r".into(),
            fps: 30.0,
            size: (320, 180),
            scale: 1.0,
            encoder: "utvideo".into(),
        };
        let k = effect_key(&base);
        assert_eq!(k.len(), 64);
        assert_eq!(effect_key(&base.clone()), k);
        let mut changed = vec![];
        let mut c = base.clone();
        c.pages[0].2 = r#"{"amount":2}"#.into();
        changed.push(c);
        let mut c = base.clone();
        c.size = (640, 360);
        changed.push(c);
        let mut c = base.clone();
        c.scale = 0.5;
        changed.push(c);
        let mut c = base.clone();
        c.encoder = "h264_nvenc".into();
        changed.push(c);
        let mut c = base.clone();
        c.stamps[0] = "a.mp4|1|3".into();
        changed.push(c);
        // The use key: the same for every size, scale and encoder, new for the rest.
        let u = effect_use_key(&base);
        assert_eq!(u.len(), 64);
        assert_ne!(u, k);
        for (i, c) in changed.iter().enumerate() {
            assert_eq!(effect_use_key(c) == u, (1..=3).contains(&i), "{c:?}");
        }
        for c in changed {
            assert_ne!(effect_key(&c), k, "{c:?}");
        }
    }
}
