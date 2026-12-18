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
use super::pump::{EffectRig, EffectSpanReq, effect_span, effect_span_key};
use crate::compose::graph::{Reversed, SpeedFiles, effect_use};
use crate::compose::resolve::{
    Layer, LayerKind, LayerSource, Range, alpha_files, resolve_timeline,
};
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
        if l.kind != LayerKind::Video || l.pages.is_empty() {
            continue;
        }
        let Some(c) = clip_of(state, &l.item_id) else {
            return Err(RenderError::BadRequest(format!(
                "the clip {} with page effects is not in the project",
                l.item_id
            )));
        };
        let clip_start = clip_start_of(&l, c);
        match uses.get_mut(&effect_use(&l)) {
            Some(u) => {
                let end = u.layer.end.max(l.end);
                if l.start < u.layer.start {
                    u.layer = l;
                }
                u.layer.end = end;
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

/// The reversed intermediates a reversed clip with page effects is decoded from (`None` for any other clip), at the
/// paths the render makes them (`speed_media::reversed_path`): its shown range, and the part of it its mask covers.
pub(crate) async fn speed_file_paths(
    state: &State,
    project_dir: &Path,
    l: &Layer,
) -> Result<Option<SpeedFiles>, RenderError> {
    if !l.time_map().is_some_and(|tm| tm.reverse()) {
        return Ok(None);
    }
    let (LayerSource::File { file, asset_id, .. }, Some(c)) =
        (&l.source, clip_of(state, &l.item_id))
    else {
        return Ok(None);
    };
    let fps = state.project.fps;
    let alpha = state
        .project
        .assets
        .get(asset_id)
        .is_some_and(|a| a.alpha == Some(true));
    let (clip, mask) = crate::render_timeline::clip_reverses(
        c,
        file,
        alpha,
        l.mask.as_ref().map(|m| (m.file.as_str(), m.window(fps))),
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
    let clip = made(clip).await?;
    let mask = match mask {
        Some(m) => Some(made(m).await?),
        None => None,
    };
    Ok(Some(SpeedFiles { clip, mask }))
}

/// A span request for `u` (the pump's `pages`, `cancel` and no progress), decoded at the project's size and fps.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn span_req(
    rig: &Arc<EffectRig>,
    state: &State,
    project_dir: &Path,
    u: &EffectUse,
    span: (i64, i64),
    use_proxies: bool,
    pages: usize,
    cancel: &CancellationToken,
) -> Result<EffectSpanReq, RenderError> {
    let dir_str = project_dir.to_string_lossy().into_owned();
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
        w: state.project.width.max(1) as u32,
        h: state.project.height.max(1) as u32,
        use_proxies,
        speed_files,
        alpha_files: alpha_files(&state.project, &dir_str),
        pages,
        cancel: cancel.clone(),
        progress: None,
    })
}

/// The cache key of every effect span a clip still on a sequence of `state` would use now: as a render (no proxies)
/// and as a frame preview (proxies) of each sequence. What effect cache pruning must leave alone (a superset is safe);
/// a use whose key cannot be worked out (its media or page gone) keeps nothing.
pub async fn effect_spans_in_use(state: &State, project_dir: &Path) -> HashSet<String> {
    let dir_str = project_dir.to_string_lossy().into_owned();
    let rig = Arc::new(EffectRig::new(1));
    let cancel = CancellationToken::new();
    let mut keys = HashSet::new();
    let mut seqs: Vec<&String> = state.sequences.keys().collect();
    seqs.sort();
    for seq in seqs {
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
                    1,
                    &cancel,
                )
                .await;
                if let Ok(req) = req
                    && let Ok(k) = effect_span_key(&req).await
                {
                    keys.insert(k);
                }
            }
        }
    }
    keys
}

/// The spans a one-frame preview of `layers` (resolved at frame `at` of sequence `seq_id`) places: one frame of each
/// clip with page effects, read through its proxy as the preview decodes it, from the cache or drawn now in `rigs`'
/// shared rig (its browser launched only when a frame is not cached, and closed when the frames have been idle a
/// while). `cancel` stops the wait for a permit, the launch and the drawing.
pub async fn frame_effect_files(
    state: &State,
    seq_id: &str,
    project_dir: &Path,
    layers: &[Layer],
    use_proxies: bool,
    cancel: &CancellationToken,
    rigs: &Arc<super::FrameRig>,
) -> Result<HashMap<String, EffectFile>, RenderError> {
    let mut out = HashMap::new();
    if !layers
        .iter()
        .any(|l| l.kind == LayerKind::Video && !l.pages.is_empty())
    {
        return Ok(out);
    }
    let dir_str = project_dir.to_string_lossy().into_owned();
    let uses = effect_uses(state, seq_id, &dir_str)?;
    let hold = rigs.take(project_dir, cancel).await?;
    let (rig, token) = (hold.rig.clone(), hold.token.clone());
    let mut result = Ok(());
    for l in layers
        .iter()
        .filter(|l| l.kind == LayerKind::Video && !l.pages.is_empty())
    {
        let key = effect_use(l);
        let Some(u) = uses.get(&key) else {
            result = Err(RenderError::BadRequest(format!(
                "the clip {} with page effects is not on the sequence",
                l.item_id
            )));
            break;
        };
        let first = l.start - u.clip_start;
        // Drawn with the rig's token (its pages outlive this frame); this frame's cancel drops the drawing.
        let made = match span_req(
            &rig,
            state,
            project_dir,
            u,
            (first, first + 1),
            use_proxies,
            1,
            &token,
        )
        .await
        {
            Ok(req) => tokio::select! {
                r = effect_span(req) => r,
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
    result.map(|()| out)
}
