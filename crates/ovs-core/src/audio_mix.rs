//! `/api/audio/mix`: how loud the whole video is (EBU R128), the render's own mix measured without the picture
//! ([`ovs_render::mix_sound`]), and what the export will make of it.
//!
//! - `GET ?sequence=`: `{state: "ready", lufs, truePeak}` when the mix as it is now was measured (`lufs` null when nothing
//!   is heard), `{state: "making", job}` while it is, `{state: "none"}` when it is not.
//! - `POST {sequence?}`: the same answer, after starting the measurement when there is none.
//!
//! Every answer has `target`: the export's loudness, null for the mix's own.
use axum::extract::State;
use axum::http::Uri;
use axum::routing::get;
use axum::{Json, Router};
use ovs_render::mix_sound::{MixReq, measure_mix, mix_req};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobError, JobSpec};
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;

pub const KIND: &str = "loudness";

pub fn router() -> Router<AppState> {
    Router::new().route("/api/audio/mix", get(read).post(measure))
}

/// The mix of a sequence (default: the main one; None when it is empty) and the answer about it so far.
async fn ask(app: &AppState, sequence: Option<String>) -> ApiResult<(Option<MixReq>, Value)> {
    let (dir, state) = app.svc.require()?;
    let id = sequence.unwrap_or_else(|| state.project.main_sequence.clone());
    if !state.sequences.contains_key(&id) {
        return Err(ApiError::not_found(format!("sequence {id} not found")));
    }
    let target = state.project.settings.export_loudness();
    if ovs_render::sequence_length(&state, &id) < 1 {
        let silent = json!({"state": "ready", "lufs": null, "truePeak": -99.0, "target": target});
        return Ok((None, silent));
    }
    let req = mix_req(state, &id, &dir).await?;
    let mut a = match req.known().await {
        Some(m) => json!({"state": "ready", "lufs": m.lufs, "truePeak": m.true_peak}),
        None => {
            let label = label(&req);
            let job = (app.svc.jobs().list().into_iter())
                .find(|j| j.kind == KIND && j.label == label && j.state.is_live());
            match job {
                Some(j) => json!({"state": "making", "job": j.id}),
                None => json!({"state": "none"}),
            }
        }
    };
    a["target"] = json!(target);
    Ok((Some(req), a))
}

/// A job's label names the very mix it measures: one job per mix.
fn label(req: &MixReq) -> String {
    let name = req.file().file_stem().unwrap_or_default().to_string_lossy();
    format!("Loudness {}", name.chars().take(16).collect::<String>())
}

async fn read(State(app): State<AppState>, uri: Uri) -> ApiResult<Json<Value>> {
    let sequence = Query::of(&uri).opt_str("sequence")?;
    Ok(Json(ask(&app, sequence).await?.1))
}

async fn measure(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let sequence = Fields::of(&b)?.opt_str("sequence")?;
    let (req, mut a) = ask(&app, sequence).await?;
    if let Some(req) = req.filter(|_| a["state"] == "none") {
        let (job, _) = app.svc.jobs().add_unique(JobSpec::new(
            KIND,
            label(&req),
            false,
            move |ctx| async move {
                let cancel = ctx.cancel_token();
                let c = ctx.clone();
                let m = tokio::select! {
                    m = measure_mix(&req, move |f| c.progress(f)) => m.map_err(JobError::failed)?,
                    () = cancel.cancelled() => return Err(JobError::Cancelled),
                };
                Ok(json!(m))
            },
        ));
        a["state"] = json!("making");
        a["job"] = json!(job.id);
    }
    Ok(Json(a))
}
