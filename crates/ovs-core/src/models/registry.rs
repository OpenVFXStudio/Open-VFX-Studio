//! The verified model list, online (spec: model store). `index.json` says of each entry what the library shows and names
//! its files with SHA-256 ([`super::list`]); it is signed with Ed25519 (`index.json.sig`, hex), and the app trusts only
//! [`REGISTRY_PUBLIC_KEY`]. A refresh asks for the signature, and for the list when that is another one. Of the entries'
//! files it fetches only a newer version of what is installed, for this kind of PC; it is taken only when all of it
//! checks out. Recipes a user has installed stay even when a new list drops them; those of models on a drive that is
//! away come back with it ([`super::kept`]).
//!
//! The same signed index may also carry verified add-ons (`addons`: entries whose files are `addons/<file>` on the
//! site) and blocked file hashes (`blocked: [{sha256, why}]`). They are checked in the same pass: one bad file ignores
//! the whole list. They land in `<home>/registry/addons` (`<id>.json` each, and `blocked.json`). `addons` present
//! replaces the add-on entries; `blocked` present replaces `blocked.json`; a field that is absent leaves its part
//! of that folder as it is. `scripts/registry-sign.mjs` makes and signs lists.
//!
//! The list is that of the public model collection ([`COLLECTION`]). It is fetched when the one here is a day old
//! ([`refresh_when_due`]): when a person or an agent looks at the library, and by itself only while a model of it is
//! installed ([`watch`]: a newer version is said, never taken), or for a model OVS brought itself once
//! ([`bring_left_behind`]). The request says nothing of the person but that it is OVS. What somebody between OVS and the site can do: withhold a new list (its age is shown),
//! or serve an old one to an OVS that never had a newer one (not older than [`REGISTRY_FLOOR`]). An older list than the
//! one here, a changed file and a made-up list are all refused.
//!
//! The maintainers' key is on one PC. When it is lost, the next OVS brings a new public key; an OVS from before it goes
//! on with the last list it has, and says that new entries need a newer one ([`for_a_newer_ovs`]).
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};

use super::collection::Seen;
use super::list::{self, Index};
use super::{Models, builds, folder, kept};

/// The public collection's repository on GitHub (`owner/name`; empty: OVS fetches nothing). The one place that names it.
pub const COLLECTION: &str = "OpenVFXStudio/ovs-model-adapters";

/// When the newest list known at this release was made (its `generated`; empty: none was). An older one is an old copy
/// served again, which an OVS that has no list yet could not tell otherwise. Set at each release.
pub const REGISTRY_FLOOR: &str = "2026-12-29T18:55:40.578Z";

/// The maintainer's public key (its private half lives outside the repository).
pub const REGISTRY_PUBLIC_KEY: [u8; 32] = [
    0xc6, 0x13, 0x85, 0xf7, 0xa7, 0x32, 0x6e, 0x2b, 0x88, 0x2c, 0x6c, 0x77, 0x87, 0xc8, 0x4d, 0x73,
    0x6f, 0xa7, 0x4b, 0x24, 0x03, 0x66, 0x47, 0xf8, 0xfc, 0xa4, 0x4d, 0x8c, 0x69, 0xcb, 0x84, 0x77,
];

/// Where the online list lives: `OVS_REGISTRY_URL` (empty: nowhere), else the [`COLLECTION`]'s. `None` = only the list
/// the app shipped with.
pub fn registry_url() -> Option<String> {
    let url = std::env::var("OVS_REGISTRY_URL").unwrap_or_else(|_| {
        if COLLECTION.is_empty() {
            String::new()
        } else {
            format!("https://raw.githubusercontent.com/{COLLECTION}/main/models")
        }
    });
    Some(url.trim_end_matches('/').to_string()).filter(|u| !u.is_empty())
}

/// The page of entry `id` in the collection.
pub(super) fn page(id: &str) -> Option<String> {
    (!COLLECTION.is_empty())
        .then(|| format!("https://github.com/{COLLECTION}/tree/main/models/{id}"))
}

