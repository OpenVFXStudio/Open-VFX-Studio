//! FFmpeg filter-graph builder. Port of `packages/render/src/compose/graph.ts`; the text is byte-identical to
//! the TypeScript output (numbers are printed with [`js_num`], rounding follows `Math.round`).
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::Arc;

use ovs_project::AssetKind;
use ovs_project::cuts::ramp_gain;
use ovs_project::sound::duck_db;
use serde::{Deserialize, Serialize};

use super::chain::{self, ChunkUse};
use super::key::key_filters;
use super::matrix;
use super::pick;
use super::resolve::{Layer, LayerKind, LayerSource, Range};
use super::shapes::{MaskFile, shapes_at};
use super::transition;
use super::values::{FrameValues, values_at};
use crate::caption_sheet;
use crate::caption_stack::shift_of;
use crate::captions::{CaptionFile, key_of};
use crate::effects::EffectFile;
use crate::js::{js_num, js_round};
use crate::smooth::Smoothed;
use crate::speed_media::frame_pts;
use ovs_media::{GridRead, grid_lead, grid_read, grid_read_held};

/// Clears a frame's colour and washes (for a scene layer, whose chain has neither).
fn without_look(v: &mut FrameValues) {
    v.exposure = 0.0;
    v.contrast = 0.0;
    v.saturation = 0.0;
    v.temperature = 0.0;
    v.vibrance = 0.0;
    v.washes.clear();
    v.grade = None;
    v.pick = None;
}

/// Build only the video or only the audio side (the other output label is then absent from the filter).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Only {
    Video,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphOptions {
    pub fps: f64,
    /// Output size in pixels.
    pub width: f64,
    pub height: f64,
    /// Frames on the timeline; output time 0 is `range.start`.
    pub range: Range,
    pub use_proxies: bool,
    /// Rendered scene movies, keyed by scene item id (preferred) or scene src.
    #[serde(default)]
    pub scene_files: HashMap<String, String>,
    /// Project resolution, to scale transform offsets and caption size for smaller outputs. Default = output size.
    #[serde(default)]
    pub project_width: Option<f64>,
    #[serde(default)]
    pub project_height: Option<f64>,
    #[serde(default)]
    pub sample_rate: Option<f64>,
    #[serde(default)]
    pub font_file: Option<String>,
    #[serde(default)]
    pub only: Option<Only>,
    /// Files whose picture is VP9 with alpha: decoded with libvpx so the transparency survives.
    #[serde(default)]
    pub alpha_files: std::collections::HashSet<String>,
    /// The reversed intermediates of reversed clips with speed, by item id (the render makes them before its chunks).
    /// A reversed layer that shows more than one frame reads its picture (and mask) there.
    #[serde(default)]
    pub speed_files: HashMap<String, SpeedFiles>,
    /// The sounds of clips with speed, made through their time map, by item id (the render makes them before its
    /// chunks). Every sound layer of a clip with speed reads its part of its clip's sound there.
    #[serde(default)]
    pub speed_sounds: HashMap<String, SpeedSound>,
    /// The cached spans of clips with page effects (stage 3), by layer use ([`effect_use`]): a layer with page effects
    /// reads its picture there (the effect's output, mask and time map applied) in place of its source. Empty leaves
    /// the text of every other layer as it was.
    #[serde(default)]
    pub effect_files: HashMap<String, EffectFile>,
    /// How clips' own files are read whose colours need more than [`matrix::READ`] ([`matrix::readings`]).
    #[serde(default)]
    pub readings: HashMap<String, matrix::Reading>,
    /// What the ducked tracks do (`crate::duck`): every sound layer that passes one follows its points.
    #[serde(default)]
    pub ducking: crate::duck::Ducking,
    /// The LUTs of the clips' colour blocks: project path (`luts/film.cube`) to the file `lut3d` reads
    /// ([`super::grade::lut_files`]).
    #[serde(default)]
    pub lut_files: HashMap<String, String>,
    /// The captions with a look, drawn, by [`key_of`] (`crate::captions`). A caption without a look is written
    /// here as text, as it always was.
    #[serde(default)]
    pub caption_files: HashMap<String, CaptionFile>,
}

/// The sound of a clip with speed, made through its whole time map (`crate::speed_sound`): `file` starts at the
/// clip's first frame and is exactly as long as the clip. `cut` is the clip's own `speedCut`: a layer of the clip (cut
/// by a chunk, a split or a sequence item's window) carries a larger one in its map, and starts that many frames in.
/// A clip with a tone but no speed has one too, `cut` being its `in`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedSound {
    pub file: String,
    pub cut: i64,
}

/// The graph's sample rate when [`GraphOptions::sample_rate`] is not given (the render's): the render makes its speed
/// sounds at it, so they go into the mix without a resample.
pub const SAMPLE_RATE: u32 = 48000;

/// A reversed intermediate: its file frame `j` is source frame `end - 1 - j` (it reverses a range ending at `end`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reversed {
    pub file: String,
    pub end: i64,
}

/// The files a clip with speed is read from. A reversed clip's intermediates: its picture's (its shown range `in..out`;
/// not where there is a smooth one) and its mask's (the part of that range the mask covers; absent when the clip has no
/// mask or the mask does not reach the range). And a smooth clip's picture, slowed and turned round already.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedFiles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<Reversed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<Reversed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<Smoothed>,
}

/// `inputs` are the FFmpeg argument groups (one per `-i`), `filter` the `-/filter_complex` text, and the two
/// labels the `-map` targets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    pub inputs: Vec<Vec<String>>,
    pub filter: String,
    pub video_out: String,
    pub audio_out: String,
    /// The pictures of the layers' drawn masks, among the inputs: write them before ffmpeg starts
    /// ([`shapes::write_all`]).
    #[serde(skip)]
    pub masks: Vec<Arc<MaskFile>>,
}

