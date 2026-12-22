//! The verified model list, online (spec: model store). `index.json` lists each recipe's files with SHA-256 and is
//! signed with Ed25519 (`index.json.sig`, hex); the app trusts only [`REGISTRY_PUBLIC_KEY`]. A list is used only when
//! the signature and every file check out; it then replaces `<home>/registry/recipes` in one move. Recipes a user has
//! installed stay even when a new list drops them.
//!
//! The same signed index may also carry verified add-ons (`addons`: entries whose files are `addons/<file>` on the
//! site) and blocked file hashes (`blocked: [{sha256, why}]`). They are checked in the same pass: one bad file ignores
//! the whole list. They land in `<home>/registry/addons` (`<id>.json` each, and `blocked.json`). `addons` present
//! replaces the add-on entries; `blocked` present replaces `blocked.json`; a field that is absent leaves its part
//! of that folder as it is (a list made before add-ons changes nothing there). `scripts/registry-sign.mjs` makes and
//! signs lists.
use std::path::Path;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{Models, folder};

/// The maintainer's public key (its private half lives outside the repository).
pub const REGISTRY_PUBLIC_KEY: [u8; 32] = [
    0xc6, 0x13, 0x85, 0xf7, 0xa7, 0x32, 0x6e, 0x2b, 0x88, 0x2c, 0x6c, 0x77, 0x87, 0xc8, 0x4d, 0x73,
    0x6f, 0xa7, 0x4b, 0x24, 0x03, 0x66, 0x47, 0xf8, 0xfc, 0xa4, 0x4d, 0x8c, 0x69, 0xcb, 0x84, 0x77,
];

/// Where the online list lives (`OVS_REGISTRY_URL`); empty = only the list the app shipped with.
pub fn registry_url() -> Option<String> {
    std::env::var("OVS_REGISTRY_URL")
        .ok()
        .map(|u| u.trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty())
}

#[derive(Debug, Deserialize)]
struct Index {
    version: u32,
    /// When the list was made (ISO 8601 UTC, so later sorts after).
    #[serde(default)]
    generated: Option<String>,
    recipes: Vec<Entry>,
    /// Verified add-ons: each entry's files are `<base>/addons/<path>`.
    #[serde(default)]
    addons: Option<Vec<Entry>>,
    /// Files no add-on may use.
    #[serde(default)]
    blocked: Option<Vec<Blocked>>,
}

#[derive(Debug, Deserialize, serde::Serialize)]
struct Blocked {
    sha256: String,
    #[serde(default)]
    why: String,
}

#[derive(Debug, Deserialize)]
struct Entry {
    id: String,
    files: Vec<FileEntry>,
}

#[derive(Debug, Deserialize)]
struct FileEntry {
    path: String,
    sha256: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// A safe single path part (recipe ids and file names): no separators, no `..`.
fn plain(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', ':'])
}

async fn get(m: &Models, url: String) -> Result<Vec<u8>, String> {
    let f = m.fetch.clone();
    tokio::task::spawn_blocking(move || f.get(&url))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("could not download the model list: {e}"))
}

/// Fetches, checks and installs the list at `base`; returns how many recipes it has.
pub async fn refresh(m: &Models, base: &str) -> Result<usize, String> {
    refresh_with_key(m, base, &REGISTRY_PUBLIC_KEY).await
}