/// What a list may weigh: the index (about 2 KB an entry), its signature, one file, and how many entries. A real one
/// is far below.
pub(super) const MAX_INDEX: u64 = 24 << 20;
pub(super) const MAX_SIG: u64 = 4 << 10;
pub(super) const MAX_FILE: u64 = 4 << 20;
const MAX_ENTRIES: usize = 5000;

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// A safe single path part (recipe ids and file names): no separators, no `..`.
pub(super) fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// The files an entry may have beside its page: the recipe, adapters, package locks, its family (a model of several
/// parts), and the makers' licence and notice (texts: kept beside the adapter that follows their code, never run).
pub(super) fn entry_file(s: &str) -> bool {
    plain(s)
        && ([
            "recipe.json",
            "family.json",
            "family.py",
            "LICENSE",
            "NOTICE",
        ]
        .contains(&s)
            || (s.starts_with("adapter") && s.ends_with(".py"))
            || (s.starts_with("lock") && s.ends_with(".txt")))
}

/// Whether `sig` (hex) is the signature of `index` by `key`.
pub(super) fn signed(index: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<bool, String> {
    let sig = unhex(&String::from_utf8_lossy(sig))
        .and_then(|b| Signature::from_slice(&b).ok())
        .ok_or("the model list's signature is unreadable")?;
    Ok(key.verify(index, &sig).is_ok())
}

/// `url`; `what` it is, for the person when it does not come.
pub(super) async fn get(m: &Models, url: String, max: u64, what: &str) -> Result<Vec<u8>, String> {
    let f = m.fetch.clone();
    tokio::task::spawn_blocking(move || f.get_capped(&url, max))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("could not download {what}: {e}"))
}

/// Fetches, checks and installs the list at `base`; returns how many recipes it has.
pub async fn refresh(m: &Models, base: &str) -> Result<usize, String> {
    refresh_with_key(m, base, &REGISTRY_PUBLIC_KEY).await
}