/// `inputs` as ffmpeg takes them, every video among them read with [`ovs_media::KEEP_FILTERS`]: a source that changes
/// part-way must not start the other layers over. ([`Graph::inputs`] itself is the frozen contract with the studio.)
pub fn input_args(inputs: &[Vec<String>]) -> Vec<OsString> {
    inputs
        .iter()
        .flat_map(|input| {
            ovs_media::KEEP_FILTERS
                .into_iter()
                .chain(input.iter().map(String::as_str))
                .map(OsString::from)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphError {
    #[error("no rendered scene file for {item} ({scene})")]
    MissingSceneFile { item: String, scene: String },
    #[error("no reversed intermediate for {item}{what}")]
    MissingSpeedFile { item: String, what: &'static str },
    #[error("no speed sound for {item}")]
    MissingSpeedSound { item: String },
    #[error("no effect span for {item}")]
    MissingEffectFile { item: String },
    #[error("no LUT file for {item} ({lut})")]
    MissingLut { item: String, lut: String },
    #[error("no drawn caption for {item}")]
    MissingCaptionFile { item: String },
}

pub use ovs_media::escape_filter_text;

/// A file read through a clip's time map: file frames `first..first + span` (and two more, as any clip reads), file
/// frame `first + k` going to output frame `pts[k]` ([`frame_pts`]).
struct Mapped {
    file: String,
    first: i64,
    span: i64,
    pts: Vec<i64>,
    /// How many frames early it is read.
    lead: i64,
}

impl Mapped {
    /// `files[t]`: the file frame output frame `t` shows (never decreasing; at least one).
    fn new(file: &str, files: &[i64], lead: i64) -> Mapped {
        let first = files[0];
        Mapped {
            file: file.to_string(),
            first,
            span: files[files.len() - 1] - first + 1,
            pts: frame_pts(files, first),
            lead,
        }
    }

    /// Its file frames on the grid from the file's start ([`grid_read_held`]), and two more.
    fn grid(&self, fps: f64) -> GridRead {
        grid_read_held(self.first, self.span + 2, fps, self.lead)
    }

    fn input(&self, fps: f64) -> Vec<String> {
        let g = self.grid(fps);
        ["-ss", &g.ss, "-t", &g.t, "-i", &self.file]
            .map(String::from)
            .to_vec()
    }

    /// The file frames on the frame grid from the file's start, from frame `first` (the last one again where the file has
    /// no more, so it is held until the next output frame), each given its output frame by `setpts` named `name` through
    /// `sendcmd` (a command where the output frame changes, half a frame before the file frame it is for), and `fps`
    /// repeating frames for slow motion and keeping the later of two on one output frame. Rust works out every number;
    /// `sendcmd` sits straight before its `setpts`, so no sync point lets a command run ahead of its frame.
    fn filters(&self, name: &str, fps_s: &str, fps: f64) -> Vec<String> {
        let commands: Vec<String> = (1..self.pts.len())
            .filter(|&k| self.pts[k] != self.pts[k - 1])
            .map(|k| {
                format!(
                    "{} [enter] {name} expr {}/({fps_s}*TB)",
                    sec((k as f64 - 0.5) / fps),
                    self.pts[k]
                )
            })
            .collect();
        let mut f = self.grid(fps).filters;
        f.push("setpts=PTS-STARTPTS".into());
        if !commands.is_empty() {
            f.push(format!(
                "sendcmd=c={}",
                escape_filter_text(&commands.join(";"))
            ));
        }
        f.push(format!("{name}=expr={}/({fps_s}*TB)", self.pts[0]));
        f.push(format!("fps={fps_s}"));
        f
    }
}

/// The overlay of the layer drawn onto picture `vi` goes straight onto it only when that is the black base (it never
/// lags; see the overlay below) and the layer does not blend: then it is yuv420p and positions are drawn on even
/// pixels.
fn goes_direct(vi: usize, l: &Layer) -> bool {
    vi == 0
        && l.cut.is_none()
        && matches!(l.transform.blend, None | Some(ovs_project::Blend::Normal))
}

/// A layer's transform as plain numbers (the first key of a keyed one).
struct PlainTransform {
    x: f64,
    y: f64,
    scale: f64,
    rotation: f64,
    opacity: f64,
}

impl PlainTransform {
    fn of(t: &ovs_project::Transform) -> Self {
        PlainTransform {
            x: t.x.value(),
            y: t.y.value(),
            scale: t.scale.value(),
            rotation: t.rotation.value(),
            opacity: t.opacity.value(),
        }
    }
}

/// `(Math.round(n * 1e6) / 1e6).toString()`
pub(crate) fn sec(n: f64) -> String {
    js_num(js_round(n * 1e6) / 1e6)
}

fn even(n: f64) -> f64 {
    js_round(n).max(2.0)
}

/// The systems' own fonts with Korean and Latin letters: Windows', a Mac's.
const FONTS: [&str; 2] = [
    "C:/Windows/Fonts/malgun.ttf",
    "/System/Library/Fonts/AppleSDGothicNeo.ttc",
];

/// The font file for letters without a look: `OVS_FONT`, else the first of the systems' own that is there.
pub fn default_font() -> String {
    match std::env::var("OVS_FONT") {
        Ok(f) if !f.is_empty() => f,
        _ => first_there(&FONTS, |f| std::path::Path::new(f).is_file()).to_string(),
    }
}

/// The first of `files` that is there; the first of all when none is, so that what fails names it.
fn first_there<'a>(files: &[&'a str], there: impl Fn(&str) -> bool) -> &'a str {
    let found = files.iter().copied().find(|f| there(f));
    found.unwrap_or(files[0])
}

struct Clipped<'a> {
    l: &'a Layer,
    start: i64,
    end: i64,
    cut: f64,
}

/// One blur layer: the crop and its effect, and the overlay that puts it back.
struct BlurPart {
    crop: String,
    place: String,
}

/// Puts the blurs in a row on `[v{vi}]`, every crop taken from one split of it. A split per blur would nest each
/// blur in the one before, and ffmpeg's frame requests double at every level: 31 name blurs over a 56-frame clip
/// ran over two minutes, from one split a second and a half. Each blur crops the picture without the blurs before
/// it in the row; where two overlap, the upper one shows.
fn flush_blurs(blurs: &mut Vec<BlurPart>, parts: &mut Vec<String>, vi: &mut usize) {
    let s = *vi;
    match blurs.len() {
        0 => return,
        1 => {
            let BlurPart { crop, place } = &blurs[0];
            parts.push(format!(
                "[v{s}]split[bm{s}][bs{s}];[bs{s}]{crop}[bb{s}];[bm{s}][bb{s}]{place}[v{}]",
                s + 1
            ));
        }
        n => {
            let outs: String = (0..n).map(|k| format!("[bs{s}_{k}]")).collect();
            parts.push(format!("[v{s}]split={}[bm{s}]{outs}", n + 1));
            for (k, BlurPart { crop, place }) in blurs.iter().enumerate() {
                let main = if k == 0 {
                    format!("bm{s}")
                } else {
                    format!("v{}", s + k)
                };
                parts.push(format!(
                    "[bs{s}_{k}]{crop}[bb{s}_{k}];[{main}][bb{s}_{k}]{place}[v{}]",
                    s + k + 1
                ));
            }
        }
    }
    *vi += blurs.len();
    blurs.clear();
}

/// The steps that turn a mask picture into alpha: gray, inverted, grown or shrunk (one pixel per step) and
/// feathered. The render and the preview's masked proxy use the same steps.
pub fn mask_filters(invert: bool, feather: f64, grow: f64) -> Vec<String> {
    let mut mc: Vec<String> = vec!["format=gray".into()];
    if invert {
        mc.push("negate".into());
    }
    let n = js_round(grow.abs()) as usize;
    let morph = if grow > 0.0 { "dilation" } else { "erosion" };
    mc.extend(std::iter::repeat_n(morph.to_string(), n));
    if feather > 0.0 {
        mc.push(format!("gblur=sigma={}", sec(feather / 2.0)));
    }
    mc
}

/// A sound layer's gain. A volume that does not change over the layer's part of the chunk keeps today's
/// `volume=<dB>dB` (nothing at 0 dB). One that changes is cut into blocks of 10 ms (`asetnsamples`); each block gets
/// the gain `values_at` gives at the fractional frame of its first sample (Rust works out the eases; ffmpeg evaluates
/// nothing), and `asendcmd` sends it to `volume@g{idx}` when it differs from the block before. Steps of 10 ms, not of
/// a video frame, so a fade has none a listener can hear. The three filters sit in a row after the layer's timestamps
/// start at 0: nothing between them waits on another input (a mix's input queue would let the commands run ahead of
/// the samples they are for). `first` is the timeline frame of the layer's first sample, `frames` its length here.
fn volume_filters(
    l: &Layer,
    idx: usize,
    first: i64,
    frames: i64,
    fps: f64,
    sr: f64,
    ducking: &crate::duck::Ducking,
) -> Vec<String> {
    let plain = |db: f64| {
        if db == 0.0 {
            vec![]
        } else {
            vec![format!("volume={}dB", sec(db))]
        }
    };
    let ducks: Vec<(&[(f64, f64)], i64)> = l
        .ducks
        .iter()
        .filter_map(|d| {
            let points = ducking.get(&d.sequence)?.get(&d.track)?;
            Some((points.as_slice(), d.shift))
        })
        .collect();
    let stepped_back = |frame: f64| -> f64 {
        ducks
            .iter()
            .map(|(p, shift)| duck_db(p, frame - *shift as f64))
            .sum()
    };
    if !l.volume_db.is_keyed() && ducks.is_empty() && l.ramps.is_empty() {
        return plain(l.volume_db.value());
    }
    let n = js_round(sr / 100.0).max(1.0);
    let blocks = (frames as f64 / fps * sr / n).ceil().max(1.0) as usize;
    let gains: Vec<String> = (0..blocks)
        .map(|b| {
            let frame = first as f64 + b as f64 * n / sr * fps;
            let db = values_at(l, frame).volume_db + stepped_back(frame);
            // A fade's or a crossfade's gain on top (1 without one).
            sec(10f64.powf(db / 20.0) * ramp_gain(&l.ramps, frame))
        })
        .collect();
    let commands: Vec<String> = (1..blocks)
        .filter(|&b| gains[b] != gains[b - 1])
        .map(|b| {
            // Half a block before the block's first sample, so a time rounded to six places never misses it.
            let at = (b as f64 - 0.5) * n / sr;
            format!("{} [enter] volume@g{idx} volume {}", sec(at), gains[b])
        })
        .collect();
    if commands.is_empty() {
        return if l.ramps.is_empty() {
            plain(values_at(l, first as f64).volume_db + stepped_back(first as f64))
        } else {
            vec![format!("volume={}", gains[0])]
        };
    }
    vec![
        format!("asetnsamples=n={}:p=0", js_num(n)),
        format!("asendcmd=c={}", escape_filter_text(&commands.join(";"))),
        format!("volume@g{idx}=volume={}:eval=frame", gains[0]),
    ]
}