pub async fn refresh_with_key(m: &Models, base: &str, key: &[u8; 32]) -> Result<usize, String> {
    let base = base.trim_end_matches('/');
    let index_bytes = get(m, format!("{base}/index.json")).await?;
    let sig_text = get(m, format!("{base}/index.json.sig")).await?;
    let sig = unhex(&String::from_utf8_lossy(&sig_text))
        .and_then(|b| Signature::from_slice(&b).ok())
        .ok_or("the model list's signature is unreadable")?;
    let key = VerifyingKey::from_bytes(key).map_err(|e| e.to_string())?;
    key.verify(&index_bytes, &sig)
        .map_err(|_| "the model list's signature does not match: ignored".to_string())?;
    let index: Index = serde_json::from_slice(&index_bytes)
        .map_err(|e| format!("the model list is unreadable: {e}"))?;
    if index.version != 1 {
        return Err(format!(
            "the model list is version {}, which this OVS does not read",
            index.version
        ));
    }
    let _one_at_a_time = m.registry_lock.lock().await;
    let target = m.paths.registry_recipes();
    let root = target.parent().unwrap_or(Path::new(".")).to_path_buf();
    // A list older than the one already accepted could bring back a recipe the maintainer withdrew.
    if let (Some(new), Some(last)) = (&index.generated, last_generated(&root))
        && *new < last
    {
        return Err(format!(
            "the model list from {new} is older than the one already here ({last}): ignored"
        ));
    }
    let staging = root.join(format!(".incoming-{}", crate::jobs::random_uuid()));
    let addons_target = m.paths.registry_addons();
    let addons_staging = root.join(format!(".incoming-addons-{}", crate::jobs::random_uuid()));
    let result = async {
        for e in &index.recipes {
            if !plain(&e.id) {
                return Err(format!("the model list has a bad id {:?}", e.id));
            }
            let dir = staging.join(&e.id);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            for f in &e.files {
                if !plain(&f.path) {
                    return Err(format!("the model list has a bad file {:?}", f.path));
                }
                let bytes = get(m, format!("{base}/{}/{}", e.id, f.path)).await?;
                if hex(&Sha256::digest(&bytes)) != f.sha256.to_lowercase() {
                    return Err(format!(
                        "{}/{} does not match the signed list: ignored",
                        e.id, f.path
                    ));
                }
                // Flushed: with its folder, as the list is put in place (`swap_in`).
                std::fs::write(dir.join(&f.path), bytes).map_err(|e| e.to_string())?;
            }
        }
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
                let bytes = get(m, format!("{base}/addons/{}", f.path)).await?;
                if hex(&Sha256::digest(&bytes)) != f.sha256.to_lowercase() {
                    return Err(format!(
                        "addons/{} does not match the signed list: ignored",
                        f.path
                    ));
                }
                // Flushed: as above.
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
        // whether the new list changed their entry or dropped it. A new entry reaches them on a fresh install.
        // Which are installed is not known while their drive is away: the list is fetched another time.
        let _held = folder::use_in(&m.paths.home).map_err(|c| c.to_string())?;
        if let Ok(rd) = std::fs::read_dir(&target) {
            for old in rd.flatten() {
                let id = old.file_name().to_string_lossy().to_string();
                if m.paths.marker(&id).is_file() {
                    let to = staging.join(&id);
                    if to.exists() {
                        std::fs::remove_dir_all(&to).map_err(|e| e.to_string())?;
                    }
                    copy_dir(&old.path(), &to).map_err(|e| e.to_string())?;
                }
            }
        }
        // The add-ons go in first: should a move fail, the recipes (what installed models depend on) are as they
        // were, and an add-on list a little ahead of them harms nothing.
        if addons_staging.exists() {
            swap_in(&addons_staging, &addons_target)?;
        }
        swap_in(&staging, &target)?;
        let _ = ovs_disk::write_whole(
            &root.join("fetched.json"),
            serde_json::json!({
                "at": crate::jobs::now_ms(),
                "count": index.recipes.len(),
                "generated": index.generated,
            })
            .to_string(),
        );
        Ok(index.recipes.len())
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_dir_all(&addons_staging);
    }
    result
}

/// The `generated` time of the last list accepted (`<registry>/fetched.json`).
fn last_generated(root: &Path) -> Option<String> {
    let t = std::fs::read_to_string(root.join("fetched.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&t).ok()?;
    v["generated"].as_str().map(str::to_string)
}

/// Puts the new list (`staging`) where the old one is. The old one is moved aside first and moved back when the
/// new one cannot be put in place, so a failure never leaves no list.
fn swap_in(staging: &Path, target: &Path) -> Result<(), String> {
    let backup = target.with_file_name(format!(".old-{}", crate::jobs::random_uuid()));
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

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        if e.path().is_file() {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Whether the list was fetched in the last day (`<home>/registry/fetched.json`).
pub fn fresh(m: &Models) -> bool {
    let f = m.paths.home.join("registry").join("fetched.json");
    std::fs::read_to_string(f)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["at"].as_i64())
        .is_some_and(|at| crate::jobs::now_ms() - at < 24 * 3600 * 1000)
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
