//! `set_steady`, `track_object` and `reframe` for an agent: the same routes as the studio's Video tab.
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use crate::answers::short_job;
use crate::session::{ToolSession, changed, fail, json_result, refusal};
use crate::{ClientError, Core};

/// The core route and body: the tool's arguments, the agent as the actor, its run.
fn request(
    name: &str,
    a: &Map<String, Value>,
    actor: Value,
    run: Option<String>,
) -> (&'static str, Value) {
    let mut body = a.clone();
    body.remove("runId");
    let path = match name {
        "set_steady" => {
            if body.remove("remove") == Some(json!(true)) {
                body.insert("amount".into(), Value::Null);
            }
            "/api/track/steady"
        }
        "reframe" => "/api/track/reframe",
        _ => "/api/track/follow",
    };
    body.insert("actor".into(), actor);
    if let Some(r) = run {
        body.insert("runId".into(), json!(r));
    }
    (path, Value::Object(body))
}

impl ToolSession {
    pub(crate) async fn track_tool<C: Core>(
        &self,
        name: &str,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let run = match self.pick_run(a) {
            Ok(r) => r,
            Err(m) => return Ok(fail(m)),
        };
        if name == "track_object"
            && ["box", "point", "shape"]
                .iter()
                .all(|k| !a.contains_key(*k))
        {
            return Ok(fail(
                "Invalid: give box or point: what to follow, 0-1 of the frame (look with get_frame), or shape for a drawn mask.",
            ));
        }
        let (path, body) = request(name, a, self.actor(), run);
        match c.request("POST", path, Some(&body)).await {
            // Steadying a clip that was measured before is done at once.
            Ok(v) if v.get("touched").is_some() => {
                let mut out = changed(&v);
                out["steady"] = v["steady"].clone();
                Ok(json_result(&out))
            }
            Ok(mut v) if v["job"].is_object() => Ok(json_result(&short_job(v["job"].take()))),
            Ok(v) => Ok(json_result(&short_job(v))),
            Err(ClientError::Core(e)) if matches!(e.status, 400 | 404 | 409) => {
                Ok(fail(refusal(&e)))
            }
            Err(e) => Err(e),
        }
    }
}