/// A video layer's picture as the graph decodes it: its input (and its mask's), read through its time map (a reversed
/// clip from its reversed intermediate), on the output's frame grid from output frame `start` (`setpts`), as RGBA with
/// the mask as its alpha. [`build_graph`] places it; a page effect's pump (`crate::effects::pump`) decodes the same
/// part, so an effect sees exactly the frames a plain render shows (Open-VFX-Studio-dev plans/2026-12-18-effect-pages,
/// "Decoding = the graph's own source part").
///
/// It holds none of the layer's own commands: the `sendcmd` of keyed values belongs to the layer's chain, and the
/// caller puts it in ([`SourcePart::chain`] says where), so the pump's text has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourcePart {
    /// The input argument groups: the picture's (input `idx`), then the mask's (`idx + 1`) when it reads one.
    pub inputs: Vec<Vec<String>>,
    /// Whole filter-graph parts, in order: a masked layer's picture, its mask and their merge (none without a mask).
    pub filters: Vec<String>,
    /// The label the rest of the layer's chain reads: `{idx}:v`, or `am{idx}` after a mask.
    pub label: String,
    /// The filters still to run on `label`, the start of the layer's chain: without a mask, the frame grid and
    /// `setpts`, then `format=rgba` (the layer's `sendcmd` goes in before that last filter); after a mask none (its
    /// `sendcmd` comes first).
    pub chain: Vec<String>,
}

