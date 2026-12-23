//! Where the render and the frame preview take the clips with page effects from (stage 3 Task 10): each use of such a
//! clip on a sequence (its whole layer and where the clip starts in it), the spans they ask the pump for, and the cache
//! keys of every use still on a sequence (what pruning keeps). Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages
//! (Task 10).
//!
//! A use is keyed by [`effect_use`]: a clip used twice (a nested sequence's item in two places) is two uses, and the
//! layers of one use cut by render chunks share its key. The pump is given the use's whole layer (resolved over the
//! sequence, not cut by a chunk) and the same proxies, alpha decodes and reversed intermediates the caller decodes
//! with, so the span keys of a render, a frame preview and pruning agree.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use ovs_project::{ClipItem, Item, State};

use super::EffectFile;
use super::cache::SpanHold;
use super::pump::{EffectRig, EffectSpanReq, effect_span, effect_span_key, effect_use_key_of};
use super::size::{draw_scale, effect_draw_size, page_draws_smaller, plain_draw_size};
use crate::compose::graph::{Reversed, SpeedFiles, effect_use};
use crate::compose::resolve::{
    Layer, LayerKind, LayerSource, Range, alpha_files, resolve_timeline,
};
use crate::compose::values::values_at;
use crate::preflight::sequence_length;
use crate::scene::{CancellationToken, RenderError};

/// A clip of the project by item id (any sequence).
pub(crate) fn clip_of<'a>(state: &'a State, id: &str) -> Option<&'a ClipItem> {
    state
        .sequences
        .values()
        .flat_map(|q| &q.tracks)
        .flat_map(|t| &t.items)
        .find_map(|i| match i {
            Item::Clip(c) if c.id == id => Some(c),
            _ => None,
        })
}

