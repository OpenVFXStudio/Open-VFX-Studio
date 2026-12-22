//! Sharing a style as one file, `.ovsstyle`: a zip with `style.ovs.json` (the record of one version plus `format: 1`,
//! without the project's folder, who saved it or when) and `refs/<sha256>.<png|jpg|webp>`, the pictures it names.
//!
//! [`import`] trusts nothing in the file: its size (120 MB), its entry count (14), every entry's name (only those two
//! kinds, so no `..`, no absolute path, no other folder), no links, each entry read with a cap (1 MB for the record,
//! 8 MB for a picture) whatever it declares, each picture's hash and kind (sniffed), and the record's limits, all
//! before anything is written. The style is then made by [`store::create`], in one rename, so a refused file leaves
//! `<home>/styles` as it was. Nothing in a style runs.
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use indexmap::IndexMap;
use ovs_project::Actor;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::store::{self, Draft};
use super::{Needs, RefSource, Style, StyleFrom, StyleFromImport, StyleRef};
use crate::errors::{ApiError, ApiResult};

/// The record's entry.
pub const RECORD: &str = "style.ovs.json";
/// The format this OVS writes and reads.
pub const FORMAT: u64 = 1;
/// The largest `.ovsstyle` file, and the most its entries may hold in all (120 MB).
pub const MAX_FILE: u64 = 120 * 1024 * 1024;
/// The most entries: the record and 12 pictures, and one spare.
pub const MAX_ENTRIES: usize = 14;
/// The largest record (1 MB).
pub const MAX_RECORD: usize = 1024 * 1024;

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(e.to_string())
}

fn sha_hex(b: &[u8]) -> String {
    crate::jobs::hex(&Sha256::digest(b))
}

/// 409 `Exists`: export never writes over a file.
fn exists(dest: &Path) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "Exists",
        format!(
            "{} is there already: choose another file name.",
            dest.display()
        ),
    )
    .with_fields(json!({ "path": dest, "whyCode": "exists" }))
}

/// The record as shared: `format` first, then the version's fields without `by`, `at` and the project's folder.
fn shared_record(s: &Style) -> ApiResult<Value> {
    let Value::Object(mut o) = serde_json::to_value(s).map_err(internal)? else {
        return Err(ApiError::internal("a style is not a JSON object"));
    };
    o.shift_remove("by");
    o.shift_remove("at");
    if let Some(Value::Object(p)) = o.get_mut("from").and_then(|f| f.get_mut("project")) {
        p.shift_remove("dir");
    }
    let mut out = Map::new();
    out.insert("format".into(), json!(FORMAT));
    out.extend(o);
    Ok(Value::Object(out))
}

/// Whether `p`'s name ends in `.ovsstyle` (any case).
fn is_style_file(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("ovsstyle"))
}