/// The [`SourcePart`] of video layer `l` (a file or scene layer) for output frames `start..end` (relative to
/// `o.range.start`, inside the layer), its inputs numbered from `idx`.
pub(crate) fn source_part(
    l: &Layer,
    o: &GraphOptions,
    idx: usize,
    start: i64,
    end: i64,
) -> Result<SourcePart, GraphError> {
    let (fps, range) = (o.fps, o.range);
    let fps_s = js_num(fps);
    let cut = (start + range.start - l.start) as f64 / fps;
    let dur = sec((end - start) as f64 / fps);
    let (file, in_sec, image, scene) = match &l.source {
        LayerSource::Scene { scene, in_sec, .. } => {
            let f = o
                .scene_files
                .get(&l.item_id)
                .or_else(|| o.scene_files.get(scene))
                .filter(|f| !f.is_empty());
            let Some(f) = f else {
                return Err(GraphError::MissingSceneFile {
                    item: l.item_id.clone(),
                    scene: scene.clone(),
                });
            };
            (f.clone(), in_sec + cut, false, true)
        }
        LayerSource::File {
            file,
            proxy,
            in_sec,
            asset_kind,
            ..
        } => {
            let f = match proxy {
                Some(p) if o.use_proxies && !p.is_empty() => p.clone(),
                _ => file.clone(),
            };
            (f, in_sec + cut, *asset_kind == AssetKind::Image, false)
        }
        LayerSource::Text { .. } | LayerSource::Blur { .. } | LayerSource::Beneath { .. } => {
            unreachable!("only a file or scene layer has a picture to decode")
        }
    };
    // A clip with speed: the source frame each of its frames here shows, through its time map (Clip speed, stage 2
    // plan in Open-VFX-Studio-dev, 2026-12-17-clip-speed). More than one frame reads the span they come from, each
    // file frame put on its output frame ([`Mapped`]); a reversed clip reads its reversed intermediate. One frame (a
    // frame preview) reads that source frame directly: no filters, no intermediate.
    let t0 = start + range.start - l.start;
    let shown: Option<Vec<i64>> = match (&l.source, l.time_map()) {
        (LayerSource::File { .. }, Some(tm)) if !image => Some(
            (t0..t0 + end - start)
                .map(|t| tm.shown_frame(t as f64))
                .map(|n| l.hold.map_or(n, |h| n.clamp(h.from, h.to - 1)))
                .collect(),
        ),
        // Past the end of its footage (a transition) its last picture stands still, before its beginning its first.
        _ => l.hold.filter(|_| !image).map(|h| {
            let first = js_round(in_sec * fps) as i64;
            (first..first + end - start)
                .map(|n| n.clamp(h.from, h.to - 1))
                .collect()
        }),
    };
    // A smooth clip has a picture of its own for every frame.
    let smooth = match (&l.speed, o.speed_files.get(&l.item_id)) {
        (Some(s), Some(f)) if !image => f.smooth.as_ref().map(|m| (m, s.cut + t0 - m.from)),
        _ => None,
    };
    // No source frame after the last picture: its sound goes on, and it stands still.
    let reading = match &l.source {
        LayerSource::File { file, .. } => o.readings.get(file),
        _ => None,
    };
    let last =
        (reading.and_then(|r| r.until)).map_or(i64::MAX, |end| ovs_media::last_frame(end, fps));
    // What OVS makes itself has every frame; only the user's own file can stand still, and then a read starts at the
    // picture that stands there.
    let stills = reading.and_then(|r| r.stills.as_ref());
    let own_lead = |first| stills.map_or(grid_lead(fps), |s| s.lead(first, fps));
    let reverse = l.time_map().is_some_and(|tm| tm.reverse());
    let files = if reverse && shown.as_ref().is_some_and(|s| s.len() > 1) {
        Some(
            o.speed_files
                .get(&l.item_id)
                .ok_or_else(|| GraphError::MissingSpeedFile {
                    item: l.item_id.clone(),
                    what: "",
                })?,
        )
    } else {
        None
    };
    let mapped = match (&shown, files) {
        _ if smooth.is_some() => None,
        (Some(s), Some(f)) => {
            let r = f
                .clip
                .as_ref()
                .ok_or_else(|| GraphError::MissingSpeedFile {
                    item: l.item_id.clone(),
                    what: "",
                })?;
            Some(Mapped::new(
                &r.file,
                &s.iter().map(|&n| r.end - 1 - n).collect::<Vec<_>>(),
                grid_lead(fps),
            ))
        }
        (Some(s), None) if s.len() > 1 => {
            let read: Vec<i64> = s.iter().map(|&n| n.min(last)).collect();
            Some(Mapped::new(&file, &read, own_lead(read[0])))
        }
        _ => None,
    };
    let (file, in_sec) = match (&mapped, &shown) {
        (Some(m), _) => (m.file.clone(), in_sec),
        (None, Some(s)) => (file, s[0] as f64 / fps),
        (None, None) => (file, in_sec),
    };
    let file = smooth.map_or(file, |(m, _)| m.file.clone());
    // A file read straight (no time map, not a scene movie, not a picture): on the frame grid from the file's start, so
    // a read from a chunk's start picks the source frames a read from the clip's in point does (`ovs_media::grid`).
    // Two frames past the window: a variable-frame-rate recording read for exactly the window's length can end a hair
    // before its last frame; `enable` cuts what is extra. Where the file has no more pictures, its last one is held.
    let straight = (mapped.is_none() && !image && !scene).then(|| {
        let (first, lead) = match smooth {
            Some((_, first)) => (first, grid_lead(fps)),
            None => {
                let first = (js_round(in_sec * fps) as i64).min(last);
                (first, own_lead(first))
            }
        };
        grid_read_held(first, end - start + 2, fps, lead)
    });
    let mut inputs: Vec<Vec<String>> = vec![];
    let mut args: Vec<String> = if o.alpha_files.contains(&file) {
        vec!["-c:v".into(), "libvpx-vp9".into()]
    } else {
        vec![]
    };
    args.extend(if image {
        ["-loop", "1", "-framerate", &fps_s, "-t", &dur, "-i", &file]
            .map(String::from)
            .to_vec()
    } else if let Some(m) = &mapped {
        m.input(fps)
    } else if let Some(g) = &straight {
        ["-ss", &g.ss, "-t", &g.t, "-i", &file]
            .map(String::from)
            .to_vec()
    } else {
        // A scene movie, rendered at the project's rate already.
        let read = sec((end - start + 2) as f64 / fps);
        ["-ss", &sec(in_sec), "-t", &read, "-i", &file]
            .map(String::from)
            .to_vec()
    });
    inputs.push(args);
    // Scene movies are rendered at the project fps already; the fps filter would also swallow a one-frame file (R37
    // single-frame path).
    let mut chain: Vec<String> = vec![];
    if let Some(m) = &mapped {
        chain.extend(m.filters(&format!("setpts@p{idx}"), &fps_s, fps));
    } else if let Some(g) = straight {
        chain.extend(g.filters);
    } else if image {
        chain.push(format!("fps={fps_s}"));
    }
    // In frames over (fps*TB): setpts truncates, and seconds rounded to six places put 4486/30 at 4485.99999 → 4485,
    // one frame early, so the layer ran out a frame before its window closed and that frame was black.
    let setpts = format!("setpts=PTS-STARTPTS+{start}/({fps_s}*TB)");
    chain.push(setpts.clone());
    // A smooth file is made of square pixels.
    if smooth.is_none() && reading.is_some_and(|r| r.oblong) {
        chain.push(ovs_media::SQUARE_PIXELS.into());
    }
    let read = match &l.source {
        LayerSource::File {
            file: own, proxy, ..
        } => match o.readings.get(own) {
            // It is written so.
            _ if smooth.is_some() => matrix::READ_AS_709,
            None => matrix::READ,
            Some(r) if files.is_some() => &r.reversed,
            Some(r) if o.use_proxies && proxy.as_ref().is_some_and(|p| !p.is_empty()) => &r.proxy,
            Some(r) => &r.own_file,
        },
        _ => matrix::READ,
    };
    chain.extend([read.into(), "format=rgba".into()]);
    let mut filters: Vec<String> = vec![];
    let Some(m) = &l.mask else {
        let part = SourcePart {
            inputs,
            filters,
            label: format!("{idx}:v"),
            chain,
        };
        return Ok(keyed_part(l, idx, part));
    };
    // A mask becomes the layer's alpha before it is scaled and placed (VFX spec).
    filters.push(format!("[{idx}:v]{}[s{idx}]", chain.join(",")));
    chain.clear();
    let mi = idx + inputs.len();
    let (dur_s, d) = ((end - start) as f64 / fps, &dur);
    if let Some(s) = shown
        .as_ref()
        .filter(|s| mapped.is_some() || smooth.is_some() && s.len() > 1)
    {
        // The mask through the same map: mask frame `n - from` for source frame `n` (a reversed clip's from its own
        // reversed intermediate), black where the mask does not reach. Source frames shown never go back, so the frames
        // the mask reaches are one run `ka..kb`.
        let stands = m.window(fps).reaches(last);
        let win = m.window(fps).held(last);
        let reaches = |n: i64| win.reaches(n);
        match s.iter().position(|&n| reaches(n)) {
            None => filters.push(format!(
                "color=c=black:s=16x16:r={fps_s}:d={d},format=gray,{setpts}[m{idx}]"
            )),
            Some(ka) => {
                let kb = ka + s[ka..].iter().take_while(|&&n| reaches(n)).count();
                let mm = match files {
                    Some(f) => {
                        let rm = f
                            .mask
                            .as_ref()
                            .ok_or_else(|| GraphError::MissingSpeedFile {
                                item: l.item_id.clone(),
                                what: " (mask)",
                            })?;
                        let js: Vec<i64> = s[ka..kb].iter().map(|&n| rm.end - 1 - n).collect();
                        Mapped::new(&rm.file, &js, grid_lead(fps))
                    }
                    None => {
                        let of = |n: i64| if stands { n.min(last) } else { n } - win.from;
                        let js: Vec<i64> = s[ka..kb].iter().map(|&n| of(n)).collect();
                        Mapped::new(&m.file, &js, grid_lead(fps))
                    }
                };
                inputs.push(mm.input(fps));
                let mut mc = mask_filters(m.invert, m.feather, m.grow);
                mc.extend(mm.filters(&format!("setpts@q{idx}"), &fps_s, fps));
                // Its frames, then black before and after them.
                mc.push(format!("trim=end_frame={}", kb - ka));
                mc.push(format!(
                    "tpad=start={ka}:stop_mode=add:stop_duration={d}:color=black"
                ));
                mc.push(format!("trim=duration={d}"));
                mc.push(setpts.clone());
                filters.push(format!("[{mi}:v]{}[m{idx}]", mc.join(",")));
            }
        }
    } else {
        // Where the last picture stands still, so does the mask's of it.
        let win = m.window(fps);
        let stands = !image
            && win.to.is_some()
            && win.reaches(last)
            && js_round(in_sec * fps) as i64 + end - start - 1 > last;
        // Source time of the first frame shown, against the mask's own start.
        let first = if stands {
            in_sec.min(last as f64 / fps)
        } else {
            in_sec
        };
        let off = first - m.from_sec;
        let mut pad = 0.0;
        // On the grid from the mask file's start, as the picture (a mask that starts later is read from its start).
        let grid = (!image && off >= 0.0).then(|| {
            let first = js_round(off * fps) as i64;
            if stands {
                grid_read_held(first, end - start, fps, grid_lead(fps))
            } else {
                grid_read(first, end - start, fps)
            }
        });
        let from_start = grid.is_none();
        inputs.push(if image {
            ["-loop", "1", "-framerate", &fps_s, "-t", d, "-i", &m.file]
                .map(String::from)
                .to_vec()
        } else if let Some(g) = &grid {
            ["-ss", &g.ss, "-t", &g.t, "-i", &m.file]
                .map(String::from)
                .to_vec()
        } else {
            pad = -off;
            ["-t", &sec((dur_s + off).max(1.0 / fps)), "-i", &m.file]
                .map(String::from)
                .to_vec()
        });
        let mut mc = mask_filters(m.invert, m.feather, m.grow);
        match grid {
            Some(g) => mc.extend(g.filters),
            None if !image => mc.push(format!("fps={fps_s}")),
            None => {}
        }
        mc.push("setpts=PTS-STARTPTS".into());
        if stands && from_start {
            mc.push(format!("tpad=stop_mode=clone:stop_duration={d}"));
        }
        // Outside the mask's range nothing is kept: black before and after it.
        mc.push(format!(
            "tpad=start_duration={}:stop_mode=add:stop_duration={d}:color=black",
            sec(pad)
        ));
        mc.push(format!("trim=duration={d}"));
        mc.push(setpts.clone());
        filters.push(format!("[{mi}:v]{}[m{idx}]", mc.join(",")));
    }
    filters.push(format!("[m{idx}][s{idx}]scale2ref[mr{idx}][sr{idx}]"));
    filters.push(format!("[mr{idx}]format=gray[mg{idx}]"));
    filters.push(format!("[sr{idx}][mg{idx}]alphamerge[am{idx}]"));
    let part = SourcePart {
        inputs,
        filters,
        label: format!("am{idx}"),
        chain,
    };
    Ok(keyed_part(l, idx, part))
}