pub async fn refresh_with_key(m: &Models, base: &str, key: &[u8; 32]) -> Result<usize, String> {
    let base = base.trim_end_matches('/');
    let whose = VerifyingKey::from_bytes(key).map_err(|e| e.to_string())?;
    let what = "the model list";
    let sig_text = get(m, format!("{base}/index.json.sig"), MAX_SIG, what).await?;
    // The same signature: the same list, which is here.
    let had = kept::home_list(m)
        .filter(|(index, sig)| *sig == sig_text && signed(index, sig, &whose) == Ok(true));
    let index_bytes = match had {
        Some((index, _)) => index,
        None => get(m, format!("{base}/index.json"), MAX_INDEX, what).await?,
    };
    if !signed(&index_bytes, &sig_text, &whose)? {
        for_a_newer_ovs(m);
        return Err("the model list's signature does not match: ignored".into());
    }
    let mut index: Index = serde_json::from_slice(&index_bytes)
        .map_err(|e| format!("the model list is unreadable: {e}"))?;
    if index.version != list::VERSION {
        if index.version > list::VERSION {
            for_a_newer_ovs(m);
        }
        return Err(format!(
            "the model list is version {}, which this OVS does not read",
            index.version
        ));
    }
    let count = index.recipes.len();
    if count > MAX_ENTRIES {
        return Err("the model list is too long: ignored".into());
    }
    if let Some(why) = too_old(index.generated.as_deref(), floor(key)) {
        return Err(why);
    }
    let target = m.paths.registry_recipes();
    let new = list::check(&mut index, &target)?;
    let gpu = m.gpu().await;
    let _one_at_a_time = m.registry_lock.lock().await;
    let root = target.parent().unwrap_or(Path::new(".")).to_path_buf();
    // A list older than the one already accepted could bring back a recipe the maintainer withdrew.
    // Only among lists of one key: a new key (the old one was lost or stolen) starts anew, or a thief's list dated far
    // ahead would shut out every later one.
    let last = super::collection::seen(m);
    let signed_with = hex(whose.as_bytes());
    if let Some(why) = last
        .generated
        .as_deref()
        .filter(|_| last.key.as_ref().is_none_or(|k| *k == signed_with))
        .and_then(|last| too_old(index.generated.as_deref(), last))
    {
        return Err(why);
    }
    let newer_target = m.paths.registry_newer();
    let newer_staging = root.join(format!(".incoming-newer-{}", crate::jobs::random_uuid()));
    let staging = root.join(format!(".incoming-{}", crate::jobs::random_uuid()));
    let addons_target = m.paths.registry_addons();
    let addons_staging = root.join(format!(".incoming-addons-{}", crate::jobs::random_uuid()));
    let result = async {
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&newer_staging).map_err(|e| e.to_string())?;
        if index.addons.is_some() || index.blocked.is_some() {
            std::fs::create_dir_all(&addons_staging).map_err(|e| e.to_string())?;
            // What the list does not mention stays: the old entries when it has no `addons`, the old blocked
            // hashes when it has no `blocked`.
            if let Ok(rd) = std::fs::read_dir(&addons_target) {
                for old in rd.flatten().filter(|o| o.path().is_file()) {
                    let is_blocked = old.file_name() == super::addons::BLOCKED_FILE;
                    if (is_blocked && index.blocked.is_none())
                        || (!is_blocked && index.addons.is_none())
                    {
                        std::fs::copy(old.path(), addons_staging.join(old.file_name()))
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        for e in index.addons.iter().flatten() {
            if !plain(&e.id) {
                return Err(format!("the model list has a bad id {:?}", e.id));
            }
            for f in &e.files {
                // An add-on entry is the one file `addons/<id>.json`.
                if f.path != format!("{}.json", e.id) {
                    return Err(format!("the model list has a bad file {:?}", f.path));
                }
                let here = std::fs::read(addons_target.join(&f.path)).ok();
                let bytes = match here.filter(|b| f.is(b)) {
                    Some(b) => b,
                    None => list::get_file(m, Some(base), "addons", f).await?,
                };
                // Flushed: with its folder, as the list is put in place (`swap_in`).
                std::fs::write(addons_staging.join(&f.path), bytes).map_err(|e| e.to_string())?;
            }
        }
        if let Some(blocked) = &index.blocked {
            for b in blocked {
                if b.sha256.len() != 64 || unhex(&b.sha256).is_none() {
                    return Err(format!(
                        "the model list has a bad blocked hash {:?}",
                        b.sha256
                    ));
                }
            }
            // Flushed: as above.
            std::fs::write(
                addons_staging.join(super::addons::BLOCKED_FILE),
                serde_json::to_vec(blocked).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        }
        // Installed models keep the recipe they were installed with (its files and packages are what is on disk),
        // whether the new list changed their entry or dropped it. A new version reaches them when the user takes the
        // update: it waits in `newer` until then.
        // Which are installed is not known while their drive is away: the list is fetched another time.
        let _held = folder::use_in(&m.paths.home).map_err(|c| c.to_string())?;
        for old in std::fs::read_dir(&target).into_iter().flatten().flatten() {
            let id = old.file_name().to_string_lossy().to_string();
            let Some(files) = kept::read(&old.path()).filter(|_| plain(&id)) else {
                continue;
            };
            let here = super::collection::id_here(&old.path());
            let entry = new.entries.get(&id);
            // (What is not checked, or of another version than the one here, is not installed.)
            let installed = m.paths.marked(&here)
                && super::checked::knows(&m.paths.home, &here)
                && kept::is_of(m, &here, &old.path());
            // One whose install is under way stays too, when this list has just that version of it.
            if installed || entry.is_some_and(|e| e.is_just(&files)) {
                kept::write_all(&staging.join(&id), &files).map_err(|e| e.to_string())?;
            }
            let Some(entry) = entry.filter(|_| installed) else {
                continue;
            };
            let now = builds::for_pc(entry.card.clone(), m.place().os, &gpu);
            let waits = newer_target.join(&id);
            let mut latest = kept::Files::new();
            for f in entry.files_for(now.entry.build.as_ref().map(|b| b.key.as_str())) {
                let had = files.get(&f.path).filter(|b| f.is(b)).cloned();
                let had = had.or_else(|| {
                    let b = std::fs::read(waits.join(&f.path)).ok();
                    b.filter(|b| f.is(b))
                });
                let bytes = match had {
                    Some(b) => b,
                    None => list::get_file(m, Some(base), &id, f).await?,
                };
                latest.insert(f.path.clone(), bytes);
            }
            let to = newer_staging.join(&id);
            if latest != files {
                kept::write_all(&to, &latest).map_err(|e| e.to_string())?;
                if !super::collection::is_update(m, &here, &old.path(), &to) {
                    std::fs::remove_dir_all(&to).map_err(|e| e.to_string())?;
                }
            }
        }
        // The code of a model OVS brought itself once: what else it needs is here since then.
        let left_behind = super::collection::left_behind(m);
        for id in &left_behind {
            if let Some(entry) = new.entries.get(*id) {
                let now = builds::for_pc(entry.card.clone(), m.place().os, &gpu);
                let mut files = kept::Files::new();
                for f in entry.files_for(now.entry.build.as_ref().map(|b| b.key.as_str())) {
                    files.insert(f.path.clone(), list::get_file(m, Some(base), id, f).await?);
                }
                kept::write_all(&staging.join(id), &files).map_err(|e| e.to_string())?;
            }
        }
        // The list goes in first, then the add-ons: should a move fail, the recipes (what installed models depend on)
        // are as they were, and the next refresh puts the rest in order.
        kept::keep_list(m, &index_bytes, &sig_text)
            .map_err(|e| format!("the model list could not be kept: {e}"))?;
        if addons_staging.exists() {
            swap_in(&addons_staging, &addons_target)?;
        }
        swap_in(&newer_staging, &newer_target)?;
        swap_in(&staging, &target)?;
        write_seen(
            m,
            &Seen {
                at: crate::jobs::now_ms(),
                ovs: Some(crate::VERSION.into()),
                failed_at: None,
                again: false,
                count,
                generated: index.generated.clone(),
                from: Some(base.to_string()),
                key: Some(signed_with),
                needs_newer: false,
                left_out: new.left_out,
                withdrawn: index.withdrawn.clone().unwrap_or(last.withdrawn),
            },
        );
        kept::bring_waiting(m);
        for id in left_behind {
            if let Err(e) = kept::heal(m, id) {
                eprintln!("warning: the files of {id} were not kept: {e}");
            }
        }
        Ok(count)
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_dir_all(&addons_staging);
        let _ = std::fs::remove_dir_all(&newer_staging);
    }
    result
}

/// When the list `index` was made, and the entries it names.
pub(super) fn about(index: &[u8]) -> (Option<String>, Vec<String>) {
    match serde_json::from_slice::<Index>(index) {
        Ok(i) => (i.generated, i.recipes.into_iter().map(|e| e.id).collect()),
        Err(_) => (None, Vec::new()),
    }
}

/// The oldest list signed with `key` that is taken: [`REGISTRY_FLOOR`] is about the collection's own lists only.
pub(super) fn floor(key: &[u8; 32]) -> &'static str {
    if *key == REGISTRY_PUBLIC_KEY {
        REGISTRY_FLOOR
    } else {
        ""
    }
}

/// Why a list made at `new` is refused beside one made at `last` (empty: none): it is older, or does not say when it
/// was made.
pub(super) fn too_old(new: Option<&str>, last: &str) -> Option<String> {
    let older = !last.is_empty() && new.is_none_or(|n| n < last);
    older.then(|| {
        format!(
            "the model list from {} is older than the one already here ({last}): ignored",
            new.unwrap_or("an unknown time")
        )
    })
}

/// Remembers that the list there now is not for this OVS: signed with a key it does not know (a new one comes with a new
/// version) or written in a later form. The library says so; the list here stays.
fn for_a_newer_ovs(m: &Models) {
    write_seen(
        m,
        &Seen {
            needs_newer: true,
            ..super::collection::seen(m)
        },
    );
}

/// What the last fetch left ([`super::collection::seen`]).
pub(super) fn fetched_file(m: &Models) -> PathBuf {
    m.paths.home.join("registry").join("fetched.json")
}

pub(super) fn write_seen(m: &Models, s: &Seen) {
    let file = fetched_file(m);
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
    let _ = ovs_disk::write_whole(&file, serde_json::to_vec(s).unwrap_or_default());
}

const HOUR: i64 = 3600 * 1000;

/// How long after a failed fetch the next one may be while a model waits for its code.
const SOON: i64 = 5 * 60 * 1000;

/// How long an agent's search waits for a list that is due.
const WAIT: Duration = Duration::from_secs(8);

/// Fetches the online list when one is set up and the one here is a day old (after a failure: an hour later), beside
/// whoever asked; `wait`: at most [`WAIT`] for it. Returns whether it is still coming.
pub async fn refresh_when_due(m: &Arc<Models>, wait: bool) -> bool {
    let Some(base) = registry_url() else {
        return false;
    };
    refresh_when_due_from(m, &base, &REGISTRY_PUBLIC_KEY, wait).await
}

/// Asks for the list when a model OVS brought itself once lacks its code here: projects may be made with it before
/// anybody looks at the library. The PC may still be offline: again until it is here.
pub async fn bring_left_behind(m: Arc<Models>) {
    while registry_url().is_some() && !super::collection::left_behind(&m).is_empty() {
        refresh_when_due(&m, false).await;
        tokio::time::sleep(Duration::from_millis(SOON as u64)).await;
    }
}

/// While OVS runs: the list once a day when a model of it is installed, so that who does not open the library learns of
/// a newer version too.
pub async fn watch(m: Arc<Models>) {
    while registry_url().is_some() {
        let here = m.clone();
        let any = move || super::collection::any_installed(&here);
        if tokio::task::spawn_blocking(any).await.unwrap_or(false) {
            refresh_when_due(&m, false).await;
        }
        tokio::time::sleep(Duration::from_millis(HOUR as u64)).await;
    }
}

/// [`refresh_when_due`] of the list at `base` signed with `key` (tests have their own).
pub async fn refresh_when_due_from(
    m: &Arc<Models>,
    base: &str,
    key: &[u8; 32],
    wait: bool,
) -> bool {
    if !due(m) {
        return false;
    }
    let (m, base, key) = (m.clone(), base.to_string(), *key);
    let coming = tokio::spawn(async move {
        let _one = m.registry_due.lock().await;
        if !due(&m) {
            return;
        }
        if let Err(e) = refresh_with_key(&m, &base, &key).await {
            eprintln!("warning: the model list was not refreshed: {e}");
            write_seen(
                &m,
                &Seen {
                    failed_at: Some(crate::jobs::now_ms()),
                    ..super::collection::seen(&m)
                },
            );
        }
    });
    !wait || tokio::time::timeout(WAIT, coming).await.is_err()
}

/// No fetch failed within the hour ([`SOON`] in that case), and the list here is a day old (an hour, where it is to bring the code of a model
/// that was OVS's own), came with another version of OVS, does not read, or lacks files an update needs ([`Seen::again`]). A time in the future (the PC's clock was wrong) counts as long ago.
fn due(m: &Models) -> bool {
    let (s, now) = (super::collection::seen(m), crate::jobs::now_ms());
    let within = |at: i64, for_: i64| (0..for_).contains(&(now - at));
    let (day, pause) = match super::collection::left_behind(m).is_empty() {
        true => (24, HOUR),
        false => (1, SOON),
    };
    let ours = s.ovs.as_deref() == Some(crate::VERSION);
    let good = ours && within(s.at, day * HOUR) && !s.again && list::here(m).reads;
    !good && !s.failed_at.is_some_and(|at| within(at, pause))
}

const OLD: &str = ".old-";

/// Puts the new list (`staging`) where the old one is. The old one is moved aside first and moved back when the
/// new one cannot be put in place, so a failure never leaves no list; when OVS ends in between, [`put_back`] does it.
pub(super) fn swap_in(staging: &Path, target: &Path) -> Result<(), String> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let backup = target.with_file_name(format!("{OLD}{name}-{}", crate::jobs::random_uuid()));
    let had_old = target.exists();
    if had_old {
        // Not flushed: the old list, moved aside and back.
        std::fs::rename(target, &backup).map_err(|e| e.to_string())?;
    }
    if let Err(e) = ovs_disk::publish(staging, target) {
        if had_old {
            // Not flushed: as above.
            let _ = std::fs::rename(&backup, target);
        }
        return Err(e.to_string());
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&backup);
    }
    Ok(())
}

/// Puts back what [`swap_in`] had moved aside when OVS ended before the new one was in place, and removes what it had
/// not removed yet. At the start only: no other OVS runs on this home and nothing is served yet.
pub fn put_back(m: &Models) {
    let recipes = m.paths.registry_recipes();
    let root = m.paths.home.join("registry");
    for dir in [&root, &recipes] {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // `.old-<name>-<uuid>`
            let of = name
                .strip_prefix(OLD)
                .and_then(|n| {
                    n.len()
                        .checked_sub(37)
                        .and_then(|at| n.split_at_checked(at))
                })
                .filter(|(n, id)| plain(n) && id.starts_with('-'));
            let Some((of, _)) = of else { continue };
            let to = dir.join(of);
            // Not flushed: it was on the disk already.
            if std::fs::symlink_metadata(&to).is_ok() {
                let _ = std::fs::remove_dir_all(e.path());
            } else if let Err(e) = std::fs::rename(e.path(), &to) {
                eprintln!("warning: {} was not put back: {e}", to.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder removed when the test ends.
    struct Dir(std::path::PathBuf);
    impl Dir {
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_list_from_before_this_release_is_refused_when_it_is_ours() {
        // An OVS that names the collection knows the list it was released with.
        assert!(!COLLECTION.is_empty() && REGISTRY_FLOOR.starts_with("202"));
        let ours = floor(&REGISTRY_PUBLIC_KEY);
        assert!(too_old(Some("2026-12-24T10:02:57.952Z"), ours).is_some());
        assert!(too_old(None, ours).is_some());
        assert!(too_old(Some(REGISTRY_FLOOR), ours).is_none());
        assert!(too_old(Some("2020-01-01T00:00:00.000Z"), floor(&[7; 32])).is_none());
    }

    #[test]
    fn a_failed_swap_keeps_the_old_list() {
        let dir = std::env::temp_dir().join(format!("ovs-swap-{}", crate::jobs::random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = Dir(dir);
        let target = root.path().join("recipes");
        std::fs::create_dir_all(target.join("old")).unwrap();
        std::fs::write(target.join("old").join("recipe.json"), "{}").unwrap();
        // The new list is missing, so moving it in fails.
        let e = swap_in(&root.path().join(".incoming-gone"), &target);
        assert!(e.is_err());
        assert!(target.join("old").join("recipe.json").is_file());
    }

    /// A signature is somebody else's text: what is no hex is refused, whatever its letters.
    #[test]
    fn only_hex_is_read_as_a_signature() {
        assert_eq!(unhex(" 0aFf\n"), Some(vec![10, 255]));
        for s in ["0", "zz", "+1", "a\u{e9}b", "\u{fffd}\u{fffd}", "서명"] {
            assert_eq!(unhex(s), None, "{s}");
        }
    }

    #[test]
    fn a_swap_replaces_the_list() {
        let dir = std::env::temp_dir().join(format!("ovs-swap-{}", crate::jobs::random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = Dir(dir);
        let target = root.path().join("recipes");
        std::fs::create_dir_all(target.join("old")).unwrap();
        let staging = root.path().join(".incoming-1");
        std::fs::create_dir_all(staging.join("new")).unwrap();
        swap_in(&staging, &target).unwrap();
        assert!(target.join("new").is_dir() && !target.join("old").exists());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
