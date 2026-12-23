//! One-frame preview render (port of `frame.ts`): resolve the 1-frame range, render scenes (cached), composite with
//! ffmpeg on proxies, return PNG bytes.
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use ovs_project::State;
use ovs_render::compose::graph::build_graph_on;
use ovs_render::{
    GraphOptions, LayerKind, LayerSource, Only, Range, SceneRenderReq, render_scene,
    resolve_timeline,
};
use serde_json::Value;

use crate::errors::{ApiError, ApiResult};
use ovs_render::js::js_round;

pub struct FrameReq {
    pub project_dir: PathBuf,
    pub state: Arc<State>,
    pub sequence_id: String,
    /// Frame on the sequence timeline.
    pub at: i64,
    /// Output width in pixels (height follows the project aspect). Default: project width, at most 1920.
    pub width: Option<i64>,
    pub scene_runtime: PathBuf,
    /// The effect rig the frame previews share (`ProjectService`'s).
    pub effect_rig: Arc<ovs_render::effects::FrameRig>,
}

fn even(n: f64) -> i64 {
    (2.0 * js_round(n / 2.0)).max(2.0) as i64
}

/// The size of a frame about `width` wide.
pub(crate) fn size_at(project: &ovs_project::Project, width: i64) -> (i64, i64) {
    let w = even(width as f64);
    let h = even(w as f64 * project.height as f64 / project.width as f64);
    (w, h)
}

/// The frame as a PNG.
pub async fn render_frame(o: FrameReq) -> ApiResult<Vec<u8>> {
    render_as(o, View::Quick, &["-c:v", "png", "-f", "image2"]).await
}

/// The frame as a PNG to keep: at the project's size and from the files themselves, as an export has it. With `clear`,
/// transparent where nothing is drawn.
pub async fn render_still(o: FrameReq, clear: bool) -> ApiResult<Vec<u8>> {
    render_as(o, View::Kept { clear }, &["-c:v", "png", "-f", "image2"]).await
}

/// What frames are made for: a look now (from the proxies, at most 3840 wide), the same as a video, or a file to keep.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Quick,
    Moving,
    Kept { clear: bool },
}

/// The frame's pixels.
pub async fn render_frame_rgb(o: FrameReq) -> ApiResult<Vec<[u8; 3]>> {
    let raw = render_as(
        o,
        View::Quick,
        &["-c:v", "rawvideo", "-pix_fmt", "rgb24", "-f", "rawvideo"],
    )
    .await?;
    Ok(raw.as_chunks::<3>().0.to_vec())
}

/// `frames` frames from `o.at` on, as a small WebM without sound: from the proxies, at most 30 frames a second. The file is
/// in the folder it comes with, and goes with it.
pub(crate) async fn render_loop(
    o: FrameReq,
    frames: i64,
) -> ApiResult<(ovs_media::TempDir, PathBuf)> {
    // Two threads: nobody waits for it.
    let code = "-c:v libvpx-vp9 -crf 34 -b:v 3M -deadline good -cpu-used 5 -row-mt 1 -threads 2 -g 60 -an -f webm";
    let code: Vec<&str> = code.split(' ').collect();
    Box::pin(draw(o, View::Moving, frames.max(1), &code)).await
}

