//! The media library's upkeep (pro editor stage 6): which files are used and which are missing, taking unused ones out
//! of the project (never off the disk), and pointing a missing file at its new place, with the others that moved along.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::extract::State as AxState;
use axum::{Json, Router, routing::post};
use ovs_project::{Actor, Asset, AssetKind, Item, State, new_id};
use serde_json::{Map, Value, json};

use crate::cover_art::is_cover;
use crate::errors::{ApiError, ApiResult};
use crate::import::{MADE_OF, probe_asset, queue_media_jobs, resolve};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::{ProjectService, system_actor};

type J = ApiResult<Json<Value>>;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/media/check", post(check))
        .route("/api/media/remove", post(remove))
        .route("/api/media/relink", post(relink))
}

/// Scene and effect sources larger than this are not read for the names of files they show.
const SOURCE_MAX: u64 = 2_000_000;

/// Every text file under `dir`, read into one string.
fn sources(dir: &Path, out: &mut String) {
    let Ok(list) = std::fs::read_dir(dir) else {
        return;
    };
    for e in list.flatten() {
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if e.file_name() != "node_modules" {
                sources(&e.path(), out);
            }
        } else if e.metadata().is_ok_and(|m| m.len() <= SOURCE_MAX)
            && let Ok(text) = std::fs::read_to_string(e.path())
        {
            out.push_str(&text);
            out.push('\n');
        }
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// How often each file is used: by clips and as their masks, by a scene or an effect that names it, and by a used file
/// that was made from it (its recipe, or the clip a mask belongs to). A file that is not here is unused. It errs on the
/// side of used: a scene that only mentions the name counts. Blocking (reads the scenes).
pub fn usage(dir: &Path, state: &State) -> BTreeMap<String, usize> {
    let mut used: BTreeMap<String, usize> = BTreeMap::new();
    let mut text = String::new();
    for sub in ["scenes", "effects"] {
        sources(&dir.join(sub), &mut text);
    }
    for it in state
        .sequences
        .values()
        .flat_map(|s| &s.tracks)
        .flat_map(|t| &t.items)
    {
        match it {
            Item::Clip(c) => {
                *used.entry(c.asset.clone()).or_default() += 1;
                if let Some(m) = &c.mask {
                    *used.entry(m.asset.clone()).or_default() += 1;
                }
                if let Some(e) = &c.effects {
                    text.push_str(&serde_json::to_string(e).unwrap_or_default());
                }
            }
            Item::Scene(s) => text.push_str(&serde_json::to_string(&s.props).unwrap_or_default()),
            _ => {}
        }
    }
    let assets = &state.project.assets;
    for (id, a) in assets {
        if !used.contains_key(id)
            && (text.contains(file_name(&a.path)) || text.contains(id.as_str()))
        {
            used.insert(id.clone(), 1);
        }
    }
    // What a used file was made from, and so on back.
    let mut look: Vec<String> = used.keys().cloned().collect();
    while let Some(id) = look.pop() {
        let Some(a) = assets.get(&id) else { continue };
        let made = json!([a.of, a.meta.get("recipe"), a.meta.get("control")]).to_string();
        for (from, x) in assets {
            if used.contains_key(from) {
                continue;
            }
            if a.of.as_ref() == Some(from)
                || made.contains(&format!("\"{from}\""))
                || (x.path.len() > 3 && made.contains(file_name(&x.path)) && !is_common(&x.path))
            {
                used.insert(from.clone(), 1);
                look.push(from.clone());
            }
        }
    }
    used
}

/// Every generated picture is called `image.png`: that name alone says nothing.
fn is_common(path: &str) -> bool {
    path.starts_with("generated/")
}

/// Files of the project that are not on the disk now. Blocking.
fn missing_now(dir: &Path, state: &State) -> HashSet<String> {
    let gone = |a: &&Asset| !resolve(dir, &a.path).is_file();
    let list = state.project.assets.values().filter(gone);
    list.map(|a| a.id.clone()).collect()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// Looks at the disk again: `{used: {asset: times}, missing: [asset]}`. A file that went or came back since the project
/// opened is marked so in the project (the mark is not saved).
async fn check(AxState(app): AxState<AppState>) -> J {
    let (dir, state) = app.svc.require()?;
    let (d, s) = (dir.clone(), state.clone());
    let (used, missing) = blocking(move || (usage(&d, &s), missing_now(&d, &s))).await?;
    let changed = |a: &&Asset| a.missing.unwrap_or(false) != missing.contains(&a.id);
    let marks: Vec<Value> = state
        .project
        .assets
        .values()
        .filter(changed)
        .map(|a| json!({ "op": "setAsset", "asset": a.id, "patch": { "missing": missing.contains(&a.id) } }))
        .collect();
    if !marks.is_empty() {
        // Another project open by now, or a file gone from this one: the next check says so.
        let _ = app.svc.apply_in(
            &dir,
            &marks,
            &system_actor(),
            None,
            Some("Files looked for"),
        );
    }
    let mut missing: Vec<String> = missing.into_iter().collect();
    missing.sort();
    Ok(Json(json!({ "used": used, "missing": missing })))
}

fn actor_of(f: &Fields) -> ApiResult<Actor> {
    Ok(f.opt_actor("actor")?
        .unwrap_or_else(crate::service::default_actor))
}

/// `{assets: [id], actor?, runId?}`: takes files out of the project as one undo step, with the masks made of them. The
/// files stay on the disk. 409 `InUse` (naming them) when the video still uses one: nothing is removed then.
async fn remove(AxState(app): AxState<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let ids: Vec<String> = f.str_array("assets")?;
    let actor = actor_of(&f)?;
    let run = f.opt_str("runId")?;
    app.svc.check_stopped(&actor)?;
    let (dir, state) = app.svc.require()?;
    let assets = &state.project.assets;
    for id in &ids {
        if !assets.contains_key(id) {
            return Err(ApiError::not_found(format!("asset {id} not found")));
        }
    }
    let (d, s) = (dir, state.clone());
    let used = blocking(move || usage(&d, &s)).await?;
    let name = |id: &String| file_name(&assets[id].path).to_string();
    let busy: Vec<String> = ids
        .iter()
        .filter(|i| used.contains_key(*i))
        .map(name)
        .collect();
    if !busy.is_empty() {
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "InUse",
            format!(
                "The video still uses {}. Nothing was removed.",
                busy.join(", ")
            ),
        ));
    }
    let mut all: Vec<String> = Vec::new();
    for id in &ids {
        if !all.contains(id) {
            all.push(id.clone());
        }
    }
    let masks = assets.values().filter(|a| {
        a.role.as_deref() == Some("mask")
            && a.of.as_ref().is_some_and(|o| ids.contains(o))
            && !used.contains_key(&a.id)
            && !ids.contains(&a.id)
    });
    let removed = all.len();
    all.extend(masks.map(|a| a.id.clone()));
    if all.is_empty() {
        return Ok(Json(json!({ "removed": [] })));
    }
    // Out of its folder too; undo puts it back into it.
    let mut ops = Vec::new();
    let put: Vec<Value> = all
        .iter()
        .filter(|id| state.project.bins.iter().any(|b| b.assets.contains(id)))
        .map(|id| json!({ "asset": id, "bin": null }))
        .collect();
    if !put.is_empty() {
        ops.push(json!({ "op": "editBins", "put": put }));
    }
    ops.extend(
        all.iter()
            .map(|id| json!({ "op": "removeAsset", "asset": id })),
    );
    let what = match removed {
        1 => format!("Remove {}", name(&all[0])),
        n => format!("Remove {n} files"),
    };
    let run = app.svc.open_run(run.as_deref());
    app.svc
        .apply(&ops, &actor, run.as_deref(), Some(&what), None)?;
    Ok(Json(json!({ "removed": &all[..removed] })))
}

