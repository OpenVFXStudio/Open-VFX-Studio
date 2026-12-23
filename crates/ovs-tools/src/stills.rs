//! A picture out of the video, and a clip that stands still (spec 2026-12-23-frames): the core makes them, `/api/frames/*`.
use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg_num, arg_str, fail, frames, json_result};
use crate::{ClientError, Core};
use rmcp::model::CallToolResult;

impl ToolSession {
    /// What both send: who asks, where, and in which run. And the frames in a second.
    async fn frame_body<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<Result<(Value, f64), CallToolResult>, ClientError> {
        let run = match self.pick_run(a) {
            Ok(r) => r,
            Err(m) => return Ok(Err(fail(m))),
        };
        let (fps, main) = self.fps_info(c).await?;
        let mut body = json!({
            "actor": self.actor(),
            "sequence": arg_str(a, "sequence").filter(|s| !s.is_empty()).unwrap_or(main),
            "at": frames(arg_num(a, "atSec").unwrap_or(0.0), fps),
        });
        if let Some(r) = run {
            body["runId"] = json!(r);
        }
        Ok(Ok((body, fps)))
    }

    pub(crate) async fn save_frame<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (body, _) = match self.frame_body(c, a).await? {
            Ok(b) => b,
            Err(r) => return Ok(r),
        };
        let r = c.request("POST", "/api/frames/save", Some(&body)).await?;
        Ok(json_result(&r))
    }

    /// `split_item` with `holdSec`.
    pub(crate) async fn hold_frame<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (mut body, fps) = match self.frame_body(c, a).await? {
            Ok(b) => b,
            Err(r) => return Ok(r),
        };
        let item = arg_str(a, "item").unwrap_or_default();
        let seq = body["sequence"].as_str().unwrap_or_default().to_string();
        body["expect"] = self.expected_version(c, &seq, &item).await?;
        body["item"] = json!(item);
        body["frames"] = json!(frames(arg_num(a, "holdSec").unwrap_or(2.0), fps).max(1));
        let mut r = match c.request("POST", "/api/frames/hold", Some(&body)).await {
            Ok(r) => r,
            Err(e) => {
                // Read afresh by the next edit, as after any edit that came too late.
                self.forget_items(&[item]);
                return Err(e);
            }
        };
        let touched = r["touched"].as_object().cloned().unwrap_or_default();
        self.note_versions(touched.into_iter());
        r["created"] = json!([r["item"], r["right"]]);
        Ok(json_result(&r))
    }
}
