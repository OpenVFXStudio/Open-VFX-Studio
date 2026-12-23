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
use crate::jobs::random_uuid;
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

/// What a frame is made for: a look now (from the proxies, at most 3840 wide), or a file to keep.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Quick,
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

/// The frame as ffmpeg writes it with these output options.
async fn render_as(mut o: FrameReq, view: View, output: &[&str]) -> ApiResult<Vec<u8>> {
    let quick = view == View::Quick;
    let clear = view == View::Kept { clear: true };
    o.state = o.state.shaped(&o.sequence_id);
    let project = &o.state.project;
    let fps = project.fps;
    if o.at < 0 {
        return Err(ApiError::invalid("at must be a frame number >= 0"));
    }
    let want = match view {
        View::Quick => o.width.unwrap_or(project.width.min(1920)).min(3840),
        View::Kept { .. } => project.width,
    };
    let (width, height) = size_at(project, want);
    let range = Range {
        start: o.at,
        end: o.at + 1,
    };
    let dir_str = o.project_dir.to_string_lossy().into_owned();
    let mut layers = resolve_timeline(&o.state, &o.sequence_id, range, &dir_str)
        .map_err(|e| ApiError::invalid(e.to_string()))?;
    layers.retain(|l| l.kind != LayerKind::Audio);

    // R37: each scene renders only the one frame shown (single-frame path), laid out at the project size and scaled
    // to the output width, so a 640 px capture shows the same composition as a full-size render.
    let mut scene_files: HashMap<String, String> = HashMap::new();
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
        let scene_frame = js_round(*in_sec * fps).max(0.0) as i64;
        let duration = duration_frames.unwrap_or(0).max(scene_frame + 1);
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
        req.start_frame = scene_frame as u32;
        req.frames = Some(1);
        req.runtime_js = Some(o.scene_runtime.clone());
        let r = render_scene(req).await?;
        scene_files.insert(l.item_id.clone(), r.out_file.to_string_lossy().into_owned());
        *in_sec = 0.0; // the file starts at that frame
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
    let dir = o.project_dir.join("cache").join("frames");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let id = random_uuid();
    let script = dir.join(format!("{id}.txt"));
    let out = dir.join(format!("{id}.png"));
    let result = async {
        let filter = format!(
            "{};{}{},format={},{}[still]",
            g.filter,
            g.video_out,
            ovs_render::compose::matrix::READ,
            if clear { "rgba" } else { "rgb24" },
            ovs_media::UNLABELLED
        );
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
        for a in ["-map", "[still]", "-frames:v", "1"].iter().chain(output) {
            args.push(a.into());
        }
        args.push(out.clone().into_os_string());
        ovs_media::run(&ffmpeg, &args, ovs_media::RunOpts::default()).await?;
        tokio::fs::read(&out)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))
    }
    .await;
    let _ = tokio::fs::remove_file(&script).await;
    let _ = tokio::fs::remove_file(&out).await;
    result
}
