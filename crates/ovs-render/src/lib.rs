//! Render core: timeline resolve, FFmpeg filter-graph builder, export presets and preflight checks
//! (ports of `packages/project/src/resolve.ts`, `packages/render/src/{compose,preflight}`).
pub mod captions;
pub mod compose;
pub mod effects;
pub mod js;
pub mod preflight;
pub mod render_timeline;
pub mod render_work;
pub mod scene;
pub mod speed_media;
pub mod speed_sound;

pub use scene::{RenderError, SceneRenderOutput, SceneRenderReq, render_scene};

pub use captions::{CaptionFile, CaptionSizes, caption_key, draw_captions};
pub use compose::graph::{Graph, GraphError, GraphOptions, Only, build_graph, escape_filter_text};
pub use compose::presets::{
    LoudnessMeasured, PRESETS, Preset, PresetError, Quality, loudness_args, preset, sized,
};
pub use compose::resolve::{
    Layer, LayerKind, LayerSource, Range, ResolveError, join_path, resolve_timeline,
};
pub use compose::values::{FrameValues, NEUTRAL, Wash, values_at};
pub use js::{js_num, js_round};
pub use preflight::{
    PreflightError, PreflightResult, PreflightWarning, preflight, preflight_part, sequence_length,
};
pub use render_timeline::{
    Progress, RenderOutput, RenderStage, TimelineRenderReq, chunk_ranges, parse_loudness,
    part_file, part_of, part_times, render_timeline, speed_media_in_use, unique_out_file,
};
