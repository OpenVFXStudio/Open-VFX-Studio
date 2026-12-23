//! Flattens a sequence (recursing into nested sequence items) into positioned layers. Port of
//! `packages/project/src/resolve.ts`.
use std::sync::{Arc, OnceLock};

use ovs_project::cuts::{
    CutSide, Footage, LayerCut, Part, Ramp, RampDir, footage, footage_frame, picture_parts,
    picture_ramps, sequence_edges, sound_part,
};
use ovs_project::sound::{DuckRef, MixStep, Tone};
use ovs_project::{
    AssetKind, BlurKind, BlurRegion, CaptionLook, CaptionWord, Chroma, ClipEffect, Color,
    DEFAULT_TRANSFORM, Item, Keyed, PageEffect, PresetEffect, Shape, SpeedMap, State, Steady,
    TimeMap, TrackKind, Transform, item_key_frame, item_uses_keys,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayerKind {
    Video,
    Audio,
    Caption,
    /// A blur item: blurs or pixelates a rectangle of what is beneath it.
    Blur,
    /// An adjustment clip: its colour and effects on everything beneath it.
    Adjustment,
}

/// Frames `[start, end)` on the root timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub start: i64,
    pub end: i64,
}

/// A word of a caption as it is drawn: the one being said from root timeline frame `at` until the next one is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaidWord {
    pub text: String,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LayerSource {
    #[serde(rename_all = "camelCase")]
    File {
        file: String,
        asset_id: String,
        proxy: Option<String>,
        in_sec: f64,
        has_audio: bool,
        asset_kind: AssetKind,
    },
    #[serde(rename_all = "camelCase")]
    Scene {
        scene: String,
        props: Map<String, Value>,
        in_sec: f64,
        /// The scene's length in frames (its `durationInFrames`): the item's in point plus its duration.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_frames: Option<i64>,
    },
    Text {
        text: String,
        style: String,
        /// The line's own look over its track's; absent when neither has one (drawn as captions always were).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look: Option<CaptionLook>,
        /// With a look that shows which word is said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        words: Option<Vec<SaidWord>>,
    },
    /// What is beneath `region` (project pixels) is blurred or pixelated by `strength` pixels.
    Blur {
        region: BlurRegion,
        effect: BlurKind,
        #[serde(serialize_with = "js_f64")]
        strength: f64,
    },
    /// An adjustment clip's picture: everything beneath it, whole (`true`).
    Beneath { beneath: bool },
}

