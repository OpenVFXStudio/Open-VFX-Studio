//! The open project's size and frame rate (op `setProject`): what the core adds to the op before it is applied, and what
//! it makes again afterwards. What the change does to the timeline is `ovs_project::refit`.
use std::collections::BTreeMap;
use std::sync::Arc;

use futures::StreamExt;
use ovs_project::{AssetKind, Item, State, TrackKind};
use ovs_render::js::js_json_number;
use serde_json::{Value, json};

use crate::import::{refresh_stale_proxies, resolve};
use crate::service::ProjectService;

/// How many files are looked at together.
const AT_ONCE: usize = 8;

fn resizes(op: &Value) -> bool {
    let patch = &op["patch"];
    let sizes = match op["op"].as_str() {
        Some("setProject") => patch.get("width").or(patch.get("height")).is_some(),
        Some("setSequence") => patch.get("size").is_some(),
        _ => false,
    };
    sizes && op.get("pictures").is_none()
}

/// The videos whose picture is on a timeline.
fn shown(state: &State) -> BTreeMap<&str, &ovs_project::Asset> {
    state
        .sequences
        .values()
        .flat_map(|s| s.tracks.iter().filter(|t| t.kind == TrackKind::Video))
        .flat_map(|t| &t.items)
        .filter_map(|i| match i {
            Item::Clip(c) => state.project.assets.get_key_value(&c.asset),
            _ => None,
        })
        .filter(|(_, a)| {
            a.kind == AssetKind::Video
                && a.width.is_some()
                && a.height.is_some()
                && a.width != a.height
        })
        .map(|(id, a)| (id.as_str(), a))
        .collect()
}

/// `ops` with, in each change of the project's or a timeline's size, the size that videos stored on their side (phones),
/// or with pixels that are not square, are shown at:
/// their assets have the stored one. The op carries it, so the studio and a redo come to the same places. A file that
/// is not there counts as its asset says.
pub async fn with_pictures(svc: &ProjectService, ops: &[Value]) -> Vec<Value> {
    let mut ops = ops.to_vec();
    let Some((dir, state)) = svc.require().ok().filter(|_| ops.iter().any(resizes)) else {
        return ops;
    };
    let looks: Vec<_> = shown(&state)
        .into_iter()
        .map(|(id, a)| {
            let (id, file) = (id.to_string(), resolve(&dir, &a.path));
            let side = |v: Option<f64>| js_json_number(v.unwrap_or_default());
            let stored = (side(a.width), side(a.height));
            async move {
                let (w, h) = ovs_media::probe(&file).await.ok()?.shown()?;
                let shown = (side(Some(w.into())), side(Some(h.into())));
                (shown != stored).then(|| (id, json!([shown.0, shown.1])))
            }
        })
        .collect();
    let looked: Vec<Option<(String, Value)>> = futures::stream::iter(looks)
        .buffer_unordered(AT_ONCE)
        .collect()
        .await;
    let pictures: BTreeMap<String, Value> = looked.into_iter().flatten().collect();
    if !pictures.is_empty() {
        for op in ops.iter_mut().filter(|o| resizes(o)) {
            op["pictures"] = json!(pictures);
        }
    }
    ops
}

/// The open project's frame rate and height, which its previews are made at.
pub type Shape = (f64, i64);

pub fn shape(svc: &ProjectService) -> Option<Shape> {
    let (_, s) = svc.require().ok()?;
    Some((s.project.fps, s.project.height))
}

/// After an edit or an undo: when the project is not as it `was`, its previews are made again.
pub fn follow(svc: &Arc<ProjectService>, was: Option<Shape>) {
    let (Some(was), Some(now), Ok((dir, state))) = (was, shape(svc), svc.require()) else {
        return;
    };
    if was == now {
        return;
    }
    if was.0 != now.0 {
        // Masked previews are of a rate, and their names do not say which.
        crate::vfx::preview::prune(&dir.join("cache/masked"), 0);
        // A preview from before their rate was written down was made at the one the project had.
        let old = state.project.assets.values().filter(|a| a.proxy.is_some());
        for a in old.filter(|a| !a.meta.contains_key("proxyFps")) {
            svc.update_asset(&dir, &a.id, |a| {
                let mut meta = a.meta.clone();
                meta.insert("proxyFps".into(), json!(was.0));
                json!({ "meta": meta })
            });
        }
    }
    refresh_stale_proxies(svc);
}