/// Writes version `version` of style `id` (the newest without it) as a `.ovsstyle` file at `dest`, which must not be
/// there yet (409 `Exists`: the studio's save dialog asks the user first). 400 unless `dest` ends in `.ovsstyle` (any
/// case), so export never writes a file of another kind (`x.cmd`); 404 `StyleNotFound` without such a style; 400 when
/// the folder is not there or cannot be written to. Returns `dest`.
pub fn export(home: &Path, id: &str, version: Option<u32>, dest: &Path) -> ApiResult<PathBuf> {
    if !is_style_file(dest) {
        return Err(ApiError::invalid(format!(
            "path: {} must end in .ovsstyle (a style file's name)",
            dest.display()
        )));
    }
    let newest = store::get(home, id).ok_or_else(|| store::not_found(id))?;
    let s = match version {
        Some(n) if n != newest.version => store::get_version(home, id, n)
            .ok_or_else(|| ApiError::not_found(format!("style {id} has no version {n}")))?,
        _ => newest,
    };
    if std::fs::symlink_metadata(dest).is_ok() {
        return Err(exists(dest));
    }
    let record = serde_json::to_vec_pretty(&shared_record(&s)?).map_err(internal)?;
    if record.len() > MAX_RECORD {
        return Err(ApiError::invalid(format!(
            "the style {} is too big to share: its record is over 1 MB ({} bytes)",
            s.name,
            record.len()
        )));
    }
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    // Pictures are compressed already.
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file(RECORD, deflated).map_err(internal)?;
    z.write_all(&record).map_err(internal)?;
    let mut seen = HashSet::new();
    for r in &s.refs {
        if !seen.insert(r.file.as_str()) {
            continue;
        }
        let p = store::ref_path(home, id, &r.file).ok_or_else(|| {
            ApiError::internal(format!("the style {id} has lost its picture {}", r.file))
        })?;
        let b = std::fs::read(&p).map_err(internal)?;
        z.start_file(format!("refs/{}", r.file), stored)
            .map_err(internal)?;
        z.write_all(&b).map_err(internal)?;
    }
    let bytes = z.finish().map_err(internal)?.into_inner();
    // `create_new`: a file made there meanwhile is never written over either.
    let mut f = match std::fs::OpenOptions::new()
        .write(true)
        // Flushed: below, before its name is told.
        .create_new(true)
        .open(dest)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(exists(dest)),
        Err(e) => {
            return Err(ApiError::invalid(format!(
                "cannot write {}: {e}",
                dest.display()
            )));
        }
    };
    if let Err(e) = f.write_all(&bytes).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(dest);
        return Err(ApiError::internal(format!(
            "could not write {}: {e}",
            dest.display()
        )));
    }
    Ok(dest.to_path_buf())
}

/// What import takes from a record; the rest (id, version, change, from, by, at) is the importing OVS's own.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Shared {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    doc: String,
    #[serde(default)]
    words: IndexMap<String, String>,
    #[serde(default)]
    data: Option<Map<String, Value>>,
    #[serde(default)]
    refs: Vec<StyleRef>,
    #[serde(default)]
    needs: Needs,
}

/// A picture entry's name: `refs/<64 lowercase hex>.<png|jpg|webp>`; its hash and extension.
fn ref_entry(name: &str) -> Option<(&str, &str)> {
    let (sha, ext) = name.strip_prefix("refs/")?.split_once('.')?;
    (sha.len() == 64
        && sha.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(ext, "png" | "jpg" | "webp"))
    .then_some((sha, ext))
}

/// The entry count the zip's end record declares (when it is not a ZIP64 one), read before the zip is opened so a
/// file declaring a million entries is refused without reading them.
fn declared_entries(b: &[u8]) -> Option<usize> {
    const EOCD: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
    let from = b.len().saturating_sub(22 + 65535);
    let at = from + b[from..].windows(4).rposition(|w| w == EOCD)?;
    let n = u16::from_le_bytes([*b.get(at + 10)?, *b.get(at + 11)?]);
    (n != u16::MAX).then_some(usize::from(n))
}