/// Integral numbers print as integers (`20`, not `20.0`), as in the TS layers.
pub(crate) fn js_f64<S: serde::Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9e15 {
        s.serialize_i64(*v as i64)
    } else {
        s.serialize_f64(*v)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layer {
    pub kind: LayerKind,
    /// Stacking rank, 0 = bottom; unique across all layers of one resolve.
    pub z: i64,
    /// Frames, absolute on the root sequence timeline, clipped to the requested range.
    pub start: i64,
    pub end: i64,
    pub item_id: String,
    pub source: LayerSource,
    pub transform: Transform,
    pub volume_db: Keyed,
    /// A clip's mask (video layers only): the mask file, the source seconds it covers and how it is applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<LayerMask>,
    /// The item's own key time at the layer's first frame (a clip's source frames, a scene's scene frames); present
    /// when the item has keys, a colour block or an effect that is on, and never on a layer with `speed`. Keys are
    /// read at `key_from + (frame - start)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_from: Option<i64>,
    /// A clip with speed (every layer of it): its time map, `cut` being the clip's `speedCut` plus the frames the
    /// layer starts after the clip. Timeline frame `start + t` shows key time `key_time(t)` (where its keys are read)
    /// and the source frame `shown_frame(t)`; `source.in_sec` is the frame shown at `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<SpeedMap>,
    /// `speed` prepared once ([`Layer::time_map`]); not part of the layer's value. Set `speed` before the first use.
    #[serde(skip)]
    pub prepared: Prepared,
    /// A clip's colour grade (video layers only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// A clip's preset effects that are on (video layers only); absent when none are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<PresetEffect>,
    /// A clip's page effects that are on, in order (video and image layers); absent when none are. Stage 3.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<PageEffect>,
    /// The strips a sound passes on its way out, from its own track to the root sequence's master, those that change
    /// it (sound layers only; absent when none does).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mix: Vec<MixStep>,
    /// One side of a transition (video layers, [`ovs_project::cuts`]): drawn on its own frame-sized picture and mixed
    /// with the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<LayerCut>,
    /// The frames there are of the footage, on a layer that asks for others: the nearest one stands still.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Footage>,
    /// Fades, and on an audio layer a transition's crossfade: on top of its opacity or its volume.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ramps: Vec<Ramp>,
    /// A clip's tone: its bands and voice tools that change something (sound layers only). The sound is then read from
    /// the file made with it (`crate::tone`), as a clip with speed is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
    /// The ducked tracks it passes on its way out (sound layers only; absent when none is).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ducks: Vec<DuckRef>,
    /// A clip's chroma key (video layers only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chroma: Option<Chroma>,
    /// A steadied clip (layers of a video file only): worked out on its own picture, before its effects and transform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steady: Option<Steady>,
    /// Drawn masks (video and adjustment layers): what of the layer is kept, before its transform.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<Shape>,
}

/// A layer's time map, built on first use so reading a value stays O(1) per frame (a ramp's table is built once per
/// layer, not per call). Equal to any other: it only caches `Layer::speed`.
#[derive(Debug, Clone, Default)]
pub struct Prepared(OnceLock<Option<Arc<TimeMap>>>);

impl Prepared {
    fn of(tm: Arc<TimeMap>) -> Self {
        Prepared(OnceLock::from(Some(tm)))
    }
}

impl PartialEq for Prepared {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Layer {
    /// Whether its picture is made first and read from the effect cache: it is steadied or has page effects on.
    pub fn made_first(&self) -> bool {
        !self.pages.is_empty() || self.steady.is_some()
    }

    /// The layer's prepared time map, or `None` for a layer without speed (or with a map that does not prepare, which
    /// a resolved layer never has: resolve refuses it).
    pub fn time_map(&self) -> Option<&TimeMap> {
        let speed = self.speed.as_ref()?;
        self.prepared
            .0
            .get_or_init(|| speed.try_prepare().ok().map(Arc::new))
            .as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerMask {
    pub file: String,
    pub asset_id: String,
    pub from_sec: f64,
    pub to_sec: f64,
    pub invert: bool,
    pub feather: f64,
    pub grow: f64,
}

/// The source frames a mask covers ([`LayerMask::window`]): its frame `n - from` is source frame `n`, from `from` up to
/// `to` (exclusive) when the mask has an end. The render reads a speed clip's mask through it (graph and the reversed
/// intermediate of the mask alike).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaskWindow {
    pub from: i64,
    pub to: Option<i64>,
}

impl MaskWindow {
    /// Whether the mask covers source frame `n`.
    pub fn reaches(&self, n: i64) -> bool {
        n >= self.from && self.to.is_none_or(|e| n < e)
    }

    /// The same where the source's pictures end with frame `last`, which stands still from there: a mask that covers that
    /// one goes on covering it, however long it stands.
    pub fn held(self, last: i64) -> MaskWindow {
        let to = self.to.filter(|_| !self.reaches(last));
        MaskWindow { to, ..self }
    }

    /// The part of the source range `[a, b)` the mask covers, if any.
    pub fn within(&self, (a, b): (i64, i64)) -> Option<(i64, i64)> {
        let (lo, hi) = (a.max(self.from), self.to.map_or(b, |t| b.min(t)));
        (lo < hi).then_some((lo, hi))
    }
}

impl LayerMask {
    /// The source frames the mask covers at `fps`: from `round(from_sec * fps)`, to `round(to_sec * fps)` when
    /// `to_sec > from_sec` (a mask without an end runs to its file's end).
    pub fn window(&self, fps: f64) -> MaskWindow {
        MaskWindow {
            from: crate::js::js_round(self.from_sec * fps) as i64,
            to: (self.to_sec > self.from_sec)
                .then(|| crate::js::js_round(self.to_sec * fps) as i64),
        }
    }
}

/// The TS `ResolveError`: code `Invalid`, message prefixed `Invalid: `.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Invalid: {0}")]
pub struct ResolveError(pub String);

impl ResolveError {
    pub fn code(&self) -> &'static str {
        "Invalid"
    }
}

const MAX_DEPTH: usize = 8;
const IDENTITY: Transform = DEFAULT_TRANSFORM;

fn is_abs(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || p.starts_with('/')
        || p.starts_with('\\')
}

/// Tiny pure path join (forward slashes): absolute `p` or an empty `dir` leave `p` untouched.
/// The files (originals and proxies) of transparent assets stored as VP9 (WebM), as the graph's `alpha_files`.
pub fn alpha_files(
    project: &ovs_project::Project,
    project_dir: &str,
) -> std::collections::HashSet<String> {
    project
        .assets
        .values()
        .filter(|a| a.alpha == Some(true))
        .flat_map(|a| {
            [Some(a.path.as_str()), a.proxy.as_deref()]
                .into_iter()
                .flatten()
                // libvpx decodes VP9 only: a transparent PNG or ProRes keeps its own decoder (which keeps alpha).
                .filter(|p| is_webm(p))
                .map(|p| join_path(project_dir, p))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn is_webm(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    l.ends_with(".webm") || l.ends_with(".mkv")
}

pub fn join_path(dir: &str, p: &str) -> String {
    if is_abs(p) || dir.is_empty() {
        return p.to_string();
    }
    format!(
        "{}/{}",
        dir.replace('\\', "/").trim_end_matches('/'),
        p.replace('\\', "/")
    )
}

struct Raw {
    layer: Layer,
    key: Vec<usize>,
}

/// A stretch of an item (frames of its sequence) that is drawn or heard by itself ([`ovs_project::cuts`]).
struct Span {
    start: i64,
    end: i64,
    only: Part,
    cut: Option<LayerCut>,
    ramps: Vec<Ramp>,
}

/// The stretches of an item with a transition or a fade; the whole item (`None`) of any other.
fn spans(
    project: &ovs_project::Project,
    item: &Item,
    edges: Option<&ovs_project::cuts::Edges>,
    shift: i64,
    prefix: &[usize],
) -> Vec<Option<Span>> {
    let Some(e) = edges else {
        return vec![None];
    };
    let placed = |mut r: Ramp| {
        r.start += shift;
        r.end += shift;
        r
    };
    let fades: Vec<Ramp> = picture_ramps(item, e).into_iter().map(placed).collect();
    let mut out: Vec<Option<Span>> = vec![];
    for p in picture_parts(item, e) {
        let cut = p.cut.map(|(c, side)| {
            let own = item.id() == c.from.id() || item.id() == c.to.id();
            layer_cut(
                &c,
                side,
                shift,
                prefix,
                if own { c.from.id() } else { item.id() },
            )
        });
        let over = |r: &&Ramp| r.start < p.end + shift && r.end > p.start + shift;
        let mut ramps: Vec<Ramp> = fades.iter().filter(over).copied().collect();
        // A scene has no effect pages: over a clip that a transition page draws it comes in as a dissolve.
        if let Some(c) = cut
            .as_ref()
            .filter(|c| c.is_page() && c.side == CutSide::To)
            && matches!(item, Item::Scene(_))
        {
            ramps.push(Ramp {
                start: c.start,
                end: c.end,
                dir: RampDir::In,
                cross: false,
            });
        }
        out.push(Some(Span {
            start: p.start,
            end: p.end,
            only: Part::Picture,
            cut,
            ramps,
        }));
    }
    if matches!(item, Item::Clip(_)) {
        let (start, end, ramps) = sound_part(project, item, e);
        out.push(Some(Span {
            start,
            end,
            only: Part::Sound,
            cut: None,
            ramps: ramps.into_iter().map(placed).collect(),
        }));
    }
    out
}

/// A transition's side as its layer carries it. Its `id` tells the pairs of one frame apart: where the sequence is nested,
/// and the item before the cut (a Subject on top copy is a side by itself).
fn layer_cut(
    cut: &ovs_project::cuts::Cut,
    side: CutSide,
    shift: i64,
    prefix: &[usize],
    id: &str,
) -> LayerCut {
    let mut path: Vec<String> = prefix.iter().map(usize::to_string).collect();
    path.push(id.to_string());
    LayerCut {
        id: path.join("/"),
        side,
        kind: cut.transition.kind.clone(),
        start: cut.start + shift,
        end: cut.end + shift,
        settings: cut.transition.settings.clone(),
    }
}

/// Where a (nested) sequence sits in the ones above it.
struct At<'a> {
    depth: usize,
    /// The sequences above it.
    stack: &'a [String],
    /// Its place in the stacking order.
    prefix: &'a [usize],
    /// The tracks above it are heard: a sequence item on a silent track is silent as a whole.
    heard: bool,
    /// The strips a sound passes above it, from the first to the last.
    mix: &'a [MixStep],
    /// The ducked tracks above it, likewise.
    ducks: &'a [DuckRef],
}

struct Walker<'a> {
    state: &'a State,
    fps: f64,
    project_dir: &'a str,
    out: Vec<Raw>,
}

impl Walker<'_> {
    fn walk(
        &mut self,
        seq_id: &str,
        shift: i64,
        win: (i64, i64),
        at: At,
    ) -> Result<(), ResolveError> {
        let At {
            depth,
            stack,
            prefix,
            heard,
            mix: outer,
            ducks: outer_ducks,
        } = at;
        if stack.iter().any(|s| s == seq_id) {
            let mut chain = stack.to_vec();
            chain.push(seq_id.to_string());
            return Err(ResolveError(format!(
                "sequence cycle: {}",
                chain.join(" -> ")
            )));
        }
        if depth > MAX_DEPTH {
            return Err(ResolveError(format!(
                "sequence nesting deeper than {MAX_DEPTH}"
            )));
        }
        let Some(seq) = self.state.sequences.get(seq_id) else {
            return Err(ResolveError(format!("sequence {seq_id} not found")));
        };
        let edges = sequence_edges(seq);
        for (ti, track) in seq.tracks.iter().enumerate() {
            if track.muted {
                continue;
            }
            // Solo is about sound only: pictures stay.
            let heard = heard && seq.heard(track);
            let mix: Vec<MixStep> = MixStep::new(track.volume_db, track.pan)
                .into_iter()
                .chain(MixStep::new(seq.master_db, None))
                .chain(outer.iter().copied())
                .collect();
            let ducks: Vec<DuckRef> = (track.duck.iter())
                .map(|_| DuckRef {
                    sequence: seq_id.to_string(),
                    track: track.id.clone(),
                    shift,
                })
                .chain(outer_ducks.iter().cloned())
                .collect();
            let whole = track.items.iter().enumerate().flat_map(|(ii, item)| {
                let e = edges.get(item.id());
                spans(&self.state.project, item, e, shift, prefix)
                    .into_iter()
                    .map(move |span| (ii, item, span))
            });
            for (ii, item, span) in whole.collect::<Vec<_>>() {
                let len = match item {
                    Item::Clip(c) => c.len(),
                    Item::Sequence(s) => s.out - s.r#in,
                    Item::Scene(s) => s.duration,
                    Item::Caption(c) => c.duration,
                    Item::Blur(b) => b.duration,
                    Item::Adjustment(a) => a.duration,
                };
                let s = item.start() + shift;
                let (from, to) = match &span {
                    Some(p) => (p.start + shift, p.end + shift),
                    None => (s, s + len),
                };
                let lo = from.max(win.0);
                let hi = to.min(win.1);
                if hi <= lo {
                    continue;
                }
                let cut = lo - s;
                // A clip with speed carries its map (cut by the window) instead of key_from: its keys are read
                // through the map. Input that never passed the schema check is refused here, never a panic.
                let speed = match item {
                    Item::Clip(c) => c.speed_map().map(|m| SpeedMap {
                        cut: m.cut.saturating_add(cut),
                        ..m
                    }),
                    _ => None,
                };
                let time_map = match &speed {
                    Some(m) => {
                        Some(Arc::new(m.try_prepare().map_err(|e| {
                            ResolveError(format!("{e} (item {})", item.id()))
                        })?))
                    }
                    None => None,
                };
                let paged = span
                    .as_ref()
                    .and_then(|p| p.cut.as_ref())
                    .is_some_and(LayerCut::is_page)
                    && matches!(item, Item::Clip(_));
                let key_from = (speed.is_none() && (paged || item_uses_keys(item)))
                    .then(|| item_key_frame(item, cut));
                let only = span.as_ref().map(|p| p.only);
                // Footage it asks for and there is none of stands still at its nearest frame.
                let hold = only
                    .and_then(|what| footage(&self.state.project, item, what))
                    .filter(|r| {
                        [cut, cut + hi - lo - 1].iter().any(|t| {
                            let f = footage_frame(item, *t);
                            f < r.from || f >= r.to
                        })
                    });
                let mut key = prefix.to_vec();
                key.extend([ti, ii]);
                let own = match item {
                    Item::Clip(c) => c.sound,
                    _ => None,
                };
                let mk = |kind, source, transform, volume_db| Layer {
                    kind,
                    z: 0,
                    start: lo,
                    end: hi,
                    item_id: item.id().to_string(),
                    source,
                    transform,
                    volume_db,
                    mask: None,
                    key_from,
                    speed: speed.clone(),
                    prepared: time_map.clone().map(Prepared::of).unwrap_or_default(),
                    color: None,
                    effects: vec![],
                    pages: vec![],
                    mix: match kind {
                        // A clip's own pan is the first strip its sound passes.
                        LayerKind::Audio => own
                            .and_then(|s| MixStep::new(None, s.pan))
                            .into_iter()
                            .chain(mix.iter().copied())
                            .collect(),
                        _ => vec![],
                    },
                    tone: own
                        .filter(|_| kind == LayerKind::Audio)
                        .and_then(|s| s.tone.set()),
                    ducks: match kind {
                        LayerKind::Audio => ducks.clone(),
                        _ => vec![],
                    },
                    cut: span.as_ref().and_then(|p| p.cut.clone()),
                    hold,
                    ramps: span.as_ref().map(|p| p.ramps.clone()).unwrap_or_default(),
                    chroma: None,
                    steady: None,
                    shapes: vec![],
                };
                match item {
                    Item::Clip(c) => {
                        let Some(asset) = self.state.project.assets.get(&c.asset) else {
                            return Err(ResolveError(format!(
                                "asset {} not found (item {})",
                                c.asset, c.id
                            )));
                        };
                        let source = LayerSource::File {
                            file: join_path(self.project_dir, &asset.path),
                            asset_id: asset.id.clone(),
                            // JS truthiness: an empty proxy string means "no proxy".
                            proxy: asset
                                .proxy
                                .as_deref()
                                .filter(|p| !p.is_empty())
                                .map(|p| join_path(self.project_dir, p)),
                            in_sec: time_map
                                .as_ref()
                                .map_or(c.r#in + cut, |tm| tm.shown_frame(0.0))
                                as f64
                                / self.fps,
                            has_audio: asset.has_audio,
                            asset_kind: asset.kind,
                        };
                        let mask = match &c.mask {
                            None => None,
                            Some(m) => {
                                let Some(ma) = self.state.project.assets.get(&m.asset) else {
                                    return Err(ResolveError(format!(
                                        "mask asset {} not found (item {})",
                                        m.asset, c.id
                                    )));
                                };
                                Some(LayerMask {
                                    file: join_path(self.project_dir, &ma.path),
                                    asset_id: ma.id.clone(),
                                    from_sec: ma.mask_from_sec.unwrap_or(0.0),
                                    to_sec: ma.mask_to_sec.unwrap_or(0.0),
                                    invert: m.invert,
                                    feather: m.feather,
                                    grow: m.grow,
                                })
                            }
                        };
                        let sound = heard && c.audio != Some(false);
                        if track.kind == TrackKind::Audio || asset.kind == AssetKind::Audio {
                            if sound && only != Some(Part::Picture) {
                                self.out.push(Raw {
                                    layer: mk(
                                        LayerKind::Audio,
                                        source,
                                        c.transform.clone(),
                                        c.volume_db.clone(),
                                    ),
                                    key,
                                });
                            }
                        } else {
                            let mut video = mk(
                                LayerKind::Video,
                                source.clone(),
                                c.transform.clone(),
                                c.volume_db.clone(),
                            );
                            video.mask = mask;
                            video.color = c.color.clone();
                            video.chroma = c.chroma.clone();
                            video.steady = c.steady.filter(|_| asset.kind == AssetKind::Video);
                            video.shapes = c.shapes.clone().unwrap_or_default();
                            let on = || c.effects.iter().flatten().filter(|e| e.on());
                            video.effects =
                                on().filter_map(ClipEffect::as_preset).cloned().collect();
                            video.pages = on().filter_map(ClipEffect::as_page).cloned().collect();
                            let drawn = video.cut.as_ref().and_then(LayerCut::page);
                            video.pages.extend(drawn);
                            if only != Some(Part::Sound) {
                                self.out.push(Raw {
                                    layer: video,
                                    key: key.clone(),
                                });
                            }
                            if sound
                                && only != Some(Part::Picture)
                                && asset.kind == AssetKind::Video
                                && asset.has_audio
                            {
                                self.out.push(Raw {
                                    layer: mk(
                                        LayerKind::Audio,
                                        source,
                                        c.transform.clone(),
                                        c.volume_db.clone(),
                                    ),
                                    key,
                                });
                            }
                        }
                    }
                    Item::Scene(sc) => {
                        // From its in point; the scene is that much longer than the item.
                        let source = LayerSource::Scene {
                            scene: sc.src.clone(),
                            props: sc.props.clone(),
                            in_sec: (sc.r#in + cut) as f64 / self.fps,
                            duration_frames: Some(sc.r#in + sc.duration),
                        };
                        let mut layer = mk(
                            LayerKind::Video,
                            source,
                            sc.transform.clone(),
                            Keyed::Num(0.0),
                        );
                        layer.shapes = sc.shapes.clone().unwrap_or_default();
                        self.out.push(Raw { layer, key });
                    }
                    Item::Caption(c) => {
                        let look = CaptionLook::of(track.look.as_ref(), c.look.as_ref());
                        let follows = look.as_ref().is_some_and(CaptionLook::follows_words);
                        let said = |w: &CaptionWord| SaidWord {
                            text: w.text.clone(),
                            at: s + w.start,
                        };
                        let words = c.words.as_ref().filter(|_| follows);
                        let source = LayerSource::Text {
                            text: c.text.clone(),
                            style: c.style.clone(),
                            words: words.map(|w| w.iter().map(said).collect()),
                            look,
                        };
                        self.out.push(Raw {
                            layer: mk(LayerKind::Caption, source, IDENTITY, Keyed::Num(0.0)),
                            key,
                        });
                    }
                    Item::Blur(b) => {
                        let source = LayerSource::Blur {
                            region: b.region,
                            effect: b.kind,
                            strength: b.strength,
                        };
                        self.out.push(Raw {
                            layer: mk(LayerKind::Blur, source, IDENTITY, Keyed::Num(0.0)),
                            key,
                        });
                    }
                    // One that changes nothing is no layer at all.
                    Item::Adjustment(_) if !item_uses_keys(item) => {}
                    Item::Adjustment(a) => {
                        let source = LayerSource::Beneath { beneath: true };
                        let mut layer =
                            mk(LayerKind::Adjustment, source, IDENTITY, Keyed::Num(0.0));
                        layer.color = a.color.clone();
                        layer.effects =
                            (a.effects.iter().flatten().filter(|e| e.on).cloned()).collect();
                        layer.shapes = a.shapes.clone().unwrap_or_default();
                        self.out.push(Raw { layer, key });
                    }
                    Item::Sequence(n) => {
                        let mut next = stack.to_vec();
                        next.push(seq_id.to_string());
                        self.walk(
                            &n.sequence,
                            shift + n.start - n.r#in,
                            (lo, hi),
                            At {
                                depth: depth + 1,
                                stack: &next,
                                prefix: &key,
                                heard,
                                mix: &mix,
                                ducks: &ducks,
                            },
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Flattens `sequence_id` into positioned layers, dropping muted tracks and clipping to `range` (frames).
/// `project_dir` resolves relative asset paths (`""` leaves them as they are).
pub fn resolve_timeline(
    state: &State,
    sequence_id: &str,
    range: Range,
    project_dir: &str,
) -> Result<Vec<Layer>, ResolveError> {
    let mut w = Walker {
        state,
        fps: state.project.fps,
        project_dir,
        out: vec![],
    };
    let root = At {
        depth: 0,
        stack: &[],
        prefix: &[],
        heard: true,
        mix: &[],
        ducks: &[],
    };
    w.walk(sequence_id, 0, (range.start, range.end), root)?;
    // Stable, like JS Array.prototype.sort: a clip's video and audio layers share a key and keep their order.
    w.out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(w.out
        .into_iter()
        .enumerate()
        .map(|(z, mut r)| {
            r.layer.z = z as i64;
            r.layer
        })
        .collect())
}
