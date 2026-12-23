//! Media import (port of `import.ts`): probe now (fast) to create the Asset, then queue proxy / thumbs / waveform
//! jobs. Also the Node-style path helpers the routes share (`path.resolve`, `path.relative`, `isInsideRel`).
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Weak};

use ovs_media::{MediaError, MediaKind, ProxyOpts, ThumbOpts};
use ovs_project::{Actor, Asset, AssetKind, new_id, validate_id};
use ovs_render::js::js_round;
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec};
use crate::proxy_colour;
use crate::service::ProjectService;
use crate::vfx::unless_cancelled;

/// Node's `path.resolve(base, p)`: `p` if absolute (on Windows a rooted `p` keeps `base`'s drive), else joined;
/// `.` and `..` folded lexically.
pub fn resolve(base: &Path, p: impl AsRef<Path>) -> PathBuf {
    let joined = base.join(p);
    let abs = std::path::absolute(&joined).unwrap_or(joined);
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn comp_key(c: &Component) -> String {
    let s = c.as_os_str().to_string_lossy();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.into_owned()
    }
}

/// Node's `path.relative(from, to)` (case-insensitive on Windows). A `to` on another drive comes back absolute.
pub fn relative(from: &Path, to: &Path) -> String {
    let from = resolve(Path::new("."), from);
    let to = resolve(Path::new("."), to);
    let a: Vec<Component> = from.components().collect();
    let b: Vec<Component> = to.components().collect();
    let same_root = match (a.first(), b.first()) {
        (Some(x), Some(y)) => comp_key(x) == comp_key(y),
        _ => true,
    };
    if !same_root {
        return to.to_string_lossy().into_owned();
    }
    let common = a
        .iter()
        .zip(&b)
        .take_while(|(x, y)| comp_key(x) == comp_key(y))
        .count();
    let mut parts: Vec<String> = vec!["..".to_string(); a.len() - common];
    parts.extend(
        b[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join(std::path::MAIN_SEPARATOR_STR)
}

/// True when a [`relative`] result stays inside its base (so `..foo` is inside, `..` and `../x` are not).
pub fn is_inside_rel(r: &str) -> bool {
    r != ".."
        && !r.starts_with(&format!("..{}", std::path::MAIN_SEPARATOR))
        && !r.starts_with("../")
        && !Path::new(r).is_absolute()
}

/// Project-relative (forward slashes) when the file is inside the project folder, else absolute.
pub fn asset_path(project_dir: &Path, file: &Path) -> String {
    let rel = relative(project_dir, file);
    if !rel.is_empty() && is_inside_rel(&rel) {
        rel.replace('\\', "/")
    } else {
        file.to_string_lossy().into_owned()
    }
}

/// Waits until `path` (a file or folder a job or another program wrote) is on the disk ([`ovs_disk::flush`]), before
/// the project names it or its job counts as done. The error says which file.
pub(crate) async fn on_disk(path: &Path) -> Result<(), String> {
    let p = path.to_path_buf();
    let flushed = tokio::task::spawn_blocking(move || ovs_disk::flush(&p))
        .await
        .map_err(std::io::Error::other)
        .flatten();
    flushed.map_err(|e| format!("could not write {} to the disk: {e}", path.display()))
}

/// The asset of a media file. A file inside the project is on the disk when this returns ([`on_disk`]); one elsewhere
/// is the user's own.
pub async fn probe_asset(project_dir: &Path, fps: f64, file: &str) -> ApiResult<Asset> {
    let abs = resolve(project_dir, file);
    // A wrong path is the user's to fix whether or not ffprobe is there yet: say that first.
    if !tokio::fs::metadata(&abs).await.is_ok_and(|m| m.is_file()) {
        return Err(ApiError::invalid(format!(
            "no such file: {}",
            abs.display()
        )));
    }
    let info = match ovs_media::probe(&abs).await {
        Ok(i) => i,
        Err(e @ MediaError::MissingTool { .. }) => return Err(e.into()),
        Err(e) => {
            let msg = e.to_string();
            let first = msg.lines().next().unwrap_or_default();
            return Err(ApiError::invalid(format!(
                "cannot read media {}: {first}",
                abs.display()
            )));
        }
    };
    let path = asset_path(project_dir, &abs);
    if !Path::new(&path).is_absolute() {
        on_disk(&abs).await.map_err(ApiError::internal)?;
    }
    Ok(Asset {
        id: new_id("a"),
        path,
        kind: match info.kind {
            MediaKind::Video => AssetKind::Video,
            MediaKind::Audio => AssetKind::Audio,
            MediaKind::Image => AssetKind::Image,
        },
        duration_frames: js_round(info.duration_sec * fps) as i64,
        src_fps: info.fps,
        width: info.width.map(f64::from),
        height: info.height.map(f64::from),
        has_audio: info.has_audio,
        vfr: info.vfr,
        proxy: None,
        missing: None,
        meta: Map::new(),
        role: None,
        of: None,
        mask_from_sec: None,
        mask_to_sec: None,
        alpha: info.alpha.then_some(true),
        marks: None,
    })
}

fn meta_with(a: &Asset, key: &str, value: &str) -> Value {
    let mut meta = a.meta.clone();
    meta.insert(key.into(), json!(value));
    json!({ "meta": meta })
}

/// The height a video's preview proxy is made at: the project's, so the preview shows what the video will be (a fixed
/// 540 p made screen recordings unreadable), but never above the source's; even, as H.264 needs.
pub fn proxy_height(project_height: i64, source_height: Option<f64>) -> u32 {
    let h = source_height.map_or(project_height as f64, |s| s.min(project_height as f64));
    let h = h.round().max(2.0) as u32;
    h + h % 2
}

/// [`proxy_height`] of asset `a` of the project in `dir`, by the height its picture is shown at: the asset has the stored
/// size, and a phone's upright video is stored on its side. The file is only asked when that would make a difference.
pub(crate) fn proxy_height_of(dir: &Path, project_height: i64, a: &Asset) -> u32 {
    let stored = proxy_height(project_height, a.height);
    if !turn_matters(project_height, a) {
        return stored;
    }
    ovs_media::shown_size(&resolve(dir, &a.path)).map_or(stored, |(_, h)| {
        proxy_height(project_height, Some(h.into()))
    })
}

/// Whether the proxy of `a` is of another height when it is stored on its side.
fn turn_matters(project_height: i64, a: &Asset) -> bool {
    a.kind == AssetKind::Video
        && a.width.is_some()
        && proxy_height(project_height, a.width) != proxy_height(project_height, a.height)
}

/// Video assets whose proxy was made at another height than [`proxy_height`] now wants (or before proxies recorded
/// their height: 540 p), or at another frame rate (`proxyFps`; without one, the project's). An asset still waiting for its first proxy is not stale: its job is queued already.
pub fn stale_proxies<'a>(
    dir: &'a Path,
    assets: impl Iterator<Item = &'a Asset>,
    fps: f64,
    project_height: i64,
) -> impl Iterator<Item = &'a Asset> {
    assets.filter(move |a| {
        a.kind == AssetKind::Video
            && a.proxy.is_some()
            && !made_at(a, fps, proxy_height_of(dir, project_height, a))
    })
}

