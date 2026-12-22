//! What a clip's one colour picks, for an agent to look at: the frame with that part of the clip as it is and the rest of
//! it dark and grey, as the Colour tab's Show does (`apps/studio/src/colour/live.ts` `withPicked`): the same grade, so
//! nothing of its own draws it.
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::Uri;
use ovs_project::{Color, Item, Keyed, State as Timeline};
use serde_json::json;

use crate::errors::{ApiError, ApiResult};
use crate::routes::Query;
use crate::server::AppState;

/// The colour block that shows what `c` picks; `None` when it is kept to no colour.
fn shown(c: &Color) -> Option<Color> {
    Some(Color {
        pick: Some(c.pick.clone()?),
        pick_range: c.pick_range.clone(),
        pick_edge: c.pick_edge.clone(),
        pick_invert: Some(c.pick_invert != Some(true)),
        saturation: Some(Keyed::Num(-1.0)),
        exposure: Some(Keyed::Num(-2.0)),
        ..Default::default()
    })
}

/// The project with `item` of sequence `seq` showing what it picks.
fn with_shown(s: &Timeline, seq: &str, item: &str) -> ApiResult<Timeline> {
    let mut q = s
        .sequences
        .get(seq)
        .ok_or_else(|| ApiError::not_found(format!("sequence {seq} not found")))?
        .clone();
    let color = q
        .tracks
        .iter_mut()
        .flat_map(|t| t.items.iter_mut())
        .find(|i| i.id() == item)
        .ok_or_else(|| ApiError::not_found(format!("item {item} not found")))
        .map(|i| match i {
            Item::Clip(c) => c.color.as_mut(),
            Item::Adjustment(a) => a.color.as_mut(),
            _ => None,
        })?;
    let Some((color, to)) = color.and_then(|c| shown(c).map(|to| (c, to))) else {
        return Err(ApiError::invalid(format!(
            "the colour of {item} is kept to no colour: give it a pick first"
        )));
    };
    *color = to;
    let rest = s.sequences.values().filter(|o| o.id != seq).cloned();
    Ok(Timeline::new(
        s.project.clone(),
        std::iter::once(q).chain(rest).collect(),
    ))
}

/// `GET /api/colour/picked?item=&sequence=&at=` → `{png}` (base64).
pub(super) async fn read(
    State(app): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<serde_json::Value>> {
    let q = Query::of(&uri);
    let seq = super::sequence(&app, q.opt_str("sequence")?)?;
    let item = q
        .opt_str("item")?
        .ok_or_else(|| ApiError::invalid("item is the clip whose picked colour is shown"))?;
    let at = q.int("at", 0, true)?.unwrap_or(0);
    let (dir, s) = app.svc.require()?;
    let state = Arc::new(with_shown(&s, &seq, &item)?);
    let png = app.svc.frame_png(dir, state, &seq, at).await?;
    Ok(Json(json!({
        "png": crate::vfx::base64(&png),
    })))
}
