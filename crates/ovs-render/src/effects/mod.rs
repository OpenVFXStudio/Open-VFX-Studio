//! Effect pages in the render (stage 3): a clip's chain of effect pages runs in an OVS-made effect host page
//! (`packages/scene/src/effect-host.ts`) in the scene renderer's headless Chrome, which takes each frame as raw RGBA
//! over one loopback WebSocket and answers with the changed frame. Plan: Open-VFX-Studio-dev
//! plans/2026-12-18-effect-pages ("Calls made in this plan": Transport protocol, Errors, Workers; Task 7).
//!
//! - [`Transport`]: the pump's one listener on 127.0.0.1, bound before the browser is launched (its address is the
//!   only loopback address the scene proxy lets a page reach: `SceneBrowser::launch_with_allow`); one connection per
//!   one-use token, every other one refused.
//! - [`EffectWorker`]: one host page in that browser for one chain, in lock-step: a frame in, a frame (or an error
//!   naming the effect and the frame) out. Frames go through the scene proxy, never straight to loopback (Chrome's
//!   Local Network Access blocks that).
//! - `serve`: the host page and the effect pages with the effect runtime put first, under the scene origin.
//! - [`effect_span`] (`pump`): a span of a clip decoded as the graph decodes it, drawn through its chain by several
//!   workers, and kept in the effect cache (`cache`: one file per clip span, reused while a cached span holds the
//!   frames asked for; [`prune_effect_cache`]).
//! - [`FrameRig`] (`frame_rig`): the one rig the frame previews of a project share (idle timeout, a bound on
//!   frames drawn at once).
//! - `size`: the size a render draws pages at (the output's, when it is smaller than the project; [`effect_draw_size`]).
//! - `uses`: the uses of clips with page effects on a sequence, the spans a render or a frame preview asks for, and
//!   the use keys pruning keeps ([`effect_spans_in_use`]).
mod cache;
mod frame_rig;
mod pump;
mod recover;
mod serve;
mod size;
mod steady;
mod steady_proxy;
mod transport;
mod uses;
mod worker;

pub use cache::{
    EFFECT_CACHE_BYTES, EffectFile, EffectKey, Picked, SpanHold, covering, effect_key,
    effect_use_key, effects_dir, page_hash, prune_effect_cache, prune_effect_files, prune_plan,
    prune_remove, spans_held_in,
};
pub use frame_rig::{FRAME_RIG_CONCURRENT, FRAME_RIG_IDLE, FrameRig, FrameUse};
pub use pump::{
    EffectRig, EffectSpanReq, SpanProgress, effect_span, effect_span_key, picture_rect,
};
pub use serve::{EFFECT_HOST_URL, effect_page_url};
pub use size::{draw_scale, effect_draw_size, page_scales};
pub use steady::{steady_kept, steady_moves, steady_read, track_dir};
pub use steady_proxy::{SteadiedProxy, steadied_proxy};
pub use transport::{MAX_FRAME_BYTES, Socket, Transport};
pub(crate) use uses::{EffectUse, draw_size, effect_uses, span_req};
pub use uses::{effect_spans_in_use, frame_effect_files};
pub(crate) use worker::page_file;
pub use worker::{EffectWorker, default_effect_pages, effect_pages_for};

use ovs_project::effect_page::EffectHeader;
use serde_json::{Map, Value};

/// A clip's page effects that are on, in list order: each page's project path (`effects/glow.html`, or the folder
/// `effects/glow` whose `index.html` is the page) and its header.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectChain {
    pub pages: Vec<(String, EffectHeader)>,
}

/// One frame's values for the chain: `frame` timeline frames from the clip's first frame, `time = frame / fps`,
/// `source_frame` the clip's key time there, and each effect's props (settings at that time, defaults filled in), by
/// its place in the chain. `picture` is where the clip's own picture lies in the frame (`[x, y, width, height]` in its
/// pixels, [`picture_rect`]; `None`: the whole frame): pages get it as `ovs_picture` / `ovs.picture`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FrameMeta {
    pub frame: i64,
    pub time: f64,
    pub source_frame: f64,
    pub props: Vec<Map<String, Value>>,
    pub picture: Option<[u32; 4]>,
}