/// `part` with the clip's chroma key taken out of its picture (as it was without one). Like a mask's, its alpha is
/// merged in, so the layer's commands come after it.
fn keyed_part(l: &Layer, idx: usize, mut part: SourcePart) -> SourcePart {
    let Some(c) = &l.chroma else { return part };
    if !part.chain.is_empty() {
        let chain = part.chain.join(",");
        part.filters
            .push(format!("[{}]{chain}[ki{idx}]", part.label));
        part.label = format!("ki{idx}");
        part.chain.clear();
    }
    let to = format!("ko{idx}");
    part.filters.extend(key_filters(c, idx, &part.label, &to));
    part.label = to;
    part
}

/// The key of one use of a clip with page effects in [`GraphOptions::effect_files`]: its item id and where the clip
/// starts in this use, as the layer itself tells (its key time, or its time map's cut, less its first frame: the same
/// for every layer of one use, whatever range cuts it, and different for two uses of the clip at other places, such
/// as a nested sequence's item used twice). The part of a clip that a transition page draws is a use of its own: its
/// chain has one page more.
pub fn effect_use(l: &Layer) -> String {
    let anchor = match (&l.speed, l.key_from) {
        (Some(m), _) => m.cut - l.start,
        (None, Some(k)) => k - l.start,
        (None, None) => -l.start,
    };
    let drawn = match l.cut.as_ref().filter(|c| c.is_page()) {
        Some(c) => format!("+{}:{:?}", c.start, c.side),
        None => String::new(),
    };
    format!("{}@{anchor}{drawn}", l.item_id)
}

/// The [`SourcePart`] of an adjustment clip: the picture so far, taken off `[v{vi}]` (which goes on as the next one). It
/// keeps its own frame times, those of the output. The whole chunk goes through the clip's filters and the overlay's
/// window takes its frames: cut to them (`trim`), the picture beneath would wait in memory for the first of them.
fn beneath_part(vi: &mut usize, parts: &mut Vec<String>, idx: usize) -> SourcePart {
    parts.push(format!("[v{vi}]split[v{}][b{idx}]", *vi + 1));
    *vi += 1;
    SourcePart {
        inputs: vec![],
        filters: vec![],
        label: format!("b{idx}"),
        chain: vec![matrix::READ.into(), "format=rgba".into()],
    }
}

/// The [`SourcePart`] of a layer with page effects: its cached span `f` (clip frames from `f.first`, at the project
/// size and the output fps, the effects, mask and time map applied), read from the clip frame the layer's part starts
/// on. No mask (the span has it): read on the grid from the span's start ([`grid_read`]), as every other file input (a
/// `utvideo` span is a `.mkv`, whose timestamps are whole milliseconds: frame 2 at 30 fps sits at 67 ms, after the
/// output's 66.667 ms, and the overlay would otherwise sync to it off the grid; frame 1 at 33 ms sits before a read
/// from 33.333 ms, which the lead keeps), then `setpts` onto the output's frames, then
/// RGBA.
fn effect_part(o: &GraphOptions, idx: usize, start: i64, end: i64, f: &EffectFile) -> SourcePart {
    let fps_s = js_num(o.fps);
    let at = start + o.range.start - f.clip_start - f.first;
    let g = grid_read_held(at, end - start + 2, o.fps, grid_lead(o.fps));
    let mut chain = g.filters;
    chain.extend([
        format!("setpts=PTS-STARTPTS+{start}/({fps_s}*TB)"),
        matrix::READ.into(),
        "format=rgba".into(),
    ]);
    SourcePart {
        inputs: vec![
            ["-ss", &g.ss, "-t", &g.t, "-i", &f.file]
                .map(String::from)
                .to_vec(),
        ],
        filters: vec![],
        label: format!("{idx}:v"),
        chain,
    }
}

pub fn build_graph(layers: &[Layer], o: &GraphOptions) -> Result<Graph, GraphError> {
    build_graph_on(layers, o, false)
}