/// The folder both paths leave when what they have in common at their ends is taken off: `D:/a/shoot/1.mp4` found again
/// as `E:/b/shoot/1.mp4` means `D:/a` is now `E:/b`.
fn moved_root(old: &Path, new: &Path) -> Option<(PathBuf, PathBuf)> {
    let a: Vec<Component> = old.components().collect();
    let b: Vec<Component> = new.components().collect();
    let low = |c: &Component| c.as_os_str().to_string_lossy().to_lowercase();
    let same = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| low(x) == low(y))
        .count();
    if same == 0 || same >= a.len() || same >= b.len() {
        return None;
    }
    Some((
        a[..a.len() - same].iter().collect(),
        b[..b.len() - same].iter().collect(),
    ))
}

/// Where a file that was at `was` may be now, given that `old` is now `new`: at the same place under the folder that
/// moved, or by its name beside the found one.
fn may_be_at(was: &Path, old: &Path, new: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some((from, to)) = moved_root(old, new)
        && let Ok(rest) = was.strip_prefix(&from)
    {
        out.push(to.join(rest));
    }
    if let (Some(folder), Some(name)) = (new.parent(), was.file_name()) {
        out.push(folder.join(name));
    }
    out
}

/// What is different about the file `new` put in place of `old`: `{code, was, now}`; `short` counts the clips that go
/// past its end.
fn differences(state: &State, old: &Asset, new: &Asset) -> Vec<Value> {
    let mut out = Vec::new();
    // A frame of rounding is no difference.
    if old.kind != AssetKind::Image && (old.duration_frames - new.duration_frames).abs() > 1 {
        out.push(
            json!({ "code": "length", "was": old.duration_frames, "now": new.duration_frames }),
        );
        let past = state
            .sequences
            .values()
            .flat_map(|s| &s.tracks)
            .flat_map(|t| &t.items)
            .filter(
                |i| matches!(i, Item::Clip(c) if c.asset == old.id && c.out > new.duration_frames),
            )
            .count();
        if past > 0 {
            out.push(json!({ "code": "short", "clips": past }));
        }
    }
    let size = |a: &Asset| a.width.zip(a.height).map(|(w, h)| [w, h]);
    if let (Some(a), Some(b)) = (size(old), size(new))
        && a != b
    {
        out.push(json!({ "code": "size", "was": a, "now": b }));
    }
    if old.has_audio != new.has_audio {
        out.push(json!({ "code": "sound", "was": old.has_audio, "now": new.has_audio }));
    }
    out
}

