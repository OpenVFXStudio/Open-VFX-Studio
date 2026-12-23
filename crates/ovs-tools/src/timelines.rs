//! `edit_timelines`: the project's timelines, and which one is open (core: `timelines.rs`).
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg_str, fail, json_result};
use crate::{ClientError, Core};

impl ToolSession {
    /// Opening one, or making one, moves the call's run to it: what follows without a `sequence` goes there.
    pub(crate) async fn edit_timelines<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let action = arg_str(a, "action").unwrap_or_default();
        if action == "list" {
            return Ok(json_result(
                &c.request("GET", "/api/timelines", None).await?,
            ));
        }
        let run = match self.pick_run(a) {
            Ok(r) => r,
            Err(e) => return Ok(fail(e)),
        };
        let mut body = json!({ "do": action, "actor": self.actor() });
        for k in ["timeline", "name", "width", "height", "evenIfUsed"] {
            if let Some(v) = a.get(k) {
                body[k] = v.clone();
            }
        }
        if a.get("timeline").is_none() && action != "new" {
            body["timeline"] = json!(self.work_timeline(c, a).await?);
        }
        if let Some(run) = &run {
            body["runId"] = json!(run);
        }
        let r = c.request("POST", "/api/timelines", Some(&body)).await?;
        self.forget_timelines();
        if let (Some(run), Some(t)) = (run, r["timeline"].as_str())
            && matches!(action.as_str(), "new" | "duplicate" | "open")
        {
            self.works_on(&run, t);
        }
        Ok(json_result(&r))
    }
}