/// The frame as ffmpeg writes it with these output options.
async fn render_as(o: FrameReq, view: View, output: &[&str]) -> ApiResult<Vec<u8>> {
    let (_scratch, out) = Box::pin(draw(o, view, 1, output)).await?;
    tokio::fs::read(&out)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// Draws `frames` frames from `o.at` on into a file of its own folder. Large: its callers box it, or it fills the stack of
/// a thread that is some calls deep.
async fn draw(
    mut o: FrameReq,
    view: View,
    frames: i64,
    output: &[&str],
) -> ApiResult<(ovs_media::TempDir, PathBuf)> {
    let quick = !matches!(view, View::Kept { .. });
    let clear = view == View::Kept { clear: true };
    o.state = o.state.shaped(&o.sequence_id);
    let project = &o.state.project;
    let fps = project.fps;
    if o.at < 0 {
        return Err(ApiError::invalid("at must be a frame number >= 0"));
    }
    let want = match view {
        View::Quick | View::Moving => o.width.unwrap_or(project.width.min(1920)).min(3840),
        View::Kept { .. } => project.width,
    };
    let (width, height) = size_at(project, want);
    let range = Range {
        start: o.at,
        end: o.at + frames,
    };
    let dir_str = o.project_dir.to_string_lossy().into_owned();
    let mut layers = resolve_timeline(&o.state, &o.sequence_id, range, &dir_str)
        .map_err(|e| ApiError::invalid(e.to_string()))?;
    layers.retain(|l| l.kind != LayerKind::Audio);

    // R37: each scene renders only the frames shown (single-frame path), laid out at the project size and scaled
    // to the output width, so a 640 px capture shows the same composition as a full-size render.
    let mut scene_files: HashMap<String, String> = HashMap::new();
    // From which frame of a scene to which its file goes: it may be shown twice (its sequence is there twice).
    let shown = |in_sec: f64, l: &(i64, i64)| {
        let from = js_round(in_sec * fps).max(0.0) as i64;
        (from, from + (l.1 - l.0).max(1))
    };
    let mut parts: HashMap<String, (i64, i64)> = HashMap::new();
    for l in &layers {
        if let LayerSource::Scene { in_sec, .. } = &l.source {
            let (a, b) = shown(*in_sec, &(l.start, l.end));
            let p = parts.entry(l.item_id.clone()).or_insert((a, b));
            *p = (p.0.min(a), p.1.max(b));
        }
    }
    for l in layers.iter_mut() {
        let LayerSource::Scene {
            scene,
            props,
            in_sec,
            duration_frames,
        } = &mut l.source
        else {
            continue;
        };
        let (from, to) = parts[&l.item_id];
        // The file starts at `from`.
        *in_sec = (js_round(*in_sec * fps).max(0.0) as i64 - from) as f64 / fps;
        if scene_files.contains_key(&l.item_id) {
            continue;
        }
        let duration = duration_frames.unwrap_or(0).max(to);
        let mut req = SceneRenderReq::new(
            &o.project_dir,
            scene.clone(),
            fps,
            project.width as u32,
            project.height as u32,
            duration as u32,
        );
        req.props = Value::Object(props.clone());
        (req.out_width, req.out_height) =
            ovs_render::scene::scene_draw_size(&l.transform, (width as u32, height as u32));
        req.start_frame = from as u32;
        req.frames = Some((to - from) as u32);
        req.runtime_js = Some(o.scene_runtime.clone());
        let r = render_scene(req).await?;
        scene_files.insert(l.item_id.clone(), r.out_file.to_string_lossy().into_owned());
    }

    // Clips with page effects show the frame their pages draw: from the effect cache, or drawn now through the
    // proxy the preview reads, in the rig frame previews share (stage 3, Open-VFX-Studio-dev
    // plans/2026-12-18-effect-pages, Task 10). A caller that goes away (the request dropped) cancels the drawing.
    let cancel = ovs_render::scene::CancellationToken::new();
    let _cancel_on_drop = cancel.clone().drop_guard();
    // The spans stay held in use (pruning leaves them alone) until the frame has been made.
    let (effect_files, _effects_held) = ovs_render::effects::frame_effect_files(
        &o.state,
        &o.sequence_id,
        &o.project_dir,
        &layers,
        quick,
        &cancel,
        &o.effect_rig,
    )
    .await?;

    let lut_files = {
        use ovs_render::compose::grade::{lut_files, luts_of};
        lut_files(luts_of(&layers), &o.project_dir).await?
    };
    // Something missing elsewhere in the timeline does not keep this frame from being seen.
    let sizes = ovs_render::CaptionSizes {
        width: project.width as u32,
        height: project.height as u32,
        out_width: width as u32,
        out_height: height as u32,
    };
    ovs_render::wrap_plain(&mut layers, sizes);
    let stack = ovs_render::CaptionStack::of(&o.state, &o.sequence_id, sizes).unwrap_or_default();
    let caption_files = ovs_render::draw_captions(
        layers.iter().chain(stack.needed(&layers)),
        &o.project_dir,
        sizes,
        &o.scene_runtime,
        &cancel,
    )
    .await?;

    let smooth = {
        let (state, of, dir) = (o.state.clone(), layers.clone(), o.project_dir.clone());
        tokio::task::spawn_blocking(move || ovs_render::smooth::files_of(&state, &of, &dir))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
    };
    stack.shifts(&caption_files).apply(&mut layers);
    let g = build_graph_on(
        &layers,
        &GraphOptions {
            fps,
            width: width as f64,
            height: height as f64,
            range,
            use_proxies: quick,
            scene_files,
            project_width: Some(project.width as f64),
            project_height: Some(project.height as f64),
            sample_rate: None,
            font_file: None,
            only: Some(Only::Video),
            alpha_files: ovs_render::compose::resolve::alpha_files(&o.state.project, &dir_str),
            speed_files: smooth,
            speed_sounds: Default::default(),
            effect_files,
            readings: ovs_render::compose::matrix::readings(&layers, quick).await?,
            ducking: Default::default(),
            lut_files,
            caption_files,
        },
        clear,
    )
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let ffmpeg = tokio::task::spawn_blocking(ovs_media::ffmpeg_path)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
    // Gone with everything in it, also when nobody waits for the frame any more.
    let scratch = ovs_media::cache_of(&o.project_dir).join("frames");
    let scratch = ovs_media::TempDir::new_in(&scratch, "frame")
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let script = scratch.path().join("graph.txt");
    let out = scratch.path().join("frame.png");
    let last = match view {
        // The picture is BT.709 already.
        View::Moving => {
            let rate = fps / (fps / 30.0).ceil().max(1.0);
            format!("fps={rate},format=yuv420p,{}", ovs_media::TAG_709)
        }
        _ => format!(
            "{},format={},{}",
            ovs_render::compose::matrix::READ,
            if clear { "rgba" } else { "rgb24" },
            ovs_media::UNLABELLED
        ),
    };
    let filter = format!("{};{}{last}[still]", g.filter, g.video_out);
    // Not flushed: scratch of one frame.
    tokio::fs::write(&script, filter.as_bytes())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    // The pictures of the drawn masks, gone again once the frame is made.
    let masks = g.masks.clone();
    let _masks =
        tokio::task::spawn_blocking(move || ovs_render::compose::shapes::write_all(&masks))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-v", "error"]
        .into_iter()
        .map(OsString::from)
        .collect();
    args.extend(ovs_render::compose::graph::input_args(&g.inputs));
    args.push("-/filter_complex".into());
    args.push(script.clone().into_os_string());
    args.extend(["-map", "[still]"].map(OsString::from));
    if view != View::Moving {
        args.extend(["-frames:v", "1"].map(OsString::from));
    }
    args.extend(output.iter().map(OsString::from));
    args.push(out.clone().into_os_string());
    ovs_media::run(&ffmpeg, &args, ovs_media::RunOpts::default()).await?;
    Ok((scratch, out))
}