/// Whether the file at `now` is the asset's own, only moved: the old place has none, the name is the same, and it was not
/// written after something was made of it (another version, saved under the old name). Blocking.
fn only_moved(dir: &Path, old: &Asset, now: &Path) -> bool {
    let was = resolve(dir, &old.path);
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    if was.is_file() || name(&was) != name(now) {
        return false;
    }
    let written = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let made = old.proxy.as_deref().into_iter().chain(
        ["thumbs", "waveform"]
            .iter()
            .filter_map(|k| old.meta.get(*k)?.as_str()),
    );
    let file = written(now);
    made.filter(|m| !m.is_empty())
        .all(|m| file.is_some() && written(&resolve(dir, m)) >= file)
}

struct Found {
    old: Asset,
    new: Asset,
    differs: Vec<Value>,
    /// It is the same file at a new place, so what was made of it is right.
    moved: bool,
}

impl Found {
    fn json(&self, dir: &Path) -> Value {
        json!({
            "asset": self.old.id,
            "name": file_name(&self.old.path),
            "path": resolve(dir, &self.new.path).to_string_lossy(),
            "differs": self.differs,
        })
    }

    /// What was made of the old file (proxy, thumbnails, waveform) shows this one too.
    fn keeps_made(&self) -> bool {
        self.moved && self.differs.is_empty() && self.old.kind == self.new.kind
    }

    /// The change of the project's file. What was made of the old one stays when it was only moved; else it is made again,
    /// in files of their own ([`MADE_OF`]): an undo finds the old ones as they were.
    fn op(&self) -> Value {
        let n = &self.new;
        let mut p = json!({
            "path": n.path, "missing": false, "durationFrames": n.duration_frames, "srcFps": n.src_fps,
            "width": n.width, "height": n.height, "hasAudio": n.has_audio, "vfr": n.vfr,
        });
        if self.old.alpha.is_some() || n.alpha.is_some() {
            p["alpha"] = json!(n.alpha.unwrap_or(false));
        }
        if self.old.kind != n.kind {
            p["kind"] = json!(n.kind);
        }
        if !self.keeps_made() {
            let mut meta: Map<String, Value> = self.old.meta.clone();
            for k in [
                "thumbs",
                "waveform",
                "proxyHeight",
                "proxyFps",
                crate::proxy_colour::FIELD,
            ] {
                meta.remove(k);
            }
            meta.insert(MADE_OF.into(), json!(new_id("f")));
            p["proxy"] = Value::Null;
            p["meta"] = json!(meta);
        }
        json!({ "op": "setAsset", "asset": self.old.id, "patch": p })
    }
}

/// `{asset, path, apply?, others?, actor?, runId?}`: points a file of the project at its new place. Without `apply` it
/// only says what would happen: `{found: {asset, name, path, differs}, others: [..the same]}`, `others` being the
/// missing files found along with it. With `apply` it does so as one undo step (`others: false`: this one alone).
/// 409 `OtherKind` for a sound in place of a picture, and the like.
async fn relink(AxState(app): AxState<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let id = f.str("asset")?;
    let path = f.str("path")?;
    let apply = f.opt_bool("apply")?.unwrap_or(false);
    let with_others = f.opt_bool("others")?.unwrap_or(true);
    let actor = actor_of(&f)?;
    let run = f.opt_str("runId")?;
    app.svc.check_stopped(&actor)?;
    let (dir, state) = app.svc.require()?;
    let found = find(&dir, &state, &id, &path, with_others).await?;
    if apply {
        apply_found(&app.svc, &dir, state.project.fps, &found, &actor, run)?;
    }
    let mut list = found.iter().map(|x| x.json(&dir));
    let first = list.next();
    Ok(Json(
        json!({ "found": first, "others": list.collect::<Vec<_>>(), "applied": apply }),
    ))
}