/// Reads every entry of `.ovsstyle` bytes, by name, each checked (name, no link or folder, once, capped). The reason
/// a file is refused otherwise.
fn read_entries(bytes: &[u8]) -> Result<IndexMap<String, Vec<u8>>, String> {
    let too_many = |n: usize| format!("it has {n} entries; a style file has at most {MAX_ENTRIES}");
    let declared = declared_entries(bytes);
    if let Some(n) = declared
        && n > MAX_ENTRIES
    {
        return Err(too_many(n));
    }
    let mut z = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("it is not a .ovsstyle file (not a zip: {e})"))?;
    if z.len() > MAX_ENTRIES {
        return Err(too_many(z.len()));
    }
    // The zip reader keeps one entry per name: fewer entries than declared means a name is in it twice.
    if declared.is_some_and(|n| n != z.len()) {
        return Err("a name is in it twice".into());
    }
    let mut out = IndexMap::new();
    let mut total = 0u64;
    for i in 0..z.len() {
        let f = z
            .by_index(i)
            .map_err(|e| format!("entry {} cannot be read ({e})", i + 1))?;
        let name = f
            .name()
            .map_err(|e| format!("entry {} has a name that cannot be read ({e})", i + 1))?
            .into_owned();
        let cap = if name == RECORD {
            MAX_RECORD
        } else if ref_entry(&name).is_some() {
            store::MAX_REF_BYTES
        } else {
            return Err(format!(
                "{name:?} is not a file a style has (only {RECORD} and refs/<sha256>.<png|jpg|webp>)"
            ));
        };
        if f.is_symlink() || !f.is_file() {
            return Err(format!("{name:?} is a link or a folder, not a file"));
        }
        if out.contains_key(&name) {
            return Err(format!("{name:?} is in it twice"));
        }
        let what = if cap == MAX_RECORD { "1 MB" } else { "8 MB" };
        if f.size() > cap as u64 {
            return Err(format!("{name:?} is over {what}"));
        }
        let mut b = Vec::new();
        f.take(cap as u64 + 1)
            .read_to_end(&mut b)
            .map_err(|e| format!("{name:?} cannot be read ({e})"))?;
        if b.len() > cap {
            return Err(format!("{name:?} is over {what}"));
        }
        total += b.len() as u64;
        if total > MAX_FILE {
            return Err("it holds over 120 MB".into());
        }
        out.insert(name, b);
    }
    Ok(out)
}

/// Reads `src` whole, at most 120 MB.
fn read_file(src: &Path, file: &str) -> ApiResult<Vec<u8>> {
    let bad = |why: String| ApiError::invalid(format!("{file}: {why}"));
    let meta = std::fs::metadata(src)
        .ok()
        .filter(|m| m.is_file())
        .ok_or_else(|| bad(format!("there is no file at {}", src.display())))?;
    if meta.len() > MAX_FILE {
        return Err(bad(format!(
            "over 120 MB ({} bytes); a style file is at most {MAX_FILE} bytes",
            meta.len()
        )));
    }
    let mut b = Vec::new();
    std::fs::File::open(src)
        .and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut b))
        .map_err(|e| bad(format!("cannot be read ({e})")))?;
    if b.len() as u64 > MAX_FILE {
        return Err(bad("over 120 MB".into()));
    }
    Ok(b)
}

/// The first of `<name> (2)`, `<name> (3)`, … no style has (any case), cut to fit 80 characters.
fn next_free(home: &Path, name: &str) -> String {
    let taken: HashSet<String> = store::list(home)
        .iter()
        .map(|s| s.name.trim().to_lowercase())
        .collect();
    let base = name.trim();
    (2u32..)
        .map(|n| {
            let tail = format!(" ({n})");
            let room = store::MAX_NAME.saturating_sub(tail.chars().count());
            let head: String = base.chars().take(room).collect();
            format!("{}{tail}", head.trim_end())
        })
        .find(|c| !taken.contains(&c.to_lowercase()))
        .expect("a free name")
}

