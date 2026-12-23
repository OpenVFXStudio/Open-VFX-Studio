//! The tools for exports and the media library (pro editor stage 6).
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg, arg_num, arg_str, enc, fail, json_result};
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

/// The folder `want` names, by its id or its name (whatever the case).
fn folder<'a>(p: &'a Value, want: &str) -> Option<&'a Value> {
    let bins = p["bins"].as_array()?;
    let low = want.trim().to_lowercase();
    bins.iter().find(|b| b["id"] == want).or_else(|| {
        bins.iter()
            .find(|b| b["name"].as_str().is_some_and(|n| n.to_lowercase() == low))
    })
}

fn no_folder(p: &Value, want: &str) -> CallToolResult {
    let names: Vec<&str> = p["bins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["name"].as_str())
        .collect();
    fail(match names.is_empty() {
        true => format!("no folder {want}: the media library has none (move_to_folder makes one)"),
        false => format!(
            "no folder {want}: the media library has {}",
            names.join(", ")
        ),
    })
}

/// The most places one answer has: enough to choose from, and to say the words more exactly.
const SAID_MAX: usize = 50;

impl ToolSession {
    /// `list_assets(said)`: where words are said in the project's files, and the files nobody has listened to.
    async fn said<C: Core>(
        &self,
        c: &C,
        words: &str,
        within: Option<&Value>,
        p: &Value,
    ) -> Result<CallToolResult, ClientError> {
        let path = format!("/api/media/said?q={}&limit=500", enc(words));
        let r = c.request("GET", &path, None).await?;
        let here = |id: &Value| {
            within.is_none_or(|b| b["assets"].as_array().is_some_and(|m| m.contains(id)))
        };
        let list = |k: &str| r[k].as_array().cloned().unwrap_or_default();
        let mut found: Vec<Value> = list("found")
            .iter()
            .filter(|f| here(&f["asset"]))
            .map(|f| {
                let part = |k: &str| f[k].as_str().unwrap_or_default();
                json!({
                    "asset": f["asset"], "name": f["name"], "atSec": f["startSec"],
                    "text": format!("{}{}{}", part("before"), part("found"), part("after")),
                    "inSec": f["inSec"], "outSec": f["outSec"],
                })
            })
            .collect();
        let total = match within {
            None => r["total"].as_u64().unwrap_or(0) as usize,
            Some(_) => found.len(),
        };
        found.truncate(SAID_MAX);
        let mut out = json!({ "found": found, "total": total });
        let without: Vec<Value> = list("withoutWords").into_iter().filter(here).collect();
        if !without.is_empty() {
            let named = |id: &Value| {
                let path = p["assets"][id.as_str().unwrap_or_default()]["path"].as_str();
                let name = path.and_then(|x| x.rsplit(['/', '\\']).next());
                json!({ "id": id, "name": name })
            };
            out["withoutWords"] = without.iter().map(named).collect();
            out["note"] = json!(
                "The files in withoutWords were not searched: nobody has listened to them yet. \
                 generate({model: <a speech-to-text model that is installed>, inputs, wordsOf: \"file\"}) listens to one; then search again."
            );
        }
        Ok(json_result(&out))
    }

    pub(crate) async fn list_assets<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        p: &Value,
    ) -> Result<CallToolResult, ClientError> {
        if let Some(words) = arg_str(a, "said") {
            if arg_str(a, "show").is_some() {
                return Ok(fail("said goes alone or with folder: leave show out."));
            }
            let within = match arg_str(a, "folder") {
                None => None,
                Some(want) => match folder(p, &want) {
                    None => return Ok(no_folder(p, &want)),
                    some => some,
                },
            };
            return self.said(c, &words, within, p).await;
        }
        let mut assets: Vec<Value> = p["assets"]
            .as_object()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        if let Some(show) = arg_str(a, "show") {
            let at = c
                .request("POST", "/api/media/check", Some(&json!({})))
                .await?;
            let gone = |x: &Value| {
                at["missing"]
                    .as_array()
                    .is_some_and(|m| m.contains(&x["id"]))
            };
            let used = |x: &Value| {
                x["id"]
                    .as_str()
                    .is_some_and(|id| at["used"].get(id).is_some())
            };
            assets.retain(|x| if show == "missing" { gone(x) } else { !used(x) });
        }
        if let Some(want) = arg_str(a, "folder") {
            let Some(b) = folder(p, &want) else {
                return Ok(no_folder(p, &want));
            };
            assets.retain(|x| b["assets"].as_array().is_some_and(|m| m.contains(&x["id"])));
        }
        for x in &mut assets {
            let of = p["bins"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|b| b["assets"].as_array().is_some_and(|m| m.contains(&x["id"])));
            if let Some(b) = of {
                x["folder"] = b["name"].clone();
            }
        }
        Ok(json_result(&Value::Array(assets)))
    }

    pub(crate) async fn move_to_folder<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let p = self.project(c).await?;
        let ids: Vec<String> = arg(a, "assets")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if let Some(id) = ids.iter().find(|id| p["assets"].get(id.as_str()).is_none()) {
            return Ok(fail(format!("no asset {id}: list_assets has the ids")));
        }
        let mut op = json!({ "op": "editBins" });
        let bin = match arg_str(a, "folder") {
            None => Value::Null,
            Some(want) => match folder(&p, &want) {
                Some(b) => b["id"].clone(),
                None => {
                    let id = ovs_project::new_id("b");
                    op["bins"] = json!([{ "id": id, "name": want.trim() }]);
                    json!(id)
                }
            },
        };
        op["put"] = ids
            .iter()
            .map(|id| json!({ "asset": id, "bin": bin }))
            .collect();
        self.apply(c, a, vec![op]).await
    }

    pub(crate) async fn edit_folder<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let p = self.project(c).await?;
        let want = arg_str(a, "folder").unwrap_or_default();
        let Some(b) = folder(&p, &want) else {
            return Ok(no_folder(&p, &want));
        };
        let op = match (arg_str(a, "name"), arg(a, "remove") == true) {
            (Some(name), false) => {
                json!({ "op": "editBins", "bins": [{ "id": b["id"], "name": name.trim() }] })
            }
            (None, true) => json!({ "op": "editBins", "removed": [b["id"]] }),
            _ => return Ok(fail("give the new name, or remove: true")),
        };
        self.apply(c, a, vec![op]).await
    }

    /// `POST /api/media/<what>` with the arguments `keys`, in the agent's name and run.
    pub(crate) async fn media_request<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        what: &str,
        keys: &[&str],
    ) -> Result<CallToolResult, ClientError> {
        let run = match self.pick_run(a) {
            Ok(r) => r,
            Err(m) => return Ok(fail(m)),
        };
        let mut body = json!({ "actor": self.actor() });
        for k in keys.iter().filter(|k| a.contains_key(**k)) {
            body[*k] = arg(a, k);
        }
        if let Some(r) = run {
            body["runId"] = json!(r);
        }
        Ok(json_result(
            &c.request("POST", &format!("/api/media/{what}"), Some(&body))
                .await?,
        ))
    }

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