fn made_at(a: &Asset, fps: f64, height: u32) -> bool {
    let of = |k: &str| a.meta.get(k).and_then(Value::as_f64);
    of("proxyHeight") == Some(height as f64) && of("proxyFps").is_none_or(|f| f == fps)
}

/// Makes again the proxies of the open project that are at another height than the project wants (see
/// [`stale_proxies`]): once after a project opens, and when its size or frame rate changes. The old proxy stays in use until its new one is written.
pub fn refresh_stale_proxies(svc: &Arc<ProjectService>) {
    let Ok((dir, state)) = svc.require() else {
        return;
    };
    let (fps, height) = (state.project.fps, state.project.height);
    let again = move |svc: &Arc<ProjectService>, asked: bool| {
        let assets = state.project.assets.values();
        let some = assets.filter(|a| turn_matters(height, a) == asked);
        for a in stale_proxies(&dir, some, fps, height) {
            queue_proxy_job(svc, &dir, fps, height, a, true);
        }
    };
    again(svc, false);
    // A file that has to be looked at takes a moment, and a project can have hundreds.
    let svc = svc.clone();
    tokio::task::spawn_blocking(move || again(&svc, true));
}

/// Whether the project's file `made` (a name the project recorded) is gone. One outside the project is not looked for: the
/// project's file may say anything. A folder that cannot be read just now is not gone.
fn is_gone(dir: &Path, made: &str) -> bool {
    let file = resolve(dir, made);
    is_inside_rel(&relative(dir, &file))
        && std::fs::metadata(file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Makes what the preview needs and does not have, once after a project opens: a project copied without its `cache/` names
/// files that are not there, and one closed while its import still worked names none. A lost file is taken out of the
/// project first, so the preview plays the source until its proxy is made. Nothing for a source that is not there.
pub fn make_missing_previews(svc: &Arc<ProjectService>) {
    let Ok((dir, state)) = svc.require() else {
        return;
    };
    let svc = Arc::downgrade(svc);
    // A look at the disk for every file, and a project can have hundreds.
    tokio::task::spawn_blocking(move || {
        let (fps, height) = (state.project.fps, state.project.height);
        for a in state.project.assets.values() {
            if crate::cover_art::is_cover(a) || !resolve(&dir, &a.path).is_file() {
                continue;
            }
            let Some(svc) = (svc.upgrade()).filter(|s| s.dir().as_deref() == Some(dir.as_path()))
            else {
                return;
            };
            let named = |made: Option<&'_ str>| made.filter(|m| !m.is_empty()).map(str::to_string);
            let meta = |k: &str| named(a.meta.get(k).and_then(Value::as_str));
            let (was, sheet, sound) = (named(a.proxy.as_deref()), meta("thumbs"), meta("waveform"));
            let lost = |made: &Option<String>| made.as_deref().is_some_and(|m| is_gone(&dir, m));
            // A mask has no previews of its own.
            let missing = |made: &Option<String>| made.is_none() && a.role.is_none() || lost(made);
            let pictures = matches!(a.kind, AssetKind::Video | AssetKind::Image);
            let proxy = a.kind == AssetKind::Video && missing(&was);
            let thumbs = pictures && missing(&sheet);
            let waveform = a.has_audio && missing(&sound);
            if lost(&was) || lost(&sheet) || lost(&sound) {
                svc.update_asset(&dir, &a.id, |now| without_lost(&dir, now));
            }
            if proxy {
                queue_proxy_job(&svc, &dir, fps, height, a, true);
            }
            if thumbs {
                queue_thumbs_job(&svc, &dir, a);
            }
            if waveform {
                queue_waveform_job(&svc, &dir, a, Source::of(a).made("waveforms", "json"));
            }
        }
    });
}

/// The patch that takes the names of lost files out of `a`.
fn without_lost(dir: &Path, a: &Asset) -> Value {
    let mut meta = a.meta.clone();
    for k in ["thumbs", "waveform"] {
        if (meta.get(k).and_then(Value::as_str)).is_some_and(|m| is_gone(dir, m)) {
            meta.remove(k);
        }
    }
    let mut patch = json!({});
    if a.proxy.as_deref().is_some_and(|p| is_gone(dir, p)) {
        for k in ["proxyHeight", "proxyFps", proxy_colour::FIELD] {
            meta.remove(k);
        }
        patch["proxy"] = Value::Null;
    }
    patch["meta"] = json!(meta);
    patch
}

/// The `meta` field an asset gets when another file takes its place (media_library.rs): the files made of the new one
/// have it in their names, so those of the old one stay for an undo.
pub const MADE_OF: &str = "madeOf";

/// Which of an asset's files a job makes something of: the asset may be pointed at another one before it is done.
#[derive(Clone)]
struct Source {
    id: String,
    tag: Option<String>,
}

/// The tag names files, and the project's file may say anything: only what looks like an id is one.
fn tag_of(a: &Asset) -> Option<&str> {
    let tag = a.meta.get(MADE_OF).and_then(Value::as_str);
    tag.filter(|t| validate_id(t))
}

impl Source {
    fn of(a: &Asset) -> Source {
        Source {
            id: a.id.clone(),
            tag: tag_of(a).map(str::to_string),
        }
    }

    fn is(&self, a: &Asset) -> bool {
        tag_of(a) == self.tag.as_deref()
    }

    /// `cache/<sub>/<asset>.<ext>`, with the tag of a file that took another one's place.
    fn made(&self, sub: &str, ext: &str) -> String {
        match &self.tag {
            Some(t) => format!("cache/{sub}/{}-{t}.{ext}", self.id),
            None => format!("cache/{sub}/{}.{ext}", self.id),
        }
    }

    /// Sets `meta.<key>` to what was made, while the asset still is that file.
    fn set(&self, svc: &ProjectService, dir: &Path, key: &str, made: &str) {
        svc.update_asset(dir, &self.id, |a| {
            if self.is(a) {
                meta_with(a, key, made)
            } else {
                Value::Null
            }
        });
    }
}

fn asset_name(asset: &Asset) -> String {
    Path::new(&asset.path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The frame rate and height the open project wants of an asset's proxy now, and whether it has that one; `None` when
/// the project or the asset is gone, or it is another file now.
fn wanted(svc: &Weak<ProjectService>, dir: &Path, of: &Source) -> Option<(f64, u32, bool)> {
    let (open, state) = svc.upgrade()?.require().ok()?;
    let a = state.project.assets.get(&of.id);
    let a = a.filter(|a| open == dir && of.is(a))?;
    let (fps, height) = (state.project.fps, state.project.height);
    let height = proxy_height_of(dir, height, a);
    Some((
        fps,
        height,
        a.proxy.is_some() && made_at(a, fps, height) && proxy_colour::is_now(a),
    ))
}

/// The proxy job of a video asset (GPU lane; on the processor while a model holds the card), at [`proxy_height`]; the asset then records the proxy, its height, its
/// frame rate and its colours ([`crate::proxy_colour`]). The project's size or rate may change while it waits or works: it makes what the project wants then, and
/// a job `again` that finds it made already has nothing to do.
pub(crate) fn queue_proxy_job(
    svc: &Arc<ProjectService>,
    project_dir: &Path,
    fps: f64,
    project_height: i64,
    asset: &Asset,
    again: bool,
) -> Job {
    let name = asset_name(asset);
    let alpha = asset.alpha == Some(true);
    let height = proxy_height_of(project_dir, project_height, asset);
    let (svc2, src, dir, of) = (
        Arc::downgrade(svc),
        resolve(project_dir, &asset.path),
        project_dir.to_path_buf(),
        Source::of(asset),
    );
    svc.jobs().add(
        JobSpec::new(
            "proxy",
            format!("Proxy: {name}"),
            true,
            move |ctx| async move {
                let processor = ctx.off_the_card().then(ovs_media::processor_share);
                let ext = ovs_media::proxy_ext(alpha, processor.is_some()).await;
                let proxy = of.made("proxies", ext);
                let (mut fps, mut height) = (fps, height);
                match wanted(&svc2, &dir, &of) {
                    Some((_, _, true)) if again => return Ok(json!(proxy)),
                    Some((f, h, _)) => (fps, height) = (f, h),
                    None => {}
                }
                loop {
                    let mut opts = ProxyOpts::new(fps);
                    (opts.height, opts.processor) = (Some(height), processor);
                    opts.cancel = Some(ctx.cancel_token());
                    let c = ctx.clone();
                    opts.on_progress = Some(Box::new(move |f| c.progress(f)));
                    match ovs_media::make_proxy(&src, &dir.join(&proxy), opts).await {
                        Ok(()) => {}
                        Err(e) => return Err(e.into()),
                    }
                    if let Some(s) = svc2.upgrade() {
                        s.update_asset(&dir, &of.id, |a| {
                            if !of.is(a) {
                                return Value::Null;
                            }
                            let mut meta = a.meta.clone();
                            meta.insert("proxyHeight".into(), json!(height));
                            meta.insert("proxyFps".into(), json!(fps));
                            meta.insert(proxy_colour::FIELD.into(), json!(proxy_colour::NOW));
                            json!({ "proxy": proxy, "meta": meta })
                        });
                    }
                    match wanted(&svc2, &dir, &of) {
                        Some((f, h, false)) if (f, h) != (fps, height) => (fps, height) = (f, h),
                        _ => return Ok(json!(proxy)),
                    }
                }
            },
        )
        .about(name)
        .beside_a_model(),
    )
}

/// The job that makes the thumbnails of a video or picture (`meta.thumbs`).
pub(crate) fn queue_thumbs_job(svc: &Arc<ProjectService>, project_dir: &Path, asset: &Asset) {
    // A picture gets a one-tile sheet, so the media list never reads the full-size file; PNG keeps a cut-out's alpha.
    let ext = if asset.kind == AssetKind::Image && asset.alpha == Some(true) {
        "png"
    } else {
        "jpg"
    };
    let of = Source::of(asset);
    let thumbs = of.made("thumbs", ext);
    let name = asset_name(asset);
    let (svc2, src, dir) = (
        Arc::downgrade(svc),
        resolve(project_dir, &asset.path),
        project_dir.to_path_buf(),
    );
    svc.jobs().add(
        JobSpec::new(
            "thumbs",
            format!("Thumbnails: {name}"),
            false,
            move |ctx| async move {
                let thumbs_file = dir.join(&thumbs);
                let made = ovs_media::make_thumbs(&src, &thumbs_file, ThumbOpts::default());
                unless_cancelled(&ctx, async { made.await.map_err(JobError::failed) }).await?;
                if let Some(s) = svc2.upgrade() {
                    of.set(&s, &dir, "thumbs", &thumbs);
                }
                Ok(json!(thumbs))
            },
        )
        .about(name),
    );
}

/// Proxy (GPU lane, video only), thumbnails (video) and waveform (anything with audio). Results land in cache/.
pub fn queue_media_jobs(svc: &Arc<ProjectService>, project_dir: &Path, fps: f64, asset: &Asset) {
    let height = svc.require().map(|(_, s)| s.project.height).unwrap_or(1080);
    queue_media_jobs_at(svc, project_dir, fps, height, asset)
}

fn queue_media_jobs_at(
    svc: &Arc<ProjectService>,
    project_dir: &Path,
    fps: f64,
    project_height: i64,
    asset: &Asset,
) {
    if asset.kind == AssetKind::Video {
        queue_proxy_job(svc, project_dir, fps, project_height, asset, false);
    }
    if matches!(asset.kind, AssetKind::Video | AssetKind::Image) {
        queue_thumbs_job(svc, project_dir, asset);
    }
    if asset.has_audio {
        let waveform = Source::of(asset).made("waveforms", "json");
        queue_waveform_job(svc, project_dir, asset, waveform);
    }
}

/// Makes the asset's waveform as the project's file `waveform`.
fn queue_waveform_job(
    svc: &Arc<ProjectService>,
    project_dir: &Path,
    asset: &Asset,
    waveform: String,
) {
    let (of, name) = (Source::of(asset), asset_name(asset));
    let (svc2, src, dir) = (
        Arc::downgrade(svc),
        resolve(project_dir, &asset.path),
        project_dir.to_path_buf(),
    );
    svc.jobs().add(
        JobSpec::new(
            "waveform",
            format!("Waveform: {name}"),
            false,
            move |ctx| async move {
                let peaks_file = dir.join(&waveform);
                let made = ovs_media::make_waveform(&src, &peaks_file);
                unless_cancelled(&ctx, async { made.await.map_err(JobError::failed) }).await?;
                if let Some(s) = svc2.upgrade() {
                    of.set(&s, &dir, "waveform", &waveform);
                }
                Ok(json!(waveform))
            },
        )
        .about(name),
    );
}

/// The waveforms of the open project from before their version 2, once after it opens. One of a sound that starts later
/// than its file had it too early and is made again, under another name (the studio keeps what it has read of a name);
/// the others are right and only get the version.
pub fn refresh_old_waveforms(svc: &Arc<ProjectService>) {
    let Ok((dir, state)) = svc.require() else {
        return;
    };
    let assets: Vec<Asset> = (state.project.assets.values())
        .filter(|a| a.has_audio && a.meta.get("waveform").is_some_and(Value::is_string))
        .cloned()
        .collect();
    let svc = Arc::downgrade(svc);
    tokio::spawn(async move {
        for a in assets {
            let Some(was) = a.meta.get("waveform").and_then(Value::as_str) else {
                continue;
            };
            let file = dir.join(was);
            if !is_inside_rel(&relative(&dir, &file)) {
                continue;
            }
            let old = {
                let file = file.clone();
                tokio::task::spawn_blocking(move || ovs_media::is_old_waveform(&file)).await
            };
            if !matches!(old, Ok(true)) {
                continue;
            }
            match ovs_media::sound_starts_late(&resolve(&dir, &a.path)).await {
                Ok(true) => {
                    let Some(svc) = svc.upgrade() else { return };
                    if svc.dir().as_deref() == Some(dir.as_path()) {
                        let name = was.strip_suffix(".json").unwrap_or(was);
                        queue_waveform_job(&svc, &dir, &a, format!("{name}-2.json"));
                    }
                }
                Ok(false) => {
                    let marked = move || ovs_media::mark_waveform(&file);
                    let _ = tokio::task::spawn_blocking(marked).await;
                }
                // Its file is not there: looked at again the next time.
                Err(_) => {}
            }
        }
    });
}

/// Copies nothing: stores each file's path (relative inside the project, else absolute) as one addAsset batch, in
/// `run_id` when it is still open (a job that outlived its run imports outside it).
pub async fn import_media(
    svc: &Arc<ProjectService>,
    paths: &[String],
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Vec<Asset>> {
    import_media_with(svc, paths, actor, run_id, None).await
}

/// [`import_media`], each asset starting with `meta` (generated media: `made`, what made it).
pub async fn import_media_with(
    svc: &Arc<ProjectService>,
    paths: &[String],
    actor: &Actor,
    run_id: Option<&str>,
    meta: Option<&Map<String, Value>>,
) -> ApiResult<Vec<Asset>> {
    import_media_each(svc, paths, actor, run_id, |_, _| {
        meta.cloned().unwrap_or_default()
    })
    .await
}

/// [`import_media`], asset `i` (as probed) starting with `meta(i, asset)` (generated media: each its own recipe card).
pub async fn import_media_each(
    svc: &Arc<ProjectService>,
    paths: &[String],
    actor: &Actor,
    run_id: Option<&str>,
    meta: impl Fn(usize, &Asset) -> Map<String, Value>,
) -> ApiResult<Vec<Asset>> {
    import_media_batch(svc, None, paths, actor, run_id, meta, Vec::new).await
}

/// [`import_media_each`] with the ops `extra` makes (called just before they apply, once the files are probed) in the
/// same undoable step: a look's pin with the assets it made. With `into`, only into that project (the paths are inside
/// it): 409 `ProjectChanged` when another is open, before or as the assets would be added.
pub async fn import_media_batch(
    svc: &Arc<ProjectService>,
    into: Option<&Path>,
    paths: &[String],
    actor: &Actor,
    run_id: Option<&str>,
    meta: impl Fn(usize, &Asset) -> Map<String, Value>,
    extra: impl FnOnce() -> Vec<Value>,
) -> ApiResult<Vec<Asset>> {
    let (dir, state) = match into {
        Some(p) => svc.require_in(p)?,
        None => svc.require()?,
    };
    let fps = state.project.fps;
    let mut assets = Vec::with_capacity(paths.len());
    for (i, p) in paths.iter().enumerate() {
        let mut a = probe_asset(&dir, fps, p).await?;
        a.meta.extend(meta(i, &a));
        assets.push(a);
    }
    if assets.is_empty() {
        return Ok(assets);
    }
    let ops: Vec<Value> = assets
        .iter()
        .map(|a| json!({ "op": "addAsset", "asset": a }))
        .chain(extra())
        .collect();
    let names: Vec<String> = assets
        .iter()
        .map(|a| {
            Path::new(&a.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    let run = svc.open_run(run_id);
    let what = format!("Import {}", names.join(", "));
    match into {
        Some(p) => svc.apply_in(p, &ops, actor, run.as_deref(), Some(&what))?,
        None => svc.apply(&ops, actor, run.as_deref(), Some(&what), None)?,
    };
    for a in &assets {
        queue_media_jobs(svc, &dir, fps, a);
    }
    Ok(assets)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, height: Option<f64>, proxy: Option<&str>, made_at: Option<i64>) -> Asset {
        let mut meta = Map::new();
        if let Some(h) = made_at {
            meta.insert("proxyHeight".into(), json!(h));
        }
        Asset {
            id: id.into(),
            path: format!("media/{id}.mp4"),
            kind: AssetKind::Video,
            duration_frames: 30,
            src_fps: Some(30.0),
            width: height.map(|h| h * 16.0 / 9.0),
            height,
            has_audio: false,
            vfr: false,
            proxy: proxy.map(String::from),
            missing: None,
            meta,
            role: None,
            of: None,
            mask_from_sec: None,
            mask_to_sec: None,
            alpha: None,
            marks: None,
        }
    }

    /// The preview shows what the video will be: proxies at the project's height (never above the source's), not a
    /// fixed 540 p that made screen recordings unreadable.
    #[test]
    fn a_proxy_is_made_at_the_project_height_but_never_above_the_source() {
        assert_eq!(proxy_height(1080, Some(1440.0)), 1080);
        assert_eq!(proxy_height(1080, Some(720.0)), 720);
        assert_eq!(proxy_height(2160, Some(1440.0)), 1440);
        assert_eq!(proxy_height(1080, None), 1080);
        assert_eq!(proxy_height(1080, Some(481.0)), 482); // even, as H.264 needs
    }

    /// What is made of an asset lies in the project's cache, whatever the project's file says of it.
    #[test]
    fn what_is_made_of_a_file_stays_in_the_cache() {
        let made = |tag: Value| {
            let mut a = video("a1", None, None, None);
            a.meta.insert(MADE_OF.into(), tag);
            let of = Source::of(&a);
            assert!(of.is(&a));
            of.made("proxies", "mp4")
        };
        assert_eq!(made(json!("f12ab")), "cache/proxies/a1-f12ab.mp4");
        for tag in ["x/../../../../out", r"x\..\..\..\out", "a:b", "", "."] {
            assert_eq!(made(json!(tag)), "cache/proxies/a1.mp4", "{tag}");
        }
    }

    /// Proxies made before (no recorded height, i.e. 540 p) or at another height are made again; ones at the right
    /// height, and assets still waiting for their first proxy, are left alone.
    #[test]
    fn proxies_at_another_height_are_stale() {
        let assets = [
            video("old", Some(1440.0), Some("cache/proxies/old.mp4"), None),
            video("ok", Some(1440.0), Some("cache/proxies/ok.mp4"), Some(1080)),
            video(
                "low",
                Some(1440.0),
                Some("cache/proxies/low.mp4"),
                Some(540),
            ),
            video(
                "small",
                Some(720.0),
                Some("cache/proxies/small.mp4"),
                Some(720),
            ),
            video("waiting", Some(1440.0), None, None),
        ];
        let stale: Vec<&str> = stale_proxies(Path::new("none"), assets.iter(), 30.0, 1080)
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(stale, ["old", "low"]);
    }

    /// The `js_round` the core uses (asset durations, frame sizes, scene frames) is JS `Math.round`, including the
    /// cases `(x + 0.5).floor()` gets wrong.
    #[test]
    fn js_round_matches_math_round_at_the_edges() {
        use super::js_round;
        assert_eq!(js_round(0.49999999999999994), 0.0);
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        // Near 2^52 adding 0.5 rounds the sum up: Math.round(4503599627370497) is 4503599627370497.
        assert_eq!(js_round(4_503_599_627_370_497.0), 4_503_599_627_370_497.0);
    }
}