/// Makes a new style from the `.ovsstyle` file at `src`, named `name` (the file's name for it without one), at version
/// 1 with `from.import` and `change: "Imported from <file>"`; `by` is who imports it. Everything is checked before
/// anything is written: 400 for a file that is broken, hostile or past a limit; 409 `StyleExists` with `next` (the
/// first free `<name> (2)`, `<name> (3)`, …) when the name is taken.
pub fn import(
    home: &Path,
    src: &Path,
    name: Option<String>,
    by: Option<Actor>,
) -> ApiResult<Style> {
    let file = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| {
            ApiError::invalid(format!("{} is not a style file's path", src.display()))
        })?;
    let bad = |why: String| ApiError::invalid(format!("{file}: {why}"));
    // The file's bytes go once its entries are read.
    let entries = read_entries(&read_file(src, &file)?).map_err(bad)?;
    let record = entries
        .get(RECORD)
        .ok_or_else(|| bad(format!("it has no {RECORD}, so it is not a style file")))?;
    let v: Value = serde_json::from_slice(record)
        .map_err(|e| bad(format!("its {RECORD} cannot be read ({e})")))?;
    match v.get("format").and_then(Value::as_u64) {
        Some(FORMAT) => {}
        Some(n) if n > FORMAT => {
            return Err(bad(format!(
                "format {n}: made by a newer OVS (this one reads format {FORMAT}); update OVS first"
            )));
        }
        Some(n) => {
            return Err(bad(format!(
                "its {RECORD} says format {n}, which no OVS writes, so it is not a style file"
            )));
        }
        None => {
            return Err(bad(format!(
                "its {RECORD} has no format, so it is not a style file"
            )));
        }
    }
    let shared: Shared =
        serde_json::from_value(v).map_err(|e| bad(format!("its {RECORD} cannot be read ({e})")))?;
    // Before any picture is read: a record naming one picture thousands of times would copy it that often.
    if shared.refs.len() > store::MAX_REFS {
        return Err(bad(format!(
            "it names {} pictures; a style has at most {}",
            shared.refs.len(),
            store::MAX_REFS
        )));
    }
    // Each picture entry is hashed and sniffed once, however often the record names it.
    let mut checked: HashMap<&str, Result<(), String>> = HashMap::new();
    for (name, b) in &entries {
        if let Some((sha, ext)) = ref_entry(name) {
            let ok = if sha_hex(b) != sha {
                Err(format!(
                    "{name} does not match its hash; the file is damaged or was changed"
                ))
            } else if store::picture_ext(b) != Some(ext) {
                Err(format!("{name} is not a {ext} picture"))
            } else {
                Ok(())
            };
            checked.insert(name.as_str(), ok);
        }
    }
    let mut named = HashSet::new();
    let mut refs = Vec::with_capacity(shared.refs.len());
    for (i, r) in shared.refs.iter().enumerate() {
        let entry = format!("refs/{}", r.file);
        let b = entries
            .get(&entry)
            .ok_or_else(|| bad(format!("refs[{i}]: the file has no {entry}")))?;
        let (sha, _) = ref_entry(&entry).expect("an entry's name was checked");
        if r.sha256 != sha {
            return Err(bad(format!(
                "refs[{i}]: {entry} does not match its hash; the file is damaged or was changed"
            )));
        }
        if let Some(Err(why)) = checked.get(entry.as_str()) {
            return Err(bad(format!("refs[{i}]: {why}")));
        }
        named.insert(entry);
        refs.push(RefSource::Bytes {
            bytes: b.clone(),
            kind: r.kind,
            label: r.label.clone(),
        });
    }
    if let Some(extra) = entries
        .keys()
        .find(|k| k.as_str() != RECORD && !named.contains(*k))
    {
        return Err(bad(format!("{extra} is not named by the style")));
    }
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or(shared.name);
    let draft = Draft {
        description: shared.description,
        doc: shared.doc,
        words: shared.words,
        data: shared.data,
        refs,
        needs: shared.needs,
        change: Some(format!("Imported from {file}")),
        from: Some(StyleFrom {
            import: Some(StyleFromImport { file }),
            ..Default::default()
        }),
        by,
    };
    match store::create(home, &name, draft) {
        Err(e) if e.code == "StyleExists" => {
            let next = next_free(home, &name);
            let mut fields = e.fields.map(|f| *f).unwrap_or_default();
            fields.insert("next".into(), json!(next));
            Err(ApiError::new(
                StatusCode::CONFLICT,
                "StyleExists",
                format!(
                    "A style named {} is there already: import it under another name, such as {next}.",
                    name.trim()
                ),
            )
            .with_fields(Value::Object(fields)))
        }
        r => r,
    }
}