/// The timeline frame of clip `c`'s frame 0 for the use layer `l` belongs to: the layer starts as many frames after
/// it as its time map's cut is past the clip's own (a clip with speed), or as its key time is past the clip's in point.
pub(crate) fn clip_start_of(l: &Layer, c: &ClipItem) -> i64 {
    match (&l.speed, c.speed_map()) {
        (Some(m), Some(own)) => l.start - (m.cut - own.cut),
        _ => match l.key_from {
            Some(k) => l.start - (k - c.r#in),
            None => l.start,
        },
    }
}

/// One use of a clip with page effects: its whole layer and the timeline frame of its clip's frame 0.
#[derive(Debug, Clone)]
pub(crate) struct EffectUse {
    pub layer: Layer,
    pub clip_start: i64,
}

/// Every use of a clip with page effects on sequence `seq_id`, by [`effect_use`]: its layer over the whole sequence.
/// Two layers of one key (the same clip at the same place in two nested windows) are one use, from the earlier start
/// to the later end. A clip that is not in the project is refused by name.
pub(crate) fn effect_uses(
    state: &State,
    seq_id: &str,
    project_dir: &str,
) -> Result<HashMap<String, EffectUse>, RenderError> {
    let total = sequence_length(state, seq_id);
    let all = resolve_timeline(
        state,
        seq_id,
        Range {
            start: 0,
            end: total,
        },
        project_dir,
    )?;
    let mut uses: HashMap<String, EffectUse> = HashMap::new();
    for l in all {
        if l.kind != LayerKind::Video || !l.made_first() {
            continue;
        }
        let Some(c) = clip_of(state, &l.item_id) else {
            return Err(RenderError::BadRequest(format!(
                "the clip {} with page effects is not in the project",
                l.item_id
            )));
        };
        let clip_start = clip_start_of(&l, c);
        // Only a transition page's part differs from the rest of its clip.
        let l = Layer {
            cut: l.cut.clone().filter(|c| c.is_page()),
            ..l
        };
        match uses.get_mut(&effect_use(&l)) {
            Some(u) => {
                let end = u.layer.end.max(l.end);
                // A clip in a transition comes in several layers: one of them may stand still past its footage.
                let hold = u.layer.hold.or(l.hold);
                if l.start < u.layer.start {
                    u.layer = l;
                }
                u.layer.end = end;
                u.layer.hold = hold;
            }
            None => {
                uses.insert(
                    effect_use(&l),
                    EffectUse {
                        layer: l,
                        clip_start,
                    },
                );
            }
        }
    }
    Ok(uses)
}

/// The files a clip with page effects is decoded from that is smooth, when they are made, or reversed (`None` for any
/// other clip): its intermediates at the paths the render makes them (`speed_media::reversed_path`): its shown range, and
/// the part of it its mask covers.
pub(crate) async fn speed_file_paths(
    state: &State,
    project_dir: &Path,
    l: &Layer,
) -> Result<Option<SpeedFiles>, RenderError> {
    let (Some(tm), LayerSource::File { file, asset_id, .. }, Some(c)) =
        (l.time_map(), &l.source, clip_of(state, &l.item_id))
    else {
        return Ok(None);
    };
    let smooth = crate::smooth::smoothed(state, c, project_dir);
    if !tm.reverse() {
        return Ok(smooth.map(|s| SpeedFiles {
            smooth: Some(s),
            ..SpeedFiles::default()
        }));
    }
    let fps = state.project.fps;
    let alpha = state
        .project
        .assets
        .get(asset_id)
        .is_some_and(|a| a.alpha == Some(true));
    let (clip, mask) = crate::render_timeline::clip_reverses(
        ovs_project::cuts::picture_reach(state, c),
        file,
        alpha,
        l.mask.as_ref().map(|m| {
            let w = crate::render_timeline::held_window(m.window(fps), file, fps);
            (m.file.as_str(), w)
        }),
    );
    let made = |r: crate::render_timeline::ReverseJob| async move {
        let p = crate::speed_media::reversed_path(
            Path::new(&r.src),
            r.range,
            fps,
            r.alpha,
            project_dir,
        )
        .await?;
        Ok::<_, RenderError>(Reversed {
            file: p.to_string_lossy().into_owned(),
            end: r.end,
        })
    };
    let clip = match smooth {
        Some(_) => None,
        None => Some(made(clip).await?),
    };
    let mask = match mask {
        Some(m) => Some(made(m).await?),
        None => None,
    };
    Ok(Some(SpeedFiles { clip, mask, smooth }))
}

/// Whether every page of `l`'s chain draws the same picture, made smaller, when drawn smaller than the project
/// (`super::page_scales`, a folder page with the scripts it holds); a page that cannot be read does not.
async fn chain_scales(project_dir: &Path, l: &Layer) -> bool {
    let (dir, paths) = (
        project_dir.to_path_buf(),
        l.pages.iter().map(|p| p.effect.clone()).collect::<Vec<_>>(),
    );
    tokio::task::spawn_blocking(move || paths.iter().all(|p| page_draws_smaller(&dir, p)))
        .await
        .unwrap_or(false)
}

/// The largest zoom (the transform's scale, its larger side's) clip frames `span` of use `u` show at.
fn largest_zoom(u: &EffectUse, (a, b): (i64, i64)) -> f64 {
    (a..b)
        .map(|c| {
            let v = values_at(&u.layer, (u.clip_start + c) as f64);
            v.scale.abs() * v.scale_x.abs().max(v.scale_y.abs())
        })
        .fold(1.0, f64::max)
}

/// The size and scale the pages of `u` draw span `span` at: for a render to an output of `out`, the size the clip
/// shows at there when every page is written for it (`super::effect_draw_size`); else (a frame preview, `out`
/// `None`, or a page that gives lengths in pixels) the project size. A clip without pages: [`plain_draw_size`].
pub(crate) async fn draw_size(
    state: &State,
    project_dir: &Path,
    u: &EffectUse,
    span: (i64, i64),
    out: Option<(u32, u32)>,
) -> (u32, u32, f64) {
    let project = (
        state.project.width.max(1) as u32,
        state.project.height.max(1) as u32,
    );
    let (w, h) = match (out, &u.layer.source) {
        (Some(out), LayerSource::File { file, .. }) if u.layer.pages.is_empty() => {
            let shown = ovs_media::picture_facts(Path::new(file)).map_or(project, |f| f.shown);
            plain_draw_size(project, out, largest_zoom(u, span), shown)
        }
        (Some(out), _) if effect_draw_size(project, out, 1.0) != project => {
            if chain_scales(project_dir, &u.layer).await {
                effect_draw_size(project, out, largest_zoom(u, span))
            } else {
                project
            }
        }
        _ => project,
    };
    (w, h, draw_scale(w, project.0))
}

/// A span request for `u` (the pump's `pages`, `cancel` and no progress) at the project's fps, drawn at `draw` (size and
/// scale: [`draw_size`]), or at the project's size when `None`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn span_req(
    rig: &Arc<EffectRig>,
    state: &State,
    project_dir: &Path,
    u: &EffectUse,
    span: (i64, i64),
    use_proxies: bool,
    draw: Option<(u32, u32, f64)>,
    pages: usize,
    cancel: &CancellationToken,
) -> Result<EffectSpanReq, RenderError> {
    let dir_str = project_dir.to_string_lossy().into_owned();
    let (w, h, scale) = match draw {
        Some(d) => d,
        None => draw_size(state, project_dir, u, span, None).await,
    };
    let mut speed_files = HashMap::new();
    if let Some(f) = speed_file_paths(state, project_dir, &u.layer).await? {
        speed_files.insert(u.layer.item_id.clone(), f);
    }
    Ok(EffectSpanReq {
        rig: rig.clone(),
        project_dir: project_dir.to_path_buf(),
        layer: u.layer.clone(),
        clip_start: u.clip_start,
        span,
        fps: state.project.fps,
        w,
        h,
        scale,
        use_proxies,
        speed_files,
        alpha_files: alpha_files(&state.project, &dir_str),
        readings: crate::compose::matrix::readings([&u.layer], use_proxies).await?,
        pages,
        cancel: cancel.clone(),
        progress: None,
    })
}

