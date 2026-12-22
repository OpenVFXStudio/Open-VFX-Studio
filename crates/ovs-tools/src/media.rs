//! The tools for exports and the media library (pro editor stage 6).
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg_num, arg_str, enc, fail, json_result};
use crate::{ClientError, Core};

/// The renders among the core's jobs that run or wait, in their order, as the queue shows them.
fn queue(jobs: &Value) -> Vec<Value> {
    let all = jobs["jobs"].as_array().or_else(|| jobs.as_array());
    let live = |j: &&Value| {
        j["kind"] == "render" && matches!(j["state"].as_str(), Some("queued" | "running"))
    };
    let mut list: Vec<&Value> = all.into_iter().flatten().filter(live).collect();
    // The running one first; the rest are in the order they start.
    list.sort_by_key(|j| j["state"] != "running");
    let mut waiting = 0;
    list.into_iter()
        .map(|j| {
            let mut v = json!({"job": j["id"], "render": j["label"], "state": j["state"]});
            if j["state"] == "running" {
                v["progress"] = j["progress"].clone();
                v["etaSec"] = j["etaSec"].clone();
            } else {
                v["place"] = json!(waiting);
                waiting += 1;
            }
            v
        })
        .collect()
}

impl ToolSession {
    pub(crate) async fn export_queue<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (job, action) = (arg_str(a, "job"), arg_str(a, "action"));
        match (&job, action.as_deref()) {
            (None, None) => {}
            (Some(id), Some(what)) => {
                let path = format!("/api/jobs/{}", enc(id));
                let j = c.request("GET", &path, None).await?;
                if j["kind"] != "render" {
                    return Ok(fail(format!(
                        "job {id} is not a render: export_queue() lists the renders"
                    )));
                }
                if what == "cancel" {
                    c.request("POST", &format!("{path}/cancel"), Some(&json!({})))
                        .await?;
                } else {
                    let Some(to) = arg_num(a, "to") else {
                        return Ok(fail(
                            "move needs `to`: its place among the renders that wait, 0 for the next",
                        ));
                    };
                    c.request(
                        "POST",
                        &format!("{path}/move"),
                        Some(&json!({"to": to as i64})),
                    )
                    .await?;
                }
            }
            _ => {
                return Ok(fail(
                    "give `job` and `action` together, or neither to see the queue",
                ));
            }
        }
        let jobs = c.request("GET", "/api/jobs", None).await?;
        let left = c.request("GET", "/api/recovery", None).await?;
        let mut out = json!({ "queue": queue(&jobs) });
        if let Some(cut) = left["renders"].as_array().filter(|r| !r.is_empty()) {
            out["interrupted"] = json!(cut);
        }
        Ok(json_result(&out))
    }
}