async fn find(
    dir: &Path,
    state: &Arc<State>,
    id: &str,
    path: &str,
    with_others: bool,
) -> ApiResult<Vec<Found>> {
    let fps = state.project.fps;
    let assets = &state.project.assets;
    let old = assets
        .get(id)
        .ok_or_else(|| ApiError::not_found(format!("asset {id} not found")))?;
    let new = probe_asset(dir, fps, path).await?;
    // A song whose cover was taken for a video is found as what it is.
    if new.kind != old.kind && !(is_cover(old) && new.kind == AssetKind::Audio) {
        let word = |k: AssetKind| match k {
            AssetKind::Video => "a video",
            AssetKind::Audio => "a sound",
            AssetKind::Image => "a picture",
        };
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "OtherKind",
            format!(
                "{} is {}, and {} was {}.",
                file_name(&new.path),
                word(new.kind),
                file_name(&old.path),
                word(old.kind)
            ),
        ));
    }
    let (was, now) = (resolve(dir, &old.path), resolve(dir, path));
    let moved = async |old: &Asset, now: &Path| {
        let (dir, old, now) = (dir.to_path_buf(), old.clone(), now.to_path_buf());
        blocking(move || only_moved(&dir, &old, &now)).await
    };
    let mut out = vec![Found {
        old: old.clone(),
        differs: differences(state, old, &new),
        moved: moved(old, &now).await?,
        new,
    }];
    if !with_others {
        return Ok(out);
    }
    // Two files of one name are not told apart: each place is given once.
    let mut taken: HashSet<PathBuf> = HashSet::from([now.clone()]);
    let (d, s) = (dir.to_path_buf(), state.clone());
    let gone = blocking(move || missing_now(&d, &s)).await?;
    for a in assets
        .values()
        .filter(|a| a.id != id && gone.contains(&a.id))
    {
        for at in may_be_at(&resolve(dir, &a.path), &was, &now) {
            if taken.contains(&at) || !at.is_file() {
                continue;
            }
            let Ok(new) = probe_asset(dir, fps, &at.to_string_lossy()).await else {
                continue;
            };
            if new.kind != a.kind && !(is_cover(a) && new.kind == AssetKind::Audio) {
                continue;
            }
            let moved = moved(a, &at).await?;
            taken.insert(at);
            out.push(Found {
                old: a.clone(),
                differs: differences(state, a, &new),
                moved,
                new,
            });
            break;
        }
    }
    Ok(out)
}

fn apply_found(
    svc: &Arc<ProjectService>,
    dir: &Path,
    fps: f64,
    found: &[Found],
    actor: &Actor,
    run: Option<String>,
) -> ApiResult<()> {
    let ops: Vec<Value> = found.iter().map(Found::op).collect();
    let what = match found {
        [one] => format!("Find {}", file_name(&one.old.path)),
        many => format!("Find {} files", many.len()),
    };
    let run = svc.open_run(run.as_deref());
    svc.apply_in(dir, &ops, actor, run.as_deref(), Some(&what))?;
    let (_, state) = svc.require()?;
    let by_id: HashMap<&str, &Asset> = state
        .project
        .assets
        .iter()
        .map(|(k, a)| (k.as_str(), a))
        .collect();
    for x in found {
        let stale = !x.keeps_made()
            || (x.old.kind == AssetKind::Video && x.old.proxy.is_none())
            || !x.old.meta.contains_key("thumbs") && x.old.kind != AssetKind::Audio;
        if let (true, Some(a)) = (stale, by_id.get(x.old.id.as_str())) {
            queue_media_jobs(svc, dir, fps, a);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn others_are_looked_for_where_the_first_one_went() {
        let at = |was: &str, old: &str, new: &str| -> Vec<String> {
            may_be_at(Path::new(was), Path::new(old), Path::new(new))
                .iter()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .collect()
        };
        // The whole folder moved: the same place in it, else beside the found one.
        assert_eq!(
            at(
                "/a/shoot/day 2/b.mp4",
                "/a/shoot/day 1/a.mp4",
                "/new/촬영/day 1/a.mp4"
            ),
            ["/new/촬영/day 2/b.mp4", "/new/촬영/day 1/b.mp4"]
        );
        // One that was elsewhere is only looked for beside it.
        assert_eq!(at("/music/c.wav", "/a/a.mp4", "/new/a.mp4"), ["/new/c.wav"]);
        // Renamed: nothing in common to go by.
        assert_eq!(at("/a/b.mp4", "/a/a.mp4", "/new/z.mp4"), ["/new/b.mp4"]);
    }
}