/// The use key ([`super::effect_use_key`]) of every effect span a clip still on a sequence of `state` would use now, at
/// whatever size it is drawn (a render at the project size, at a preset's or at an output size of its own): as a
/// render (no proxies) and as a frame preview (proxies) of each sequence. What effect cache pruning counts as in use
/// (a superset is safe); a use whose key cannot be worked out (its media or page gone) keeps nothing. Each page is
/// read once.
pub async fn effect_spans_in_use(state: &State, project_dir: &Path) -> HashSet<String> {
    let dir_str = project_dir.to_string_lossy().into_owned();
    let rig = Arc::new(EffectRig::new(1));
    let cancel = CancellationToken::new();
    let mut hashes = HashMap::new();
    let mut keys = HashSet::new();
    let mut seqs: Vec<&String> = state.sequences.keys().collect();
    seqs.sort();
    for seq in seqs {
        let size = state.frame_of(seq);
        let Ok(uses) = effect_uses(state, seq, &dir_str) else {
            continue;
        };
        for u in uses.values() {
            let first = u.layer.start - u.clip_start;
            for proxies in [false, true] {
                let req = span_req(
                    &rig,
                    state,
                    project_dir,
                    u,
                    (first, first + 1),
                    proxies,
                    Some((size.width.max(1) as u32, size.height.max(1) as u32, 1.0)),
                    1,
                    &cancel,
                )
                .await;
                if let Ok(req) = req
                    && let Ok(k) = effect_use_key_of(&req, &mut hashes).await
                {
                    keys.insert(k);
                }
            }
        }
    }
    keys
}

/// The spans a preview of `layers` (resolved for one frame, or a few, of sequence `seq_id`) places: those frames of each
/// clip with page effects, read through its proxy as the preview decodes it, from the cache or drawn now in `rigs`'
/// shared rig (its browser launched only when a frame is not cached, and closed when the frames have been idle a
/// while). `cancel` stops the wait for a permit, the launch and the drawing. The spans are held in use (pruning leaves
/// them alone) until the returned hold is dropped: keep it until the frame has read them.
pub async fn frame_effect_files(
    state: &State,
    seq_id: &str,
    project_dir: &Path,
    layers: &[Layer],
    use_proxies: bool,
    cancel: &CancellationToken,
    rigs: &Arc<super::FrameRig>,
) -> Result<(HashMap<String, EffectFile>, SpanHold), RenderError> {
    let mut out = HashMap::new();
    let mut held = SpanHold::default();
    if !layers
        .iter()
        .any(|l| l.kind == LayerKind::Video && l.made_first())
    {
        return Ok((out, held));
    }
    let dir_str = project_dir.to_string_lossy().into_owned();
    let uses = effect_uses(state, seq_id, &dir_str)?;
    let hold = rigs.take(project_dir, cancel).await?;
    let (rig, token) = (hold.rig.clone(), hold.token.clone());
    let mut result = Ok(());
    let mut wanted: Vec<(String, &Layer, i64, i64)> = vec![];
    for l in layers
        .iter()
        .filter(|l| l.kind == LayerKind::Video && l.made_first())
    {
        let key = effect_use(l);
        match wanted.iter_mut().find(|w| w.0 == key) {
            Some(w) => (w.2, w.3) = (w.2.min(l.start), w.3.max(l.end)),
            None => wanted.push((key, l, l.start, l.end)),
        }
    }
    for (key, l, start, end) in wanted {
        let Some(u) = uses.get(&key) else {
            result = Err(RenderError::BadRequest(format!(
                "the clip {} with page effects is not on the sequence",
                l.item_id
            )));
            break;
        };
        // Drawn with the rig's token (its pages outlive this frame); this frame's cancel drops the drawing.
        let made = match span_req(
            &rig,
            state,
            project_dir,
            u,
            (start - u.clip_start, end - u.clip_start),
            use_proxies,
            None,
            1,
            &token,
        )
        .await
        {
            Ok(req) => tokio::select! {
                r = async {
                    // Held before the cache is looked at: pruning cannot take it before the frame is read.
                    held.hold(&super::effects_dir(project_dir), &effect_span_key(&req).await?);
                    effect_span(req).await
                } => r,
                () = cancel.cancelled() => Err(RenderError::Cancelled),
            },
            Err(e) => Err(e),
        };
        match made {
            Ok(f) => {
                out.insert(key, f);
            }
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }
    drop(rig);
    // Its drop schedules the idle close, as a frame dropped mid-way does.
    drop(hold);
    result.map(|()| (out, held))
}