/// [`build_graph`], on black, or with `clear` on a transparent background that stays transparent where nothing is
/// drawn (ProRes 4444 and GIF exports). A layer that blends (add, screen, multiply) changes the colours of what is
/// under it, never how transparent it is: over nothing it does not show.
pub fn build_graph_on(
    layers: &[Layer],
    o: &GraphOptions,
    clear: bool,
) -> Result<Graph, GraphError> {
    let (ground, picture) = if clear {
        ("black@0", "yuva420p")
    } else {
        ("black", "yuv420p")
    };
    let threads = matrix::overlay_threads(clear);
    let (w, h, fps, range) = (o.width, o.height, o.fps, o.range);
    let sr_n = o.sample_rate.unwrap_or(f64::from(SAMPLE_RATE));
    let sr = js_num(sr_n);
    let kx = w / o.project_width.unwrap_or(w);
    let len_sec = (range.end - range.start) as f64 / fps;
    let mut inputs: Vec<Vec<String>> = vec![];
    let mut parts: Vec<String> = vec![];
    let font = escape_filter_text(
        &o.font_file
            .clone()
            .unwrap_or_else(default_font)
            .replace('\\', "/"),
    );

    let mut sorted: Vec<&Layer> = layers.iter().collect();
    sorted.sort_by_key(|l| l.z);
    // Clip to range here as well so callers may pass unresolved layers.
    let clipped: Vec<Clipped> = sorted
        .into_iter()
        .map(|l| {
            let start = l.start.max(range.start);
            let end = l.end.min(range.end);
            Clipped {
                l,
                start: start - range.start,
                end: end - range.start,
                cut: (start - l.start) as f64 / fps,
            }
        })
        .filter(|c| c.end > c.start)
        .collect();

    let want_v = o.only != Some(Only::Audio);
    let want_a = o.only != Some(Only::Video);
    let fps_s = js_num(fps);
    if want_v {
        parts.push(format!(
            "color=c={ground}:s={}x{}:r={fps_s}:d={},format={picture},{}[v0]",
            js_num(w),
            js_num(h),
            sec(len_sec),
            matrix::TAG
        ));
    }
    let mut vi = 0usize;
    let mut masks: Vec<Arc<MaskFile>> = vec![];
    let mut audio: Vec<String> = vec![];
    // Blur layers in a row, waiting to go in together (`flush_blurs`).
    let mut blurs: Vec<BlurPart> = vec![];
    // The side of a transition that waits for the other (`transition::flush`).
    let mut sides: Vec<transition::Side> = vec![];
    let frame = transition::Frame {
        w,
        h,
        fps,
        first: range.start,
        seconds: len_sec,
        clear,
    };

    for Clipped { l, start, end, cut } in clipped {
        let start_f = start as f64;
        let dur = sec((end - start) as f64 / fps);
        // The window is in output frames (`n` counts the frames of the black base, which starts at 0 with the range):
        // seconds rounded to six places can land just after a frame's time (2381/30 → 79.366667) and drop it.
        let enable = format!("enable='between(n,{start},{})'", end - 1);
        // What lies above a transition waits for it.
        if l.kind != LayerKind::Audio
            && !sides.is_empty()
            && !transition::completes(&sides, l.cut.as_ref())
        {
            transition::flush(&mut sides, &frame, &mut parts, &mut vi);
        }
        // A caption or clip draws on the picture: the blurs below it go in first.
        if want_v && l.kind != LayerKind::Audio && l.kind != LayerKind::Blur {
            flush_blurs(&mut blurs, &mut parts, &mut vi);
        }

        if l.kind == LayerKind::Caption {
            if !want_v {
                continue;
            }
            let LayerSource::Text { text, words, .. } = &l.source else {
                continue;
            };
            let k = h / o.project_height.unwrap_or(h);
            // Moved to stand clear of the captions shown with it (`crate::caption_stack`).
            let shift = shift_of(l, kx.min(k));
            if let Some(key) = key_of(&l.source) {
                let drawn = o.caption_files.get(&key);
                let drawn = drawn.ok_or_else(|| GraphError::MissingCaptionFile {
                    item: l.item_id.clone(),
                })?;
                // Nothing but spaces: nothing to see.
                let Some(file) = &drawn.file else { continue };
                let (x, y) = (drawn.x, drawn.y + shift);
                if let (Some(sheet), Some(words)) = (&drawn.sheet, words) {
                    let at: Vec<i64> = words.iter().map(|w| w.at - range.start).collect();
                    for s in caption_sheet::shown(sheet, &at, start, end, &fps_s) {
                        let file = s.file.checked_sub(1).map_or(file, |i| &sheet.more[i]);
                        let idx = inputs.len();
                        inputs.push(vec!["-i".into(), file.clone()]);
                        parts.push(format!("[{idx}:v]format=rgba,{}[l{idx}]", s.filter));
                        parts.push(format!(
                            "[v{vi}][l{idx}]overlay=x={x}:y={y}:eof_action=repeat{threads}:enable='between(n,{},{})'[v{}]",
                            s.from,
                            s.to,
                            vi + 1
                        ));
                        vi += 1;
                    }
                    continue;
                }
                let idx = inputs.len();
                inputs.push(vec!["-i".into(), file.clone()]);
                // One picture, held for as long as the caption shows.
                parts.push(format!("[{idx}:v]format=rgba[l{idx}]"));
                parts.push(format!(
                    "[v{vi}][l{idx}]overlay=x={x}:y={y}:eof_action=repeat{threads}:{enable}[v{}]",
                    vi + 1
                ));
                vi += 1;
                continue;
            }
            let moved = match shift {
                0 => String::new(),
                s => format!("{s:+}"),
            };
            parts.push(format!(
                "[v{vi}]drawtext=fontfile={font}:text={}:expansion=none:fontsize={}:fontcolor=white:borderw={}:bordercolor=black:x='(w-text_w)/2':y='h-h*0.12-text_h{moved}':{enable}[v{}]",
                escape_filter_text(text),
                js_num(js_round(56.0 * k)),
                js_num(js_round(4.0 * k).max(1.0)),
                vi + 1
            ));
            vi += 1;
            continue;
        }

        if l.kind == LayerKind::Blur {
            let LayerSource::Blur {
                region,
                effect,
                strength,
            } = &l.source
            else {
                continue;
            };
            if !want_v {
                continue;
            }
            // The rectangle in output pixels, clipped to the frame, on even pixels (the picture is 4:2:0).
            let ky = h / o.project_height.unwrap_or(h);
            let (fw, fh) = (w - w % 2.0, h - h % 2.0);
            let span = |a: f64, len: f64, k: f64, max: f64| {
                let lo = js_round(a * k).clamp(0.0, max);
                let hi = js_round((a + len) * k).clamp(0.0, max);
                let lo = lo - lo % 2.0;
                let hi = (hi + hi % 2.0).min(max);
                (lo, hi - lo)
            };
            let (x0, cw) = span(region.x, region.w, kx, fw);
            let (y0, ch) = span(region.y, region.h, ky, fh);
            if cw < 2.0 || ch < 2.0 {
                continue;
            }
            // On a transparent background its colours only: a blurred edge would let what is under it show through.
            let colours = if clear { ":planes=7" } else { "" };
            let effect = match effect {
                ovs_project::BlurKind::Blur => {
                    format!(
                        "gblur=sigma={}:steps=6{colours}:{enable}",
                        sec(strength * kx)
                    )
                }
                ovs_project::BlurKind::Pixelate => {
                    let b = js_num(js_round(strength * kx).max(1.0));
                    format!("pixelize=width={b}:height={b}{colours}:{enable}")
                }
            };
            let (x0, y0) = (js_num(x0), js_num(y0));
            blurs.push(BlurPart {
                crop: format!(
                    "crop=w={}:h={}:x={x0}:y={y0},{effect}",
                    js_num(cw),
                    js_num(ch)
                ),
                place: format!("overlay=x={x0}:y={y0}:eof_action=pass{threads}:{enable}"),
            });
            continue;
        }

        if matches!(l.kind, LayerKind::Video | LayerKind::Adjustment) {
            if !want_v {
                continue;
            }
            if matches!(
                l.source,
                LayerSource::Text { .. } | LayerSource::Blur { .. }
            ) {
                continue;
            }
            let scene = matches!(l.source, LayerSource::Scene { .. });
            // An adjustment clip draws the picture so far over itself, changed; one that changes nothing draws nothing.
            let adjusts = l.kind == LayerKind::Adjustment;
            if adjusts && chain::is_plain(l) {
                continue;
            }
            let shaped = !l.shapes.is_empty();
            // It reads no file, so it takes its names from a number no input has.
            let idx = if adjusts {
                1_000_000 + vi
            } else {
                inputs.len()
            };
            // A clip with page effects: its cached span (Open-VFX-Studio-dev plans/2026-12-18-effect-pages, Task 10).
            let effect = if !l.made_first() {
                None
            } else {
                Some(o.effect_files.get(&effect_use(l)).ok_or_else(|| {
                    GraphError::MissingEffectFile {
                        item: l.item_id.clone(),
                    }
                })?)
            };
            // The layer's picture (and mask), decoded as a page effect's pump decodes it too; or that pump's span.
            let SourcePart {
                inputs: source_inputs,
                filters: source_filters,
                label: src_label,
                mut chain,
            } = match effect {
                _ if adjusts => beneath_part(&mut vi, &mut parts, idx),
                Some(f) => effect_part(o, idx, start, end, f),
                None => source_part(l, o, idx, start, end)?,
            };
            inputs.extend(source_inputs);
            // The legacy path's numbers (a layer with keys takes the full chain below).
            let t = PlainTransform::of(&l.transform);
            let lut = match l.color.as_ref().and_then(|c| c.lut.as_ref()) {
                Some(lut) if !scene => {
                    Some(o.lut_files.get(lut).ok_or_else(|| GraphError::MissingLut {
                        item: l.item_id.clone(),
                        lut: lut.clone(),
                    })?)
                }
                _ => None,
            };
            let pick = match l.color.as_ref().and_then(|c| c.pick.as_deref()) {
                Some(color) if !scene => {
                    let name = pick::table_name(color);
                    let table = o.lut_files.get(&name);
                    Some(table.ok_or_else(|| GraphError::MissingLut {
                        item: l.item_id.clone(),
                        lut: name,
                    })?)
                }
                _ => None,
            };
            // The full chain's values on each frame the layer shows in this chunk, what it needs over them, and the
            // per-frame commands for the values that change (none: the static chain).
            let full = (!chain::is_legacy(l)).then(|| {
                let per_frame: Vec<(i64, FrameValues)> = (start..end)
                    .map(|n| {
                        let mut v = values_at(l, (range.start + n) as f64);
                        if scene {
                            // A scene layer's chain has no colour filters or washes to reach.
                            without_look(&mut v);
                        }
                        if adjusts && shaped {
                            // Kept to a part of the picture, it changes the look there and moves nothing.
                            (v.x, v.y, v.scale) = (0.0, 0.0, 1.0);
                        }
                        if let Some(f) = effect {
                            // The crop is in % of the clip's picture, which sits fitted in the span's frame.
                            let frame =
                                (o.project_width.unwrap_or(w), o.project_height.unwrap_or(h));
                            let c = [v.crop_left, v.crop_right, v.crop_top, v.crop_bottom];
                            [v.crop_left, v.crop_right, v.crop_top, v.crop_bottom] =
                                chain::effect_crop(c, f.picture, frame);
                        }
                        (n, v)
                    })
                    .collect();
                let (lut, pick) = (lut.map(String::as_str), pick.map(String::as_str));
                let mut u = ChunkUse::of(per_frame.iter().map(|(_, v)| v), lut, pick);
                if let Some(c) = &l.cut {
                    // A zoom's largest size over all of it, so the chunks it lies in draw it alike.
                    let whole: Vec<FrameValues> =
                        (c.start..c.end).map(|n| values_at(l, n as f64)).collect();
                    u.ss = ChunkUse::of(&whole, None, None).ss;
                }
                if adjusts {
                    // Its picture has the output's size: drawn larger first it gains nothing, and the largest size of
                    // each chunk would draw its edges a pixel apart from one chunk to the next.
                    u.ss = 1.0;
                }
                let fit = chain::fit_box((w, h), u.ss);
                let direct = goes_direct(vi, l);
                let anim = chain::animate(
                    &per_frame,
                    idx,
                    fps,
                    (w, h),
                    u.rotates,
                    fit,
                    kx,
                    u.ss,
                    u.color,
                    &u.grade,
                    direct,
                );
                (per_frame, u, anim)
            });
            // The commands, timed in the chunk's output time (after setpts). sendcmd fires as a frame passes it, so it
            // sits where no sync point lies between it and its targets: a branch that runs ahead of one (a slow mask
            // into alphamerge) would send a frame's values before the frames before it are drawn.
            //
            // The overlay is the exception: it is a sync point itself. The layer's `fps` sends frames in bursts (a
            // 24 fps source in a 30 fps project repeats a frame in every four; a slowed clip repeats each frame at
            // once, and flushes all that is left when its file ends), and they queue at the overlay, which would
            // take the commands of frames still to come (measured: 7-13 of 60 frames a frame early at 24 -> 30 over
            // a slow lower layer, up to 37 frames on a 0.25x ramp). So the overlay's own commands go on its other
            // input, the black base or its canvas, which a generator makes one frame at a time as the overlay asks
            // for it ([`overlay_cmd`]); the commands of the filters in the layer's own chain stay in it.
            let overlay_name = format!("overlay@v{idx}");
            let cmd = |keep: &dyn Fn(&str) -> bool| {
                full.as_ref()
                    .map(|(_, _, anim)| anim.text_for(keep))
                    .filter(|t| !t.is_empty())
                    .map(|t| format!("sendcmd=c={}", escape_filter_text(&t)))
            };
            let behind = |t: &str| chain::after_masks(l, t, idx);
            let (sendcmd, late_cmd, overlay_cmd) = (
                cmd(&|t: &str| {
                    t != overlay_name
                        && !behind(t)
                        && !full.as_ref().is_some_and(|(_, u, _)| u.grade.sends(t, idx))
                }),
                cmd(&behind),
                cmd(&|t: &str| t == overlay_name),
            );
            // `,sendcmd=…` for the overlay's generated input, or nothing.
            let on_main = overlay_cmd.map_or(String::new(), |c| format!(",{c}"));
            parts.extend(source_filters);
            // The layer's own commands (none in the source part): before its picture turns RGBA, or after a mask's
            // alphamerge at the head of the layer's own chain (see [`SourcePart::chain`]).
            if let Some(s) = &sendcmd {
                let at = chain.len().saturating_sub(1);
                chain.insert(at, s.clone());
            }
            if let Some((per_frame, u, anim)) = &full {
                // The full chain, with the values of the layer's first frame in this chunk.
                let (mut more, fitted, p) =
                    chain::layer_filters(l, &per_frame[0].1, u, idx, (w, h), kx, scene, anim);
                if shaped {
                    let mut late = more.split_off(fitted);
                    if let Some(c) = late_cmd {
                        late.insert(0, c);
                    }
                    chain.extend(more);
                    parts.push(format!("[{src_label}]{}[sa{idx}]", chain.join(",")));
                    // The masks on the fit box, one picture a frame or one for all.
                    let (fw, fh) = chain::fit_box((w, h), u.ss);
                    let k = (
                        fw / o.project_width.unwrap_or(w),
                        fh / o.project_height.unwrap_or(h),
                    );
                    let drawn = (start..end)
                        .map(|n| shapes_at(l, (range.start + n) as f64))
                        .collect();
                    let mask = MaskFile::new(drawn, fw as usize, fh as usize, k);
                    let mi = inputs.len();
                    inputs.push(mask.input(&fps_s, &dur));
                    masks.push(Arc::new(mask));
                    parts.push(format!(
                        "[{mi}:v]format=gray,setpts=PTS-STARTPTS+{start}/({fps_s}*TB)[sm{idx}]"
                    ));
                    parts.push(format!(
                        "[sa{idx}]split[sb{idx}][sc{idx}];[sc{idx}]alphaextract[sd{idx}];[sd{idx}][sm{idx}]blend=all_mode=multiply[se{idx}]"
                    ));
                    parts.push(format!(
                        "[sb{idx}][se{idx}]alphamerge,{}[l{idx}]",
                        late.join(",")
                    ));
                } else {
                    chain.extend(more);
                    parts.push(format!("[{src_label}]{}[l{idx}]", chain.join(",")));
                }
                let moves = anim.moving.contains(&format!("overlay@v{idx}"));
                let direct = goes_direct(vi, l);
                // An adjusted picture that is moved or resized leaves the ground bare where it no longer reaches, as a
                // full-frame clip does; what it was drawn from must not show there. On a transparent ground it takes the
                // place of what it was drawn from even where it stays: laid over it, soft edges would grow denser.
                let moved = |v: &FrameValues| (v.x, v.y, v.scale) != (0.0, 0.0, 1.0);
                let whole = |v: &FrameValues| {
                    let crop = [v.crop_left, v.crop_right, v.crop_top, v.crop_bottom];
                    v.opacity >= 1.0 && crop == [0.0; 4] && !shaped
                };
                if adjusts
                    && (per_frame.iter().any(|(_, v)| moved(v))
                        || clear && per_frame.iter().all(|(_, v)| whole(v)))
                {
                    let bare = if clear { "black@0:replace=1" } else { "black" };
                    parts.push(format!(
                        "[v{vi}]drawbox=x=0:y=0:w=iw:h=ih:t=fill:color={bare}:{enable}[v{}]",
                        vi + 1
                    ));
                    vi += 1;
                }
                // A moving overlay takes positions as it draws them (as the commands send them).
                let (px, py, eval) = if moves {
                    (
                        chain::drawn(p.x, direct),
                        chain::drawn(p.y, direct),
                        ":eval=frame",
                    )
                } else {
                    (sec(p.x), sec(p.y), "")
                };
                // One side of a transition: alone on a picture of its own, for the frames it shows.
                if let Some(cut) = &l.cut {
                    let canvas = transition::canvas(&frame, start, end);
                    parts.push(format!("{canvas}{on_main}[c{idx}]"));
                    parts.push(format!(
                        "[c{idx}][l{idx}]overlay@v{idx}=x={px}:y={py}{eval}:format=rgb:eof_action=pass[p{idx}]"
                    ));
                    sides.push(transition::Side {
                        idx,
                        cut,
                        start,
                        end,
                        blend: l.transform.blend,
                    });
                    if sides.len() == 2 {
                        transition::flush(&mut sides, &frame, &mut parts, &mut vi);
                    }
                    continue;
                }
                let canvas_size =
                    format!("s={}x{}:r={fps_s}:d={}", js_num(w), js_num(h), sec(len_sec));
                let blend = match l.transform.blend {
                    Some(ovs_project::Blend::Add) => Some(("black", "addition")),
                    Some(ovs_project::Blend::Screen) => Some(("black", "screen")),
                    Some(ovs_project::Blend::Multiply) => Some(("white", "multiply")),
                    Some(ovs_project::Blend::Normal) | None => None,
                };
                match blend {
                    // Straight onto the picture: a still overlay, or a moving one onto the black base, which a
                    // generator makes and so never lags behind the layer.
                    None if !moves || direct => {
                        // Straight onto the black base, a generator: its commands ride on it.
                        let main = if on_main.is_empty() {
                            format!("v{vi}")
                        } else {
                            parts.push(format!("[v{vi}]{}[vc{idx}]", &on_main[1..]));
                            format!("vc{idx}")
                        };
                        parts.push(format!(
                            "[{main}][l{idx}]overlay@v{idx}=x={px}:y={py}{eval}:eof_action=pass{threads}:{enable}[v{}]",
                            vi + 1
                        ))
                    }
                    // A moving layer over other pictures is drawn onto a transparent canvas of its own, which then
                    // goes onto the picture at 0,0. The picture so far may lag behind the layer's branch (a lower
                    // clip decodes slower), and sendcmd fires as a frame passes it: an overlay waiting on that
                    // picture would take the commands of frames still to come. The canvas never lags. It costs a
                    // full-frame overlay (10 s of 1080p, keyed x: about 640 fps against 1070 straight on).
                    None => {
                        parts.push(format!(
                            "color=c=black@0:{canvas_size},format=rgba{on_main}[c{idx}]"
                        ));
                        parts.push(format!(
                            "[c{idx}][l{idx}]overlay@v{idx}=x={px}:y={py}{eval}:format=rgb:eof_action=pass:{enable}[p{idx}]"
                        ));
                        parts.push(format!(
                            "[v{vi}][p{idx}]overlay=x=0:y=0:eof_action=pass{threads}:{enable}[v{}]",
                            vi + 1
                        ));
                    }
                    // Drawn on a neutral canvas of its own (black adds nothing, white multiplies by one), which is
                    // then blended with the picture so far in full-range RGB.
                    Some((canvas, mode)) => {
                        parts.push(format!("color=c={canvas}:{canvas_size}{on_main}[k{idx}]"));
                        let (rgb, mode) = transition::blend_mode(mode, clear);
                        // Overlaid in planar RGB, so the layer's edges are not chroma-subsampled before the blend.
                        parts.push(format!(
                            "[k{idx}][l{idx}]overlay@v{idx}=x={px}:y={py}{eval}:eof_action=pass:format=gbrp:{enable},format={rgb}[kb{idx}]"
                        ));
                        parts.push(format!("[v{vi}]{},format={rgb}[vb{idx}]", matrix::READ));
                        parts.push(format!(
                            "[vb{idx}][kb{idx}]blend={mode}:{enable},{}[v{}]",
                            matrix::to_yuv(clear),
                            vi + 1
                        ));
                    }
                }
                vi += 1;
                continue;
            }
            chain.push(format!(
                "scale=w={}:h={}:force_original_aspect_ratio=decrease",
                js_num(even(w * t.scale)),
                js_num(even(h * t.scale))
            ));
            chain.push("setsar=1".into());
            if t.rotation != 0.0 {
                let rad = sec(t.rotation * std::f64::consts::PI / 180.0);
                chain.push(format!(
                    "rotate=a={rad}:c=none:ow=rotw({rad}):oh=roth({rad})"
                ));
            }
            if t.opacity < 1.0 {
                chain.push(format!("colorchannelmixer=aa={}", sec(t.opacity)));
            }
            parts.push(format!("[{src_label}]{}[l{idx}]", chain.join(",")));
            parts.push(format!(
                "[v{vi}][l{idx}]overlay=x='(main_w-overlay_w)/2+{}':y='(main_h-overlay_h)/2+{}':eof_action=pass{threads}:{enable}[v{}]",
                sec(t.x * kx),
                sec(t.y * kx),
                vi + 1
            ));
            vi += 1;
            continue;
        }

        // audio
        if !want_a {
            continue;
        }
        let LayerSource::File {
            file,
            in_sec,
            has_audio,
            asset_kind,
            ..
        } = &l.source
        else {
            continue;
        };
        if *asset_kind == AssetKind::Image || !has_audio {
            continue;
        }
        let idx = inputs.len();
        // A clip with speed (Clip speed, stage 2 plan in Open-VFX-Studio-dev, 2026-12-17-clip-speed) reads its part of
        // its clip's speed sound, made once through the whole map before the render's chunks (pitch kept, the same file
        // whatever the chunks), as a clip at speed 1. Stretching each chunk on its own does not join: `atempo` starts
        // every run afresh, and real sound clicked at every chunk boundary. A clip with a tone (`crate::tone`) is read
        // the same way: its file has the tone, and the time map if there is one.
        let (read_file, read_at, lead) = match (&l.speed, &l.tone) {
            (None, Some(_)) => {
                let s = o.speed_sounds.get(&l.item_id).ok_or_else(|| {
                    GraphError::MissingSpeedSound {
                        item: l.item_id.clone(),
                    }
                })?;
                (s.file.clone(), in_sec - s.cut as f64 / fps + cut, 0.0)
            }
            (Some(m), _) => {
                let s = o.speed_sounds.get(&l.item_id).ok_or_else(|| {
                    GraphError::MissingSpeedSound {
                        item: l.item_id.clone(),
                    }
                })?;
                // The layer's map is the clip's, cut this many frames further in.
                let into = m.cut.saturating_sub(s.cut) as f64 / fps;
                (s.file.clone(), into + cut, 0.0)
            }
            // The person's own file, which may be compressed: from a little earlier, or it starts with a hole at every
            // cut and every chunk border.
            (None, None) => {
                let at = in_sec + cut;
                (file.clone(), at, at.clamp(0.0, ovs_media::SOUND_LEAD))
            }
        };
        let (from, to) = (sec(lead), sec(lead + (end - start) as f64 / fps));
        let mut input = ovs_media::sound_from(read_at - lead);
        input.extend(["-t", &to, "-i", &read_file].map(String::from));
        inputs.push(input);
        let mut chain = vec![
            ovs_media::KEEP_PLACE.to_string(),
            format!("aformat=sample_fmts=fltp:sample_rates={sr}:channel_layouts=stereo"),
            format!("atrim=start={from}:end={to}"),
            "asetpts=PTS-STARTPTS".to_string(),
        ];
        chain.extend(volume_filters(
            l,
            idx,
            range.start + start,
            end - start,
            fps,
            sr_n,
            &o.ducking,
        ));
        chain.extend(super::sound::strip_filters(&l.mix));
        // To the sample, not the millisecond: a clip is read on in the next chunk exactly where this one ends (a delay
        // rounded to whole ms put it up to half a ms off here, so its sound jumped at the boundary, a click in a tone).
        let n = js_round(start_f / fps * sr_n);
        if n > 0.0 {
            chain.push(format!("adelay=delays={}S:all=1", js_num(n)));
        }
        parts.push(format!("[{idx}:a]{}[a{idx}]", chain.join(",")));
        audio.push(format!("[a{idx}]"));
    }

    if want_v {
        transition::flush(&mut sides, &frame, &mut parts, &mut vi);
        flush_blurs(&mut blurs, &mut parts, &mut vi);
        parts.push(format!(
            "[v{vi}]{},{}[vout]",
            matrix::to_yuv(clear),
            matrix::TAG
        ));
    }

    let done = |inputs, parts: Vec<String>| Graph {
        masks,
        inputs,
        filter: parts.join(";"),
        video_out: "[vout]".into(),
        audio_out: "[aout]".into(),
    };
    if !want_a {
        return Ok(done(inputs, parts));
    }
    let silence = format!("anullsrc=r={sr}:cl=stereo:d={}", sec(len_sec));
    if audio.is_empty() {
        parts.push(format!("{silence}[aout]"));
    } else {
        parts.push(format!("{silence}[a0s]"));
        parts.push(format!(
            "[a0s]{}amix=inputs={}:duration=first:normalize=0[aout]",
            audio.concat(),
            audio.len() + 1
        ));
    }
    Ok(done(inputs, parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_letters_come_from_a_font_that_is_there() {
        let f = default_font();
        assert!(std::path::Path::new(&f).is_file(), "{f}");
    }

    #[test]
    fn each_system_takes_its_own_font() {
        let on = |root: &'static str| first_there(&FONTS, move |f| f.starts_with(root));
        assert_eq!(on("C:/"), "C:/Windows/Fonts/malgun.ttf");
        assert_eq!(on("/System/"), "/System/Library/Fonts/AppleSDGothicNeo.ttc");
        assert_eq!(on("nowhere"), FONTS[0]);
    }
}
