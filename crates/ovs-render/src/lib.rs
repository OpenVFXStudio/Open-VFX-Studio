//! Render core: timeline resolve, FFmpeg filter-graph builder, export presets and preflight checks
//! (ports of `packages/project/src/resolve.ts`, `packages/render/src/{compose,preflight}`).
pub mod beats;
pub mod caption_plain;
pub mod caption_sheet;
pub mod caption_stack;
pub mod captions;
pub mod clean;
pub mod compose;
pub mod cut_edges;
pub mod duck;
pub mod effects;
pub mod js;
pub mod preflight;
pub mod render_timeline;
pub mod render_work;
pub mod scene;
pub mod smooth;
pub mod speech;
pub mod speed_media;
pub mod speed_sound;
mod stretch;
pub mod tone;

pub use caption_plain::wrap_plain;
pub use caption_stack::CaptionStack;
pub use captions::{CaptionFile, CaptionSizes, caption_key, draw_captions, key_of};
pub use scene::{RenderError, SceneRenderOutput, SceneRenderReq, render_scene};

pub use compose::formats::{Format, GIF_SHORT};
pub use compose::graph::{
    Graph, GraphError, GraphOptions, Only, build_graph, build_graph_on, default_font,
    escape_filter_text,
};
pub use compose::presets::{PRESETS, Preset, PresetError, Quality, preset, saved_as, sized};
pub use compose::resolve::{
    Layer, LayerKind, LayerSource, Range, ResolveError, join_path, resolve_timeline,
};
pub use compose::values::{FrameValues, NEUTRAL, Wash, values_at};
pub use js::{js_num, js_round};
pub use preflight::{
    PreflightError, PreflightResult, PreflightWarning, preflight, preflight_part, sequence_length,
};
pub use render_timeline::mix_sound;
pub use render_timeline::{
    ExportLoudness, Progress, RenderOutput, RenderStage, TimelineRenderReq, chunk_ranges,
    part_file, part_of, part_times, render_timeline, speed_media_in_use, unique_out_file,
};
