//! A tool session against a fake core: what each call sends.
use std::sync::{Arc, Mutex};

use ovs_tools::{ClientError, Core, CoreError, ToolSession};
use serde_json::{Map, Value, json};

/// One request: method, path, body.
type Sent = (String, String, Option<Value>);

#[derive(Clone, Default)]
struct FakeCore {
    sent: Arc<Mutex<Vec<Sent>>>,
    version: Arc<Mutex<i64>>,
    /// Answer this path with this error.
    fail: Arc<Mutex<Option<(String, CoreError)>>>,
    /// `GET /api/techniques` answers this instead of [`techniques_list`].
    techniques: Arc<Mutex<Option<Value>>>,
    /// `GET /api/sequence/…` answers this when set.
    sequence: Arc<Mutex<Option<Value>>>,
    /// `GET /api/item/…` answers this item (its version set to the current one) when set.
    item: Arc<Mutex<Option<Value>>>,
    /// `GET /api/jobs/…` answers this job when set, and what starts a job answers it too.
    job: Arc<Mutex<Option<Value>>>,
    /// The failed jobs its answers name.
    failed: Arc<Mutex<Vec<String>>>,
}

impl FakeCore {
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }
    fn ops_bodies(&self) -> Vec<Value> {
        self.sent()
            .into_iter()
            .filter(|(_, p, _)| p == "/api/ops")
            .filter_map(|(_, _, b)| b)
            .collect()
    }
}

impl Core for FakeCore {
    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        self.sent
            .lock()
            .unwrap()
            .push((method.into(), path.into(), body.cloned()));
        if let Some((p, e)) = self.fail.lock().unwrap().clone()
            && p == path
        {
            return Err(ClientError::Core(e));
        }
        if path.starts_with("/api/sequence/")
            && let Some(s) = self.sequence.lock().unwrap().clone()
        {
            return Ok(s);
        }
        if let Some(j) = self.job.lock().unwrap().clone() {
            match path {
                "/api/chains" => return Ok(json!({"job": j, "runId": "r5"})),
                "/api/generate" | "/api/vfx/mask" => return Ok(j),
                p if p.starts_with("/api/jobs/") || p.ends_with("/install") => return Ok(j),
                _ => {}
            }
        }
        if let Some(r) = effects_route(method, path, body) {
            return r;
        }
        let mut v = self.version.lock().unwrap();
        if *v == 0 {
            *v = 4;
        }
        Ok(match path {
            "/api/project" => json!({"project": {"fps": 30, "mainSequence": "s1", "assets": {
                "a1": {"id": "a1", "kind": "image", "meta": {
                    "recipe": {"v": 1, "model": "z-image-turbo", "inputs": {"prompt": "a fox"}, "seed": 7},
                    "made": {"model": "z-image-turbo", "inputs": {"prompt": "a fox"}}}},
                "a2": {"id": "a2", "kind": "image", "meta": {"made": {"model": "old"}}},
                "a3": {"id": "a3", "kind": "image", "meta": {}},
                "au1": {"id": "au1", "kind": "audio", "meta": {}}
            }}}),
            "/api/recipes/again" => {
                let n = body.and_then(|b| b["count"].as_u64()).unwrap_or(1);
                let n = if body.is_some_and(|b| b["asset"] == "nojobs") {
                    0
                } else {
                    n
                };
                let jobs: Vec<Value> = (1..=n)
                    .map(|i| json!({"id": format!("g{i}"), "kind": "generate", "label": "x", "state": "queued", "progress": 0, "log": []}))
                    .collect();
                let mut out = json!({ "jobs": jobs });
                if body.is_some_and(|b| b["asset"] == "t1") {
                    // A technique's result: the pipeline card's notExact is per model, and the version is gone.
                    out["technique"] =
                        json!({"id": "depth-style", "version": 1, "note": "versionGone"});
                    if body.is_some_and(|b| b["allowNotExact"] == json!(true)) {
                        out["notExact"] = json!({"sdxl": {"unet": "q8"}});
                    }
                } else if body.is_some_and(|b| b["allowNotExact"] == json!(true)) {
                    out["notExact"] = json!({"transformer": "q8"});
                }
                out
            }
            "/api/pipelines/run" => json!({
                "id": "p1", "kind": "pipeline", "label": "Pipeline: Depth style", "state": "queued",
                "progress": 0, "log": []
            }),
            "/api/techniques" if method == "GET" => self
                .techniques
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(techniques_list),
            "/api/techniques" => json!({
                "id": "depth-style", "name": body.and_then(|b| b["name"].as_str()).unwrap_or(""), "version": 1,
                "code": "v1-pipeline.py", "inputs": [], "models": ["sdxl"], "addons": [], "at": 5,
                "versions": [1], "missing": [], "pin": null, "updateAvailable": false, "familyChanged": false
            }),
            p if p.starts_with("/api/techniques/depth-style/code") => json!({
                "id": "depth-style", "name": "Depth style", "version": 1, "file": "v1-pipeline.py",
                "code": "def pipeline(kit, inputs):\n    pass\n", "sha256": "ab"
            }),
            "/api/techniques/depth-style/run" => json!({
                "id": "p2", "kind": "pipeline", "label": "Technique: Depth style", "state": "queued",
                "progress": 0, "log": [],
                "technique": {"id": "depth-style", "version": 2, "pins": false, "note": "pinnedVersionGone",
                    "without": ["ink"], "notExact": {"sdxl": {"unet": "fp16"}}, "familyChanged": true}
            }),
            "/api/techniques/zoom/run" => json!({
                "id": "p3", "kind": "pipeline", "label": "Technique: Zoom", "state": "queued",
                "progress": 0, "log": [], "technique": {"id": "zoom", "version": 1, "pins": true, "note": "someNewNote"}
            }),
            "/api/techniques/depth-style/update" => json!({
                "id": "depth-style", "name": "Depth style", "version": 2, "code": "v2-pipeline.py",
                "inputs": [], "models": ["sdxl"], "addons": ["ink"], "versions": [1, 2],
                "missing": [{"id": "ink", "kind": "addon", "name": "Ink", "verified": true}],
                "pin": {"version": 2, "models": {"sdxl": {"familyVersion": "abc"}}},
                "updateAvailable": false, "familyChanged": false
            }),
            "/api/techniques/depth-style/rename" => json!({
                "id": "depth-style", "name": body.and_then(|b| b["name"].as_str()).unwrap_or(""), "version": 2,
                "code": "v2-pipeline.py", "inputs": [], "models": ["sdxl"], "addons": [], "versions": [1, 2],
                "missing": [], "pin": null, "updateAvailable": false, "familyChanged": false
            }),
            "/api/looks" if method == "GET" => json!([
                {"id": "neon", "name": "Neon", "version": 2, "model": "sdxl", "versions": [1, 2],
                 "addons": [{"id": "a-sdxl", "strength": 0.7}], "style": {"after": "neon glow"},
                 "references": [{"file": "ref-1.png", "kind": "reference", "addon": "a-ip"}],
                 "defaults": {"steps": 20}, "preview": "preview.png", "at": 5,
                 "pin": {"version": 1}, "updateAvailable": true, "familyChanged": false,
                 "pinned": {"id": "neon", "name": "Neon", "version": 1, "model": "sdxl",
                    "addons": [{"id": "a-sdxl", "strength": 0.4}, {"id": "a-cn", "strength": 0.8}],
                    "style": {"before": "ink"}, "references": [{"file": "v1-ref-1.png", "kind": "control", "addon": "a-cn"}],
                    "defaults": {"steps": 10}, "preview": "v1-preview.png", "at": 3}},
                {"id": "gone", "deleted": true, "pin": {"version": 1}, "updateAvailable": false, "familyChanged": false}
            ]),
            "/api/looks" => {
                json!({"id": "neon", "name": "Neon", "version": 1, "model": "sdxl", "versions": [1],
                "addons": [], "style": {}, "references": [], "defaults": {}, "at": 5})
            }
            "/api/looks/neon/rename" => {
                json!({"id": "neon", "name": body.and_then(|b| b["name"].as_str()).unwrap_or(""), "version": 2,
                "model": "sdxl", "versions": [1, 2], "pin": null, "updateAvailable": false, "familyChanged": false})
            }
            "/api/looks/neon/update" => {
                json!({"id": "neon", "name": "Neon", "version": 2, "model": "sdxl", "versions": [1, 2],
                "pin": {"version": 2}, "updateAvailable": false, "familyChanged": true})
            }
            "/api/generate" => {
                let mut j = json!({"id": "g1", "kind": "generate", "label": "x", "state": "queued", "progress": 0, "log": []});
                if let Some(look) = body.and_then(|b| b["look"].as_str()) {
                    j["look"] = json!({"id": look, "version": 2, "pins": true, "note": "pinned version gone",
                        "without": ["a-ink"], "notExact": {"transformer": "q8"}, "familyChanged": true,
                        "droppedDefaults": ["steps"], "notes": ["The look Neon sets steps."]});
                }
                j
            }
            "/api/smooth" => {
                json!({"id": "sm1", "kind": "smooth", "state": "queued", "progress": 0, "log": []})
            }
            "/api/runs" => json!({"id": "r9"}),
            "/api/chains" => {
                json!({"job": {"id": "j1", "kind": "chain", "state": "queued"}, "runId": "r5"})
            }
            "/api/render" => json!({"id": "j9", "kind": "render", "state": "queued"}),
            p if p.starts_with("/api/render/licences") => json!({
                "status": {"use": "nonCommercial", "credit": true},
                "items": [{"name": "Inked", "licence": "cc-by-nc-4.0", "label": {"use": "nonCommercial", "credit": true}, "why": "nc"}],
                "credits": ["Inked — cc-by-nc-4.0"]
            }),
            "/api/jobs" => json!({"jobs": [
                {"id": "p1", "kind": "proxy", "state": "running", "label": "x"},
                {"id": "r2", "kind": "render", "state": "queued", "label": "b.mp4", "progress": 0},
                {"id": "r1", "kind": "render", "state": "running", "label": "a.mp4", "progress": 0.5, "etaSec": 9},
                {"id": "r0", "kind": "render", "state": "done", "label": "old.mp4"}
            ]}),
            "/api/jobs/r2" => json!({"id": "r2", "kind": "render", "state": "queued"}),
            "/api/jobs/p1" => json!({"id": "p1", "kind": "proxy", "state": "running"}),
            "/api/recovery" => json!({"renders": []}),
            "/api/status" => json!({"freeInSec": 0}),
            "/api/comments" => json!({"comments": [], "stopped": {"by": "user", "at": 1}}),
            "/api/models" => json!({"gpu": {}, "models": [
                {"id": "hissy", "kind": "audio", "note": "Load the decoder in float32."},
                {"id": "clean", "kind": "audio"},
                {"id": "sdxl", "kind": "image", "addons": {"base": ["stabilityai/sdxl"], "lora": true, "controlnet": true, "ipadapter": false}}
            ]}),
            "/api/addons" => json!([
                {"id": "a-sdxl", "name": "Ink", "kind": "lora", "base": ["stabilityai/sdxl"], "installed": true, "label": {"use": "commercial"}},
                {"id": "a-flux", "name": "Gold", "kind": "lora", "base": ["black-forest-labs/flux"], "installed": true, "label": {"use": "commercial"}},
                {"id": "a-ip", "name": "Face", "kind": "ipadapter", "base": ["stabilityai/sdxl"], "installed": false, "label": {"use": "commercial"}},
                {"id": "hid", "kind": "lora", "adult": true, "hidden": true, "installed": true}
            ]),
            p if p.starts_with("/api/addons/hf?family=hf-down") => json!({
                "cards": [{"id": "hf--v--erified", "name": "v", "kind": "lora", "verified": true}],
                "hfFailed": true
            }),
            p if p.starts_with("/api/addons/hf") => json!({
                "cards": [{"id": "hf--a--b", "name": "b", "kind": "lora", "verified": false}],
                "hfFailed": false
            }),
            p if p.starts_with("/api/models/store") && p.contains("sort=newest") => {
                json!({"cards": [
                    {"id": "verified-old", "source": "verified", "verdict": {"status": "installable"},
                     "downloads": 900000, "createdAt": "2025-11-26T00:00:00.000Z"},
                    {"id": "hf--a--newest", "source": "huggingface", "verdict": {"status": "installable"},
                     "downloads": 120, "likes": 300, "createdAt": "2026-12-10T00:00:00.000Z"},
                    {"id": "hf--someone--reupload-today", "source": "huggingface", "verdict": {"status": "installable"},
                     "downloads": 0, "likes": 0, "createdAt": "2026-12-14T00:00:00.000Z"},
                    {"id": "hf--a--newer-too-big", "source": "huggingface", "verdict": {"status": "tooBig", "reasons": {}},
                     "downloads": 50, "likes": 40, "createdAt": "2026-12-12T00:00:00.000Z"},
                    {"id": "hf--a--mid", "source": "huggingface", "verdict": {"status": "installable"},
                     "sizeGb": 0.01, "download": {"gb": 2.9, "packagesGb": 2.89, "text": "2.9 GB"},
                     "downloads": 4000, "likes": 25, "createdAt": "2026-08-01T00:00:00.000Z"}
                ]})
            }
            p if p.starts_with("/api/models/store") && p.contains("clean-sound") => {
                let entry = |id: &str, status: &str, build: Value| {
                    json!({"id": id, "source": "verified", "verdict": {"status": status, "reasons": {}},
                        "collection": {"build": build}})
                };
                let run =
                    json!({"work": "10 s of speech", "card": "RTX 5090", "date": "2026-12-20"});
                json!({"list": {"leftOut": [{"id": "later"}]}, "cards": [
                    {"id": "hf--a--popular", "source": "huggingface", "downloads": 9000, "verdict": {"status": "installable", "reasons": {}}},
                    entry("ovs.cannot", "unsupportedHere", json!({"state": "does-not-run", "why": "It needs CUDA."})),
                    entry("ovs.untried", "installable", json!({"state": "not-tried"})),
                    entry("ovs.tried", "slow", json!({"state": "tried", "tried": run, "limits": "One voice.", "version": "4-bit", "versions": [
                        {"id": "int4", "vramGb": 28, "diskGb": 24, "fits": false, "tried": run},
                        {"id": "4-bit", "vramGb": 23, "diskGb": 20, "fits": true},
                        {"id": "2-bit", "vramGb": 15, "diskGb": 12, "fits": true, "limits": "Rare voices are less exact."},
                    ]})),
                ]})
            }
            p if p.starts_with("/api/models/store") && p.contains("capability=upscale-video") => {
                let of = |n: usize| {
                    let status = if n < 4 { "tooBig" } else { "installable" };
                    json!({"id": format!("ovs.m{n}"), "source": "verified", "capabilities": ["upscale-video"],
                        "verdict": {"status": status, "reasons": {}}})
                };
                json!({ "cards": (0..23).map(of).collect::<Vec<_>>() })
            }
            p if p.starts_with("/api/models/store") && p.contains("capability=upscale") => {
                json!({"cards": [], "capabilities": ["clean-sound", "upscale-video"]})
            }
            p if p.starts_with("/api/models/store") && !p.contains("capability") => {
                json!({"cards": [
                    {"id": "hissy", "source": "agent", "capabilities": ["music"], "verdict": {"status": "ready"}, "note": "Load the decoder in float32."},
                    {"id": "clean", "source": "agent", "capabilities": ["music"], "verdict": {"status": "ready"}},
                    {"id": "ovs.a", "source": "verified", "capabilities": ["clean-sound"], "verdict": {"status": "installable"}},
                    {"id": "ovs.b", "source": "verified", "capabilities": ["clean-sound"], "verdict": {"status": "unsupportedHere"}}
                ]})
            }
            p if p.starts_with("/api/models/store") => json!({"cards": [
                {"id": "hissy", "source": "agent", "verdict": {"status": "ready"}, "note": "Load the decoder in float32."},
                {"id": "clean", "source": "agent", "verdict": {"status": "ready"}}
            ]}),
            p if p.starts_with("/api/models/hf/inspect") => json!({
                "repo": "black-forest-labs/FLUX.1-dev", "connect": "ready", "why": null, "task": "image",
                "versions": [
                    {"id": "bf16", "label": "BF16", "precision": "bf16", "sizeGb": 34.0, "vramGb": 24.0,
                     "verdict": {"status": "tooBig"}},
                    {"id": "q4", "label": "GGUF Q4", "precision": "q4", "sizeGb": 17.0, "vramGb": 7.0,
                     "verdict": {"status": "installable"}}
                ],
                "best": "q4", "license": "other", "commercial": null, "gated": true
            }),
            p if p.starts_with("/api/item/") => {
                let mut it = self
                    .item
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or_else(|| json!({"id": "c1"}));
                it["version"] = json!(*v);
                json!({"item": it})
            }
            "/api/ops" => {
                *v += 1;
                // The core sends the applied ops back too (with whole items and the ids it made): agents get only
                // what changed and what was made.
                let ops: Vec<Value> = body
                    .and_then(|b| b["ops"].as_array().cloned())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut o| {
                        match o["op"].as_str() {
                            Some("addMarker") if o["marker"]["id"].is_null() => {
                                o["marker"]["id"] = json!("mNEW")
                            }
                            Some("addItem") if o["item"]["id"].is_null() => {
                                o["item"]["id"] = json!("iNEW")
                            }
                            Some("splitItem") if o["rightId"].is_null() => {
                                o["rightId"] = json!("iRIGHT")
                            }
                            _ => {}
                        }
                        o
                    })
                    .collect();
                json!({"touched": {"c1": *v}, "rev": 1, "entryId": "e1", "ops": ops})
            }
            "/api/controls/m1" => json!({
                "asset": "m1", "path": "generated/j1/control.png", "of": "ref", "kind": "pose", "detector": "dwpose",
                "detectorName": "DWPose", "settings": {}, "label": {"use": "nonCommercial", "credit": false},
                "licence": "apache-2.0", "from": {"item": "c1", "atSec": 2.5},
                "pose": {"width": 64, "height": 36, "people": [
                    {"body": pose_body(), "hands": [[[0.1, 0.1]], [[0.2, 0.2]]], "face": [[0.3, 0.3]]},
                    {"body": pose_body(), "hands": [[[0.7, 0.7]], [[0.8, 0.8]]]}
                ]}
            }),
            "/api/controls/e1" => json!({
                "asset": "e1", "path": "generated/j2/control.png", "of": "ref", "kind": "edges", "detector": null,
                "settings": {"low": 100, "high": 200}, "label": {"use": "commercial", "credit": false},
                "licence": "OVS", "from": {"asset": "ref"}
            }),
            p if p.starts_with("/api/controls/guides?model=sdxl") => json!({
                "family": "sdxl",
                "pose": {"addon": "cn-union", "name": "Union", "kind": "controlnet", "label": {"use": "commercial"}, "mode": "openpose"},
                "depth": {"addon": "cn-union", "name": "Union", "kind": "controlnet", "label": {"use": "commercial"}, "mode": "depth"},
                "edges": null, "softedge": null, "normal": null, "reference": null,
                "install": {"edges": {"id": "cn-canny", "name": "Canny"}}
            }),
            "/api/controls/pose" | "/api/controls/make" => json!({
                "id": "cj1", "kind": "control-pose", "label": "Pose edit: control.png", "state": "queued",
                "progress": 0, "etaSec": null, "error": null, "gpu": false, "createdAt": 1, "startedAt": null,
                "endedAt": null, "log": []
            }),
            _ => json!({}),
        })
    }
    async fn bytes(&self, _path: &str) -> Result<Vec<u8>, ClientError> {
        Ok(vec![])
    }
    async fn frame(
        &self,
        _s: Option<&str>,
        _at: i64,
        _w: Option<u32>,
    ) -> Result<Vec<u8>, ClientError> {
        Ok(vec![])
    }
    fn control_owner(&self) -> Option<String> {
        None
    }
    fn set_control_owner(&self, _owner: Option<String>) {}
    fn failed_jobs(&self) -> Vec<String> {
        self.failed.lock().unwrap().clone()
    }
}

/// The built-in vignette page (its header: amount 0..1 default 0.4, softness 0..1 default 0.5, color #000000).
const VIGNETTE: &str = include_str!("../../../playbooks/effects/vignette.html");

fn vignette_header() -> Value {
    header_of(VIGNETTE)
}

/// The built-in glitch page: its settings strength 0..1, blocks 2..64 and speed 0..30 share names with the built-in
/// looks' settings.
const GLITCH: &str = include_str!("../../../playbooks/effects/glitch.html");

fn header_of(page: &str) -> Value {
    serde_json::to_value(ovs_project::effect_page::parse_effect_header(page).unwrap()).unwrap()
}

/// The page a `use` value names in the fake: vignette or glitch, built-in or in the project.
fn page_of(u: &str) -> Option<(&'static str, &'static str)> {
    match u {
        "builtin:vignette" | "effects/vignette.html" => Some(("effects/vignette.html", VIGNETTE)),
        "builtin:glitch" | "effects/glitch.html" => Some(("effects/glitch.html", GLITCH)),
        _ => None,
    }
}

fn not_found(message: &str) -> Result<Value, ClientError> {
    Err(ClientError::Core(CoreError {
        status: 404,
        code: "NotFound".into(),
        message: message.into(),
        item: None,
        link: None,
    }))
}

/// The core's `/api/effects/*` routes (Task 4) as the fake answers them: two built-ins (`vignette`, `glitch`), copied
/// into the project as `effects/<name>.html`, which a project path names too.
fn effects_route(
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Option<Result<Value, ClientError>> {
    let card = || {
        json!({"use": "builtin:vignette", "name": "vignette", "title": "Vignette", "about": "Darkens the corners.",
            "settings": vignette_header()["settings"], "alpha": false})
    };
    Some(match (method, path) {
        ("GET", "/api/effects") => Ok(json!({"builtin": [card()], "kept": [], "project": []})),
        ("GET", p) if p.starts_with("/api/effects/source?use=") => {
            let u = p
                .trim_start_matches("/api/effects/source?use=")
                .replace("%3A", ":")
                .replace("%2F", "/");
            if let Some((_, page)) = page_of(&u) {
                Ok(json!({"use": u, "source": page}))
            } else {
                not_found(&format!("there is no effect {u} (list_effects lists them)"))
            }
        }
        ("POST", "/api/effects/use") => {
            let u = body.and_then(|b| b["use"].as_str()).unwrap_or_default();
            if let Some((path, page)) = page_of(u) {
                Ok(json!({"path": path, "header": header_of(page)}))
            } else {
                not_found(&format!("there is no effect {u} (list_effects lists them)"))
            }
        }
        ("POST", "/api/effects/write") => Ok(json!({"path": "effects/glow.html", "version": "v7",
            "header": {"title": "Glow", "about": "", "settings": []}})),
        ("POST", "/api/effects/keep") => {
            Ok(json!({"use": "kept:glow", "id": "glow", "name": "glow",
            "title": "Glow", "about": "", "settings": [], "alpha": false}))
        }
        _ => return None,
    })
}

/// A body of 18 joints: the nose at (0.5, 0.2), the right wrist at (0.3, 0.6), the left ear out of sight.
fn pose_body() -> Value {
    let mut b = vec![json!([0.4, 0.4]); 18];
    b[0] = json!([0.5, 0.2]);
    b[4] = json!([0.3, 0.6]);
    b[17] = Value::Null;
    Value::Array(b)
}

fn args(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

#[tokio::test]
async fn trim_item_sends_frames_and_the_seen_version() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "trim_item",
            args(json!({"item": "c1", "edge": "end", "toSec": 2})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let body = &core.ops_bodies()[0];
    assert_eq!(
        body["ops"][0],
        json!({"op": "trimItem", "sequence": "s1", "item": "c1", "edge": "end", "to": 60, "expect": 4})
    );
    assert_eq!(body["actor"], json!({"kind": "agent", "name": "Claude"}));
    s.call(
        &core,
        "trim_item",
        args(json!({"item": "c1", "edge": "end", "toSec": 3})),
    )
    .await;
    assert_eq!(core.ops_bodies()[1]["ops"][0]["expect"], 5);
}

#[tokio::test]
async fn a_pinned_run_goes_on_every_edit() {
    let core = FakeCore::default();
    let s = ToolSession::new("external").with_run("r1".into());
    s.call(&core, "add_marker", args(json!({"atSec": 1, "label": "x"})))
        .await;
    assert_eq!(core.ops_bodies()[0]["runId"], "r1");
    let r = s
        .call(&core, "begin_run", args(json!({"description": "x"})))
        .await;
    assert_eq!(r.is_error, Some(true));
}

#[tokio::test]
async fn edits_claim_control_reads_do_not() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.call(&core, "get_project", Map::new()).await;
    assert!(
        !core
            .sent()
            .iter()
            .any(|(_, p, _)| p == "/api/control/claim")
    );
    s.call(&core, "add_marker", args(json!({"atSec": 1, "label": "x"})))
        .await;
    let claim = core
        .sent()
        .into_iter()
        .find(|(_, p, _)| p == "/api/control/claim")
        .expect("a claim");
    assert_eq!(claim.2.unwrap()["side"], "external");
}

/// A chain asked when it was handed over; a message to the agent in OVS meanwhile must not fail its later steps.
#[tokio::test]
async fn the_steps_of_a_chain_do_not_ask_again() {
    let core = FakeCore::default();
    let s = ToolSession::new("external").with_run("r1".into());
    s.call(&core, "add_marker", args(json!({"atSec": 1, "label": "x"})))
        .await;
    assert_eq!(core.ops_bodies().len(), 1);
    assert!(
        !core
            .sent()
            .iter()
            .any(|(_, p, _)| p == "/api/control/claim")
    );
}

/// A run names its side and this connection's session, so the core can end it when the session goes away.
#[tokio::test]
async fn a_run_names_its_side_and_session() {
    let core = FakeCore::default();
    let s = ToolSession::new("inApp");
    s.call(&core, "begin_run", args(json!({"description": "x"})))
        .await;
    let body = core
        .sent()
        .into_iter()
        .find(|(_, p, _)| p == "/api/runs")
        .and_then(|(_, _, b)| b)
        .unwrap();
    assert_eq!(body["side"], "inApp");
    assert_eq!(body["session"], s.id());
    assert_ne!(s.id(), ToolSession::new("inApp").id());
}

#[tokio::test]
async fn a_chain_session_starts_from_the_agents_seen_versions() {
    let core = FakeCore::default();
    let s = ToolSession::new("external")
        .with_run("r1".into())
        .with_seen([("c1".to_string(), json!(2))].into());
    s.call(
        &core,
        "trim_item",
        args(json!({"item": "c1", "edge": "end", "toSec": 2})),
    )
    .await;
    assert_eq!(core.ops_bodies()[0]["ops"][0]["expect"], 2);
}

#[tokio::test]
async fn imports_and_generations_name_the_run() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.call(&core, "begin_run", args(json!({"description": "x"})))
        .await;
    s.call(
        &core,
        "import_media",
        args(json!({"paths": ["C:/내 폴더/a b.wav"]})),
    )
    .await;
    s.call(&core, "generate", args(json!({"model": "m", "inputs": {}})))
        .await;
    let body = |path: &str| {
        core.sent()
            .into_iter()
            .find(|(_, p, _)| p == path)
            .and_then(|(_, _, b)| b)
            .unwrap()
    };
    assert_eq!(body("/api/import")["runId"], "r9");
    assert_eq!(body("/api/generate")["runId"], "r9");
}

#[tokio::test]
async fn run_chain_posts_the_session_seen_versions() {
    let core = FakeCore::default();
    let s = ToolSession::new("inApp");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    // The session has seen c1 (from an edit of its own).
    s.call(
        &core,
        "trim_item",
        args(json!({"item": "c1", "edge": "end", "toSec": 2})),
    )
    .await;
    let steps =
        json!([{"id": "m", "tool": "make_mask", "args": {"item": "c1", "method": "cutout"}}]);
    let r = s
        .call(
            &core,
            "run_chain",
            args(json!({"label": "subject", "steps": steps})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let (_, _, body) = core
        .sent()
        .into_iter()
        .find(|(_, p, _)| p == "/api/chains")
        .unwrap();
    let body = body.unwrap();
    assert_eq!(body["label"], "subject");
    assert_eq!(body["steps"], steps);
    assert_eq!(body["side"], "inApp");
    assert_eq!(body["actor"]["name"], "Claude");
    assert_eq!(body["seen"], json!({"c1": 5}));
}

#[tokio::test]
async fn get_status_is_a_read_tool() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s.call(&core, "get_status", Map::new()).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let sent = core.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].1, "/api/status");
}

#[tokio::test]
async fn stopped_is_said_plainly() {
    let core = FakeCore::default();
    *core.fail.lock().unwrap() = Some((
        "/api/ops".into(),
        CoreError {
            status: 409,
            code: "Stopped".into(),
            message: "The user pressed Stop in OVS. Stop editing.".into(),
            item: None,
            link: None,
        },
    ));
    let s = ToolSession::new("external");
    let r = s
        .call(&core, "add_marker", args(json!({"atSec": 1, "label": "x"})))
        .await;
    assert_eq!(r.is_error, Some(true));
    let text: String = r
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect();
    assert_eq!(text, "The user pressed Stop in OVS. Stop editing.");
}

#[tokio::test]
async fn pending_edits_say_when_the_user_pressed_stop() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s.call(&core, "get_pending_edits", Map::new()).await;
    let text: String = r
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect();
    assert!(text.starts_with("The user pressed Stop in OVS."), "{text}");
}

/// A real agent asked for a picture on a new OVS took the first model list_models showed (Z-Image Turbo, not even
/// installed) without reading the guide (2026-12-14). OVS has no default model: list_models itself says how to choose,
/// so an agent sees it at the moment it picks.
#[tokio::test]
async fn list_models_says_how_to_choose_a_model() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s.call(&core, "list_models", Map::new()).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let how = v["choosing"].as_str().unwrap_or_else(|| panic!("{v}"));
    for needed in [
        "no default model",
        "sort: \"newest\"",
        "ask the user",
        "style",
    ] {
        assert!(how.contains(needed), "{needed}: {how}");
    }
}

/// An agent-made model that loads its decoder in half precision carries the store's note to the agent in find_models,
/// and a caution in list_models' line (inspect_model has the note); one without a note gets none.
#[tokio::test]
async fn model_tools_pass_on_a_models_note() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    for (tool, field, says) in [
        ("list_models", "caution", json!(true)),
        ("find_models", "note", json!("Load the decoder in float32.")),
    ] {
        let r = s.call(&core, tool, Map::new()).await;
        assert_ne!(r.is_error, Some(true), "{tool}: {r:?}");
        let text: String = r
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect();
        let v: Value = serde_json::from_str(&text).unwrap();
        let model = |id: &str| {
            v["models"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["id"] == id)
                .unwrap_or_else(|| panic!("{tool}: {id} in {v}"))
                .clone()
        };
        assert_eq!(model("hissy")[field], says, "{tool}: {v}");
        assert!(model("clean").get(field).is_none(), "{tool}: {v}");
    }
}

/// The model collection's entries come first, one that ran on this kind of PC before one nobody tried here, and the
/// agent reads what is known of each.
#[tokio::test]
async fn find_models_says_what_is_known_of_a_collection_entry() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "find_models",
            args(json!({"capability": "clean-sound"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert!(
        core.sent().iter().any(|(_, p, _)| p.contains("wait=1")),
        "waits for a list that is due"
    );
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let models = v["models"].as_array().unwrap();
    let ids: Vec<&str> = models.iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        vec!["ovs.tried", "ovs.untried", "ovs.cannot", "hf--a--popular"]
    );
    assert_eq!(models[0]["tried"], "10 s of speech on RTX 5090, 2026-12-20");
    assert_eq!(models[0]["limits"], "One voice.");
    // The version OVS picked for this card, and the others the user may take.
    assert_eq!(models[0]["version"], "4-bit");
    assert_eq!(
        models[0]["versions"],
        json!([
            {"id": "int4", "vramGb": 28, "sizeGb": 24, "fits": false, "tried": "10 s of speech on RTX 5090, 2026-12-20"},
            {"id": "4-bit", "vramGb": 23, "sizeGb": 20, "fits": true},
            {"id": "2-bit", "vramGb": 15, "sizeGb": 12, "fits": true, "limits": "Rare voices are less exact."},
        ])
    );
    // Nobody ran it on such a PC: nothing to warn the user of, it is tried after the install.
    assert!(models[1]["tried"].is_null(), "{v}");
    assert_eq!(models[2]["why"], "It needs CUDA.");
    assert!(
        v["collection"].as_str().unwrap().contains("newer OVS"),
        "{v}"
    );
}

/// A collection of thousands is read ten at a time: what runs here first, and how many more there are.
#[tokio::test]
async fn find_models_gives_ten_at_a_time() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let mut seen = Vec::new();
    for (page, more) in [(1, json!(13)), (2, json!(3)), (3, Value::Null)] {
        let a = json!({"capability": "upscale-video", "page": page});
        let r = s.call(&core, "find_models", args(a)).await;
        let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
        assert_eq!(v["more"], more, "{v}");
        assert!(v.get("note").is_none(), "{v}");
        for m in v["models"].as_array().unwrap() {
            seen.push(m["status"] == "installable");
        }
        assert_eq!(seen.len(), (page * 10).min(23));
    }
    assert!(seen[..19].iter().all(|runs| *runs) && !seen[19]);
}

/// Asked for nothing in particular: what is installed, and the jobs there are models for, not every model.
#[tokio::test]
async fn find_models_without_a_filter_says_what_there_is_by_job() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s.call(&core, "find_models", Map::new()).await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let ids: Vec<&Value> = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["id"])
        .collect();
    assert_eq!(ids, ["hissy", "clean"], "{v}");
    assert_eq!(
        v["jobs"],
        json!([{"capability": "clean-sound", "models": 2, "runHere": 1}, {"capability": "music", "models": 2, "runHere": 2}])
    );
    assert!(v["next"].as_str().unwrap().contains("capability"), "{v}");
}

/// A name nobody uses found nothing and said nothing (measuring, 2026-12-24): the answer says which there are.
#[tokio::test]
async fn find_models_says_the_names_when_one_is_wrong() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let a = json!({"capability": "upscale"});
    let r = s.call(&core, "find_models", args(a)).await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["capabilities"], json!(["clean-sound", "upscale-video"]));
}

/// "Look for the newest models" (the user, 2026-12-14): find_models with sort "newest" asks the store for Hugging
/// Face's newest first and keeps that order among the ones that run here (no verified-first, no most-downloaded
/// first), each with the date it was made and its likes. A repository nobody has liked yet (a re-upload of the day)
/// is left out: a real agent saw only those and went back to the verified model (2026-12-14).
#[tokio::test]
async fn find_models_can_list_the_newest_first() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "find_models",
            args(json!({"capability": "text-to-image", "sort": "newest"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let sent = core.sent();
    assert!(
        sent.iter().any(|(_, p, _)| p.contains("sort=newest")),
        "{sent:?}"
    );
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let ids: Vec<&str> = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![
            "hf--a--newest",
            "hf--a--mid",
            "verified-old",
            "hf--a--newer-too-big"
        ]
    );
    assert_eq!(v["models"][0]["createdAt"], "2026-12-10T00:00:00.000Z");
    assert_eq!(v["models"][0]["likes"], 300);
    // The number to tell the user is what an install fetches here, Python packages included, not the weights' size.
    assert_eq!(v["models"][1]["download"], "2.9 GB");
    assert_eq!(
        v["models"][1]["why"], "fits this PC (download: 2.9 GB)",
        "{v}"
    );
    // Judged by its full size, a model too big for this GPU may still have a quantized version that fits: a real agent
    // called two new models slow and left them (2026-12-14).
    let big = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "hf--a--newer-too-big")
        .unwrap();
    assert!(
        big["why"].as_str().unwrap().contains("inspect_model"),
        "{big}"
    );
}

fn text_of(r: &ovs_tools::CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect()
}

fn json_of(r: &ovs_tools::CallToolResult) -> Value {
    let text = text_of(r);
    assert_ne!(r.is_error, Some(true), "{text}");
    serde_json::from_str(&text).unwrap()
}

/// A voice model's log ran to hundreds of thousands of characters: an agent gets its end, and all of it only when it
/// asks. A bar that redraws itself in one line comes down to its last state.
#[tokio::test]
async fn a_job_comes_with_the_end_of_its_log() {
    let core = FakeCore::default();
    let s = ToolSession::new("claude-code");
    let mut log: Vec<String> = (0..150).map(|i| format!("step {i}")).collect();
    let bar = |n: i32| format!("Voice: {n}%|#####     | {n}/100 [00:01<00:01, 9.9it/s]");
    log.extend((0..30).map(bar));
    log.push((0..=100).map(bar).collect::<Vec<_>>().join("\r"));
    log.push("x".repeat(5000));
    let job = json!({"id": "g1", "kind": "generate", "state": "running", "progress": 0.5, "error": null, "log": log});
    *core.job.lock().unwrap() = Some(job.clone());

    let j = json_of(&s.call(&core, "get_job", args(json!({"id": "g1"}))).await);
    let shown: Vec<&str> = j["log"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    assert_eq!(shown.len(), 20);
    assert_eq!(j["logLeftOut"], 182 - 20);
    assert_eq!(
        shown[17], "step 149",
        "the bars before the last are left out"
    );
    assert_eq!(shown[18], bar(100));
    assert!(
        shown[19].len() < 500 && shown[19].contains("4600 characters"),
        "{}",
        shown[19]
    );
    assert_eq!(
        (&j["state"], &j["progress"]),
        (&json!("running"), &json!(0.5))
    );

    let j = json_of(
        &s.call(&core, "get_job", args(json!({"id": "g1", "log": "all"})))
            .await,
    );
    assert_eq!(j, job);
    let r = s
        .call(&core, "get_job", args(json!({"id": "g1", "log": "some"})))
        .await;
    assert_eq!(r.is_error, Some(true));

    // Every other tool that answers with the job itself.
    for (tool, a) in [
        ("generate", json!({"model": "m", "inputs": {}})),
        ("install_model", json!({"id": "m"})),
        ("make_mask", json!({"item": "c1", "method": "cutout"})),
    ] {
        let j = json_of(&s.call(&core, tool, args(a)).await);
        assert_eq!(j["log"].as_array().unwrap().len(), 20, "{tool}");
    }
    for wait in [0, 1] {
        let steps =
            json!([{"tool": "render", "args": {"preset": "preview", "outFile": "C:/x.mp4"}}]);
        let mut done = job.clone();
        done["state"] = json!("done");
        *core.job.lock().unwrap() = Some(done);
        let a = json!({"label": "x", "steps": steps, "waitSec": wait});
        let j = json_of(&s.call(&core, "run_chain", args(a)).await);
        assert_eq!(
            j["job"]["log"].as_array().unwrap().len(),
            20,
            "waitSec {wait}"
        );
    }

    // A short log is given as it is.
    *core.job.lock().unwrap() = Some(json!({"id": "g1", "state": "done", "log": ["a", "b"]}));
    let j = json_of(&s.call(&core, "get_job", args(json!({"id": "g1"}))).await);
    assert_eq!(j, json!({"id": "g1", "state": "done", "log": ["a", "b"]}));
}

/// What explains a failure is there however much was said after it.
#[tokio::test]
async fn a_failed_job_keeps_the_lines_that_explain_it() {
    let core = FakeCore::default();
    let s = ToolSession::new("claude-code");
    let mut log: Vec<String> = (0..50).map(|i| format!("step {i}")).collect();
    log.push("CUDA out of memory. Tried to allocate 3 GB".into());
    log.push("Traceback (most recent call last):".into());
    log.push("  File \"runner.py\", line 7, in run".into());
    log.push("ValueError: no voice".into());
    log.extend((0..60).map(|i| format!("cleaning {i}")));
    let job = |state: &str| json!({"id": "g1", "state": state, "error": "no voice", "log": log});
    *core.job.lock().unwrap() = Some(job("failed"));
    let j = json_of(&s.call(&core, "get_job", args(json!({"id": "g1"}))).await);
    let text = j["log"].to_string();
    for says in [
        "out of memory",
        "Traceback",
        "line 7, in run",
        "ValueError: no voice",
        "cleaning 59",
    ] {
        assert!(text.contains(says), "{says}: {text}");
    }
    let shown = j["log"].as_array().unwrap().len();
    assert!(shown <= 80 && !text.contains("step 3"), "{text}");
    assert_eq!(j["logLeftOut"], 114 - shown);
    assert_eq!(j["error"], "no voice");
    *core.job.lock().unwrap() = Some(job("done"));
    let j = json_of(&s.call(&core, "get_job", args(json!({"id": "g1"}))).await);
    assert_eq!(j["log"].as_array().unwrap().len(), 20);
}

/// inspect_model reads the core's inspection of the repository (a read: no control claimed) and gives it back whole:
/// how it connects, its versions with their verdicts, and the best one. A gated repository's answer says where to go.
#[tokio::test]
async fn inspect_model_returns_versions() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "inspect_model",
            args(json!({"repo": "black-forest-labs/FLUX.1-dev"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let sent = core.sent();
    assert_eq!(
        sent,
        vec![(
            "GET".to_string(),
            "/api/models/hf/inspect?repo=black-forest-labs%2FFLUX.1-dev".to_string(),
            None
        )]
    );
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["connect"], "ready");
    assert_eq!(v["best"], "q4");
    let versions: Vec<(&str, &str)> = v["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["id"].as_str().unwrap(),
                x["verdict"]["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(versions, vec![("bf16", "tooBig"), ("q4", "installable")]);

    // Gated, no account: the code, the page and the settings section, as the install tools give them.
    let core = FakeCore::default();
    *core.fail.lock().unwrap() = Some((
        "/api/models/hf/inspect?repo=black-forest-labs%2FFLUX.1-dev".into(),
        CoreError {
            status: 409,
            code: "NeedsAccount".into(),
            message: "FLUX.1-dev needs your Hugging Face account.".into(),
            item: None,
            link: Some(Box::new(ovs_tools::CoreLink {
                url: Some("https://huggingface.co/black-forest-labs/FLUX.1-dev".into()),
                settings: Some("accounts".into()),
            })),
        },
    ));
    let r = s
        .call(
            &core,
            "inspect_model",
            args(json!({"repo": "black-forest-labs/FLUX.1-dev"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (v["error"].as_str(), v["settings"].as_str()),
        (Some("NeedsAccount"), Some("accounts"))
    );
}

/// install_scene_package without a version (optional in its schema) asks for the package's latest: the call does not
/// fail, and the core gets no version.
#[tokio::test]
async fn install_scene_package_without_a_version() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "install_scene_package",
            args(json!({"name": "lottie-web"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let body = core
        .sent()
        .into_iter()
        .find(|(_, p, _)| p == "/api/scene-packages")
        .and_then(|(_, _, b)| b)
        .expect("the install was asked");
    assert_eq!(body["name"], "lottie-web");
    assert!(body["version"].is_null(), "{body}");
}

/// install_hf_model sends the version the agent chose (an inspection version id), and none when it chose none.
#[tokio::test]
async fn install_hf_model_sends_the_version() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    for a in [
        json!({"repo": "black-forest-labs/FLUX.1-dev", "version": "q4"}),
        json!({"repo": "black-forest-labs/FLUX.1-dev"}),
    ] {
        let r = s.call(&core, "install_hf_model", args(a)).await;
        assert_ne!(r.is_error, Some(true), "{r:?}");
    }
    let bodies: Vec<Value> = core
        .sent()
        .into_iter()
        .filter(|(_, p, _)| p == "/api/models/hf/install")
        .filter_map(|(_, _, b)| b)
        .collect();
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    assert_eq!(bodies[0]["repo"], "black-forest-labs/FLUX.1-dev");
    assert_eq!(bodies[0]["version"], "q4");
    assert!(bodies[0]["actor"].is_object(), "{bodies:?}");
    assert!(bodies[1].get("version").is_none(), "{bodies:?}");
}

/// write_family hands the family, its code, recipe and example to the core as the agent; when OVS asked the user,
/// the agent hears it is waiting for them (not a failure). It writes outside the project: no control claimed.
#[tokio::test]
async fn write_family_waits_for_the_user() {
    let core = FakeCore::default();
    *core.fail.lock().unwrap() = Some((
        "/api/models/families/agent".into(),
        CoreError {
            status: 409,
            code: "NeedsApproval".into(),
            message: "OVS asked the user to allow it. Tell the user, then wait.".into(),
            item: None,
            link: None,
        },
    ));
    let s = ToolSession::new("external");
    let family = json!({"id": "flux-fp8", "name": "FLUX fp8", "parts": {}, "packages": []});
    let recipe = json!({"id": "flux-fp8", "name": "FLUX fp8", "family": "flux-fp8"});
    let r = s
        .call(
            &core,
            "write_family",
            args(json!({
                "family": family, "familyPy": "build, run = None, None", "recipe": recipe,
                "example": {"prompt": "a cat"},
            })),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["waitingForUser"], true);
    assert_eq!(
        v["message"],
        "OVS asked the user to allow it. Tell the user, then wait."
    );
    let sent = core.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let (method, path, body) = &sent[0];
    assert_eq!(
        (method.as_str(), path.as_str()),
        ("POST", "/api/models/families/agent")
    );
    let body = body.clone().unwrap();
    assert_eq!(body["family"], family);
    assert_eq!(body["familyPy"], "build, run = None, None");
    assert_eq!(body["recipe"], recipe);
    assert_eq!(body["example"], json!({"prompt": "a cat"}));
    assert!(body["actor"].is_object(), "{body}");
}

#[tokio::test]
async fn render_tool_result_has_licences() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "render",
            args(json!({"preset": "youtube", "outFile": "C:/out/a.mp4", "sequence": "s2"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let text = format!("{:?}", r.content);
    assert!(
        text.contains("licences") && text.contains("Inked"),
        "{text}"
    );
    assert!(
        text.contains("j9"),
        "the job is still in the result: {text}"
    );
    assert!(
        core.sent()
            .iter()
            .any(|(m, p, _)| m == "GET" && p == "/api/render/licences?sequence=s2"),
        "{:?}",
        core.sent()
    );
}

/// A part of the video, given in seconds: frames for the core, which puts the part's times into the file's name.
#[tokio::test]
async fn render_tool_renders_a_part() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    for part in [
        json!({"startSec": 1.5, "endSec": 4}),
        json!({"endSec": 2}),
        json!({}),
    ] {
        let mut a = json!({"preset": "youtube", "outFile": "C:/out/a.mp4"});
        a.as_object_mut()
            .unwrap()
            .extend(part.as_object().unwrap().clone());
        let r = s.call(&core, "render", args(a)).await;
        assert_ne!(r.is_error, Some(true), "{r:?}");
    }
    let sent: Vec<Value> = core
        .sent()
        .into_iter()
        .filter(|(m, p, _)| m == "POST" && p == "/api/render")
        .map(|(_, _, b)| b.unwrap())
        .collect();
    // Nothing said of a preset: the timeline's own shape, which the core knows.
    s.call(&core, "render", args(json!({"outFile": "C:/out/b.mp4"})))
        .await;
    let own = core.sent().into_iter().rev().find(|(m, ..)| m == "POST");
    assert_eq!(
        own.unwrap().2.unwrap(),
        json!({"outFile": "C:/out/b.mp4", "actor": s.actor()})
    );
    // The job says who asked for it.
    let plain = json!({"preset": "youtube", "outFile": "C:/out/a.mp4", "actor": s.actor()});
    let with = |range: Value| {
        let mut v = plain.clone();
        v["range"] = range;
        v["namePart"] = json!(true);
        v
    };
    assert_eq!(
        sent,
        [
            with(json!({"in": 45, "out": 120})),
            with(json!({"in": 0, "out": 60})),
            plain.clone(),
        ]
    );
}

#[tokio::test]
async fn render_passes_on_the_format_and_export_queue_reads_and_changes_the_queue() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let mut a = json!({"preset": "youtube", "outFile": "a.mov", "format": "prores", "alpha": true});
    s.call(&core, "render", args(a.clone())).await;
    a["actor"] = s.actor();
    let sent = core.sent();
    let body = sent.iter().find(|(_, p, _)| p == "/api/render").unwrap();
    assert_eq!(body.2, Some(a));
    // An unknown format never gets as far as the core.
    let bad = json!({"preset": "youtube", "outFile": "a", "format": "avi"});
    assert_eq!(
        s.call(&core, "render", args(bad)).await.is_error,
        Some(true)
    );

    let r = format!(
        "{:?}",
        s.call(&core, "export_queue", args(json!({}))).await.content
    );
    let at = |t: &str| r.find(t).unwrap_or_else(|| panic!("no {t}: {r}"));
    assert!(at("a.mp4") < at("b.mp4"), "the running one first: {r}");
    assert!(
        !r.contains("p1") && !r.contains("old.mp4") && !r.contains("interrupted"),
        "{r}"
    );

    let mv = json!({"job": "r2", "action": "move", "to": 0});
    assert_ne!(
        s.call(&core, "export_queue", args(mv)).await.is_error,
        Some(true)
    );
    let posted = |path: &str| {
        core.sent()
            .into_iter()
            .find(|(m, p, _)| m == "POST" && p == path)
    };
    assert_eq!(
        posted("/api/jobs/r2/move").unwrap().2,
        Some(json!({"to": 0}))
    );
    // Only renders, and both arguments or none.
    for bad in [
        json!({"job": "p1", "action": "cancel"}),
        json!({"job": "r2"}),
        json!({"job": "r2", "action": "move"}),
    ] {
        assert_eq!(
            s.call(&core, "export_queue", args(bad)).await.is_error,
            Some(true)
        );
    }
    assert!(posted("/api/jobs/p1/cancel").is_none());
}

#[tokio::test]
async fn render_tool_never_blocks_on_the_notes() {
    let core = FakeCore::default();
    *core.fail.lock().unwrap() = Some((
        "/api/render/licences".into(),
        CoreError {
            status: 500,
            code: "Boom".into(),
            message: "x".into(),
            item: None,
            link: None,
        },
    ));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "render",
            args(json!({"preset": "youtube", "outFile": "C:/out/a.mp4"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
}

/// find_addons reads the core's cards for the family (a read: no control claimed) and gives them as `cards`; kind and
/// words are sent only when the agent gave them.
#[tokio::test]
async fn find_addons_reads_cards() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "find_addons",
            args(json!({"family": "sdxl", "kind": "lora", "q": "ink style"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["cards"][0]["id"], "hf--a--b");
    s.call(&core, "find_addons", args(json!({"family": "sdxl"})))
        .await;
    let paths: Vec<String> = core
        .sent()
        .into_iter()
        .map(|(_, p, _)| p)
        .filter(|p| p.starts_with("/api/addons/hf"))
        .collect();
    assert_eq!(
        paths[0],
        "/api/addons/hf?family=sdxl&kind=lora&q=ink%20style"
    );
    assert_eq!(paths[1], "/api/addons/hf?family=sdxl");
}

/// install_addon sends the repo or verified id, the file and the family as the agent; a request that went to the user
/// is waiting, not a failure; a refusal comes back as a message.
#[tokio::test]
async fn install_addon_asks_as_the_agent() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "install_addon",
            args(json!({"repo": "org/ink", "file": "ink.safetensors", "family": "sdxl"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    s.call(
        &core,
        "install_addon",
        args(json!({"verified": "v-id", "family": "sdxl"})),
    )
    .await;
    let bodies: Vec<Value> = core
        .sent()
        .into_iter()
        .filter(|(m, p, _)| m == "POST" && p == "/api/addons/install")
        .filter_map(|(_, _, b)| b)
        .collect();
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    assert_eq!(bodies[0]["repo"], "org/ink");
    assert_eq!(bodies[0]["file"], "ink.safetensors");
    assert_eq!(bodies[0]["family"], "sdxl");
    assert_eq!(
        bodies[0]["actor"],
        json!({"kind": "agent", "name": "Claude"})
    );
    assert!(
        bodies[1].get("repo").is_none() && bodies[1].get("file").is_none(),
        "{bodies:?}"
    );
    assert_eq!(bodies[1]["verified"], "v-id");

    *core.fail.lock().unwrap() = Some((
        "/api/addons/install".into(),
        CoreError {
            status: 409,
            code: "NeedsApproval".into(),
            message: "OVS asked the user.".into(),
            item: None,
            link: None,
        },
    ));
    let r = s
        .call(
            &core,
            "install_addon",
            args(json!({"repo": "org/ink", "family": "sdxl"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["waitingForUser"], true);
    assert!(
        v["message"].as_str().unwrap().contains("do not ask again"),
        "{v}"
    );
}

/// list_addons gives the installed and verified add-ons; with a family only the ones that fit it (its base models, a
/// kind it takes), and the adult ones OVS hides never show.
#[tokio::test]
async fn list_addons_filters_by_family() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let all: Value = serde_json::from_str(&text_of(
        &s.call(&core, "list_addons", args(json!({}))).await,
    ))
    .unwrap();
    assert_eq!(
        all["addons"].as_array().unwrap().len(),
        3,
        "the hidden adult stub is gone: {all}"
    );
    assert!(
        all["addons"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["id"] != "hid"),
        "{all}"
    );
    let r = s
        .call(&core, "list_addons", args(json!({"family": "sdxl"})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let ids: Vec<&str> = v["addons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["a-sdxl"],
        "the Flux LoRA, the IP-Adapter the family does not take and the hidden one are out: {v}"
    );
    let r = s
        .call(&core, "list_addons", args(json!({"family": "nope"})))
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
}

/// generate sends `addons` as given, the agent as the actor; without them the body has none.
#[tokio::test]
async fn generate_sends_addons() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let addons = json!([{"id": "a-sdxl", "strength": 0.7}, {"id": "cn", "image": "as1", "mode": "depth", "start": 0, "end": 0.8}]);
    s.call(
        &core,
        "generate",
        args(json!({"model": "sdxl", "inputs": {"prompt": "x"}, "addons": addons})),
    )
    .await;
    s.call(
        &core,
        "generate",
        args(json!({"model": "sdxl", "inputs": {"prompt": "x"}})),
    )
    .await;
    let bodies: Vec<Value> = core
        .sent()
        .into_iter()
        .filter(|(_, p, _)| p == "/api/generate")
        .filter_map(|(_, _, b)| b)
        .collect();
    assert_eq!(bodies[0]["addons"], addons);
    assert_eq!(
        bodies[0]["actor"],
        json!({"kind": "agent", "name": "Claude"})
    );
    assert!(bodies[1].get("addons").is_none(), "{bodies:?}");
}

/// The tools are in the list with the schemas the agent is held to: add-ons carry only their own keys, with the
/// ranges of Decision 13.
#[test]
fn addon_tools_are_in_the_list() {
    let tools = ovs_tools::tool_list();
    let by = |n: &str| {
        tools
            .iter()
            .find(|t| t.name == n)
            .unwrap_or_else(|| panic!("no tool {n}"))
            .clone()
    };
    let _ = (by("find_addons"), by("install_addon"), by("list_addons"));
    let g = serde_json::to_value(by("generate")).unwrap();
    let item = &g["inputSchema"]["properties"]["addons"]["items"];
    assert_eq!(item["additionalProperties"], false, "{item}");
    assert_eq!(item["required"], json!(["id"]));
    assert_eq!(item["properties"]["strength"]["maximum"], 2);
    assert_eq!(g["inputSchema"]["properties"]["addons"]["maxItems"], 7);
    assert!(g["inputSchema"]["required"] == json!(["inputs"]));
}

/// I3: an add-on entry with a key the schema does not name (`weight` for `strength`) is refused by the tool, as
/// tools.json's `additionalProperties: false` says, before anything reaches the core.
#[tokio::test]
async fn generate_refuses_an_unknown_addon_key() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "generate",
            args(json!({"model": "sdxl", "inputs": {"prompt": "x"}, "addons": [{"id": "ink", "strength": 0.5}, {"id": "a", "weight": 0.5}]})),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    let t = text_of(&r);
    assert!(
        t.contains("Unrecognized key(s) in object: 'weight' at addons[1]"),
        "{t}"
    );
    assert!(
        core.sent().iter().all(|(_, p, _)| p != "/api/generate"),
        "{:?}",
        core.sent()
    );
}

/// M6: find_addons passes on whether Hugging Face failed (the verified cards come all the same).
#[tokio::test]
async fn find_addons_says_when_hugging_face_failed() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(&core, "find_addons", args(json!({"family": "hf-down"})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["hfFailed"], true, "{v}");
    assert_eq!(v["cards"][0]["id"], "hf--v--erified");
}

/// 2d UX: an edit tool answers with what changed (`touched`, the new `rev`, the history `entryId`) and what it made
/// (`created`: the ids the core gave new items, markers, tracks and split-off parts), not the whole op batch.
#[tokio::test]
async fn edit_tools_answer_what_changed_not_the_ops() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "trim_item",
            args(json!({"item": "c1", "edge": "end", "toSec": 2})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        v,
        json!({"touched": {"c1": 5}, "rev": 1, "entryId": "e1", "created": []})
    );
    for (tool, a, want) in [
        ("add_marker", json!({"atSec": 1, "label": "x"}), "mNEW"),
        ("split_item", json!({"item": "c1", "atSec": 1}), "iRIGHT"),
        (
            "apply_ops",
            json!({"ops": [{"op": "addItem", "sequence": "s1", "track": "t1", "item": {"type": "caption", "start": 0, "duration": 30, "text": "a"}}]}),
            "iNEW",
        ),
    ] {
        let r = s.call(&core, tool, args(a)).await;
        let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
        assert_eq!(v["created"], json!([want]), "{tool}: {v}");
        assert!(v.get("ops").is_none(), "{tool}: {v}");
    }
}

const JOINT_NAMES: [&str; 18] = [
    "nose",
    "neck",
    "right_shoulder",
    "right_elbow",
    "right_wrist",
    "left_shoulder",
    "left_elbow",
    "left_wrist",
    "right_hip",
    "right_knee",
    "right_ankle",
    "left_hip",
    "left_knee",
    "left_ankle",
    "right_eye",
    "left_eye",
    "right_ear",
    "left_ear",
];

/// 2d UX: `get_control_map` names each joint (an agent says "raise the right wrist" without counting), says that the
/// hands and face are kept, and with a `model` gives the `generate` add-on entry the studio's guide would send.
#[tokio::test]
async fn get_control_map_names_the_joints_and_gives_the_generate_entry() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(&core, "get_control_map", args(json!({"asset": "m1"})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let p0 = &v["pose"]["people"][0];
    let names: Vec<&str> = p0["joints"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(names, JOINT_NAMES, "{v}");
    assert_eq!(p0["joints"]["right_wrist"], json!([0.3, 0.6]));
    assert_eq!(p0["joints"]["left_ear"], Value::Null);
    assert!(p0.get("body").is_none(), "{v}");
    assert_eq!(
        (&p0["hands"], &p0["face"]),
        (&json!("kept"), &json!("kept"))
    );
    assert_eq!(v["pose"]["people"][1]["hands"], "kept", "{v}");
    assert!(v["pose"]["people"][1].get("face").is_none(), "{v}");
    assert_eq!(
        (&v["pose"]["width"], &v["pose"]["height"]),
        (&json!(64), &json!(36))
    );
    assert!(v.get("generate").is_none(), "only with a model: {v}");

    let r = s
        .call(
            &core,
            "get_control_map",
            args(json!({"asset": "m1", "model": "sdxl"})),
        )
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        v["generate"],
        json!({"id": "cn-union", "image": "m1", "mode": "openpose", "strength": 1.2, "start": 0, "end": 1}),
        "{v}"
    );
    // A kind no installed add-on serves for that model: no entry, and what to install.
    let r = s
        .call(
            &core,
            "get_control_map",
            args(json!({"asset": "e1", "model": "sdxl"})),
        )
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["generate"], Value::Null, "{v}");
    let why = v["why"].as_str().unwrap_or_default();
    assert!(
        why.contains(r#"install_addon({"family": "sdxl", "verified": "cn-canny"})"#),
        "{v}"
    );

    // A model OVS does not know: the map still comes, with why there is no entry.
    *core.fail.lock().unwrap() = Some((
        "/api/controls/guides?model=nope".into(),
        CoreError {
            status: 404,
            code: "NotFound".into(),
            message: "There is no model nope.".into(),
            item: None,
            link: None,
        },
    ));
    let r = s
        .call(
            &core,
            "get_control_map",
            args(json!({"asset": "m1", "model": "nope"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["kind"], "pose", "{v}");
    assert_eq!(v["generate"], Value::Null, "{v}");
    assert!(
        v["why"]
            .as_str()
            .unwrap_or_default()
            .contains("There is no model nope."),
        "{v}"
    );
}

fn pose_posts(core: &FakeCore) -> Vec<Value> {
    core.sent()
        .into_iter()
        .filter(|(m, p, _)| m == "POST" && p == "/api/controls/pose")
        .filter_map(|(_, _, b)| b)
        .collect()
}

/// 2d UX: `set_pose` takes joints by name; a joint left out stays where it was, a person given as {} is kept, and
/// the hands and face (not shown) are kept. No size is needed (the core uses the map's). The answer is short.
#[tokio::test]
async fn set_pose_takes_joints_by_name_and_keeps_the_rest() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_pose",
            args(json!({"asset": "m1", "pose": {"people": [{"joints": {"right_wrist": [0.35, 0.3], "nose": null}}, {}]}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let sent = pose_posts(&core);
    assert_eq!(sent.len(), 1, "{sent:?}");
    let pose = &sent[0]["pose"];
    let mut want = pose_body();
    want[4] = json!([0.35, 0.3]);
    want[0] = Value::Null;
    assert_eq!(pose["people"][0]["body"], want);
    assert_eq!(
        pose["people"][0]["hands"],
        json!([[[0.1, 0.1]], [[0.2, 0.2]]])
    );
    assert_eq!(pose["people"][0]["face"], json!([[0.3, 0.3]]));
    assert!(pose["people"][0].get("joints").is_none(), "{pose}");
    assert_eq!(pose["people"][1]["body"], pose_body());
    assert_eq!(sent[0]["actor"]["kind"], "agent");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["state"]),
        (&json!("cj1"), &json!("queued")),
        "{v}"
    );
    assert!(
        v["next"].as_str().unwrap_or_default().contains("get_job"),
        "{v}"
    );
    assert!(v.get("log").is_none(), "{v}");

    assert_eq!(
        (&v["id"], &v["kind"]),
        (&json!("cj1"), &json!("control-pose")),
        "a job a chain waits for: {v}"
    );
}

/// 2d UX review: people not mentioned stay; only an explicit null (or {"remove": true}) takes a person away; hands
/// and face go with the person they belong to; an entry past the last person adds one.
#[tokio::test]
async fn set_pose_keeps_people_not_mentioned_and_their_hands() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let one_hands = json!([[[0.1, 0.1]], [[0.2, 0.2]]]);
    let two_hands = json!([[[0.7, 0.7]], [[0.8, 0.8]]]);
    async fn send(s: &ToolSession, core: &FakeCore, pose: Value) -> Value {
        let r = s
            .call(core, "set_pose", args(json!({"asset": "m1", "pose": pose})))
            .await;
        assert_ne!(r.is_error, Some(true), "{r:?}");
        pose_posts(core).last().unwrap()["pose"].clone()
    }
    // The guide's example: one person mentioned, the second stays with their own hands.
    let p = send(
        &s,
        &core,
        json!({"people": [{"joints": {"right_wrist": [0.3, 0.2]}}]}),
    )
    .await;
    assert_eq!(p["people"].as_array().unwrap().len(), 2, "{p}");
    assert_eq!(p["people"][0]["body"][4], json!([0.3, 0.2]));
    assert_eq!(p["people"][0]["hands"], one_hands);
    assert_eq!(p["people"][1]["body"], pose_body());
    assert_eq!(p["people"][1]["hands"], two_hands);
    // The 18-point body form for person 1; the second stays.
    let p = send(&s, &core, json!({"people": [{"body": pose_body()}]})).await;
    assert_eq!(p["people"].as_array().unwrap().len(), 2, "{p}");
    // null takes the first away: the second keeps their own hands, not the first's.
    let p = send(&s, &core, json!({"people": [null]})).await;
    assert_eq!(p["people"].as_array().unwrap().len(), 1, "{p}");
    assert_eq!(p["people"][0]["hands"], two_hands);
    assert!(p["people"][0].get("face").is_none(), "{p}");
    // {"remove": true} does the same for the second.
    let p = send(&s, &core, json!({"people": [{}, {"remove": true}]})).await;
    assert_eq!(p["people"].as_array().unwrap().len(), 1, "{p}");
    assert_eq!(p["people"][0]["hands"], one_hands);
    assert_eq!(p["people"][0]["face"], json!([[0.3, 0.3]]));
    // An entry past the last person adds one, with only the joints given.
    let p = send(
        &s,
        &core,
        json!({"people": [{}, {}, {"joints": {"nose": [0.9, 0.1]}}]}),
    )
    .await;
    assert_eq!(p["people"].as_array().unwrap().len(), 3, "{p}");
    assert_eq!(p["people"][2]["body"][0], json!([0.9, 0.1]));
    assert_eq!(p["people"][2]["body"][1], Value::Null);
    assert!(p["people"][2].get("hands").is_none(), "{p}");
}

/// A misspelt joint, a point off the picture or a body that is not 18 points is refused before anything is sent,
/// saying what is allowed.
#[tokio::test]
async fn set_pose_refuses_what_it_cannot_draw() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    for (pose, needle) in [
        (
            json!({"people": [{"joints": {"rigth_wrist": [0.3, 0.3]}}]}),
            "right_wrist",
        ),
        (
            json!({"people": [{"joints": {"neck": [1.5, 0.3]}}]}),
            "0 to 1",
        ),
        (json!({"people": [{"body": [[0.1, 0.1]]}]}), "18"),
        (json!({"people": "x"}), "people"),
    ] {
        let r = s
            .call(
                &core,
                "set_pose",
                args(json!({"asset": "m1", "pose": pose})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{pose}: {r:?}");
        assert!(text_of(&r).contains(needle), "{pose}: {}", text_of(&r));
    }
    assert!(pose_posts(&core).is_empty());
}

/// `make_control_map` answers with the job (id, kind, state: a run_chain step waits for it) and the next step; for a
/// reference the next step is an IP-Adapter's image, not get_control_map.
#[tokio::test]
async fn make_control_map_answers_with_the_job_and_the_next_step() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "make_control_map",
            args(json!({"from": {"asset": "ref"}, "kind": "pose"})),
        )
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["kind"], &v["state"]),
        (&json!("cj1"), &json!("control-pose"), &json!("queued")),
        "{v}"
    );
    let next = v["next"].as_str().unwrap_or_default();
    assert!(
        next.contains("get_job") && next.contains("get_control_map"),
        "{v}"
    );
    let r = s
        .call(
            &core,
            "make_control_map",
            args(json!({"from": {"asset": "ref"}, "kind": "reference"})),
        )
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let next = v["next"].as_str().unwrap_or_default();
    assert!(
        next.contains("IP-Adapter") && !next.contains("get_control_map"),
        "{v}"
    );
}

/// 3a: `get_recipe` answers the asset's card and what it was made with, from the project (no control needed).
#[tokio::test]
async fn get_recipe_answers_the_card_and_explains_when_there_is_none() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(&core, "get_recipe", args(json!({"asset": "a1"})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["recipe"]["model"], "z-image-turbo", "{v}");
    assert_eq!(v["recipe"]["seed"], 7, "{v}");
    assert_eq!(v["made"]["model"], "z-image-turbo", "{v}");
    for (asset, needle) in [
        ("a2", "before OVS kept recipe cards"),
        ("a3", "no recipe card"),
        ("nope", "not found"),
    ] {
        let r = s
            .call(&core, "get_recipe", args(json!({"asset": asset})))
            .await;
        assert_eq!(r.is_error, Some(true), "{asset}: {r:?}");
        assert!(text_of(&r).contains(needle), "{asset}: {}", text_of(&r));
    }
}

/// 3a: `make_again` sends the agent and run, and answers a job a chain step can wait for; `more` lists every job.
#[tokio::test]
async fn make_again_answers_the_job_and_lists_the_jobs_of_more() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "make_again",
            args(json!({"asset": "a1", "mode": "exact"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["kind"], &v["state"]),
        (&json!("g1"), &json!("generate"), &json!("queued")),
        "{v}"
    );
    assert!(v["next"].as_str().unwrap().contains("get_job"), "{v}");
    assert!(v.get("jobs").is_none(), "{v}");
    let sent = core.sent();
    let body = sent
        .iter()
        .find(|(_, p, _)| p == "/api/recipes/again")
        .and_then(|(_, _, b)| b.clone())
        .unwrap();
    assert_eq!(body["actor"], json!({"kind": "agent", "name": "Claude"}));
    assert_eq!(
        (&body["asset"], &body["mode"]),
        (&json!("a1"), &json!("exact"))
    );
    let r = s
        .call(
            &core,
            "make_again",
            args(json!({"asset": "a1", "mode": "more", "count": 3, "allowNotExact": true})),
        )
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["id"], "g1", "{v}");
    assert_eq!(v["jobs"], json!(["g1", "g2", "g3"]), "{v}");
    assert_eq!(v["notExact"], json!({"transformer": "q8"}), "{v}");
    // The hint names the real ids to wait on, in one call.
    let next = v["next"].as_str().unwrap();
    assert!(
        next.contains(r#"get_job({"ids": ["g1","g2","g3"], "waitSec": 120})"#),
        "{next}"
    );
}

/// 3a: every refusal says what it means and what to do next; a missing variant names install_hf_model and allowNotExact.
#[tokio::test]
async fn make_again_refusals_say_what_to_do_next() {
    let s = ToolSession::new("external");
    for (code, msg, needles) in [
        (
            "VariantMissing",
            "Z was made with the transformer variant q8, which is not installed: install it.",
            vec!["install_hf_model", "allowNotExact"],
        ),
        (
            "ModelNotInstalled",
            "the model z is not installed.",
            vec!["install_model"],
        ),
        (
            "AddonMissing",
            "the add-on lora1 is not installed.",
            vec!["install_addon"],
        ),
        (
            "GuideMissing",
            "the picture p1 is gone.",
            vec!["make_control_map", "generate", "get_recipe"],
        ),
        (
            "InputMissing",
            "a9 is no longer in the project.",
            vec!["import_media", "inputs"],
        ),
        ("NoRecipe", "a3 has no recipe card.", vec!["generate"]),
        (
            "NoRecipe",
            "a4 was generated before OVS kept recipe cards, so it cannot be made again.",
            vec!["generate"],
        ),
    ] {
        let core = FakeCore::default();
        *core.fail.lock().unwrap() = Some((
            "/api/recipes/again".into(),
            CoreError {
                status: 409,
                code: code.into(),
                message: msg.into(),
                item: None,
                link: None,
            },
        ));
        let r = s
            .call(
                &core,
                "make_again",
                args(json!({"asset": "a1", "mode": "exact"})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{code}: {r:?}");
        let t = text_of(&r);
        assert!(t.contains(msg), "{code}: {t}");
        for n in needles {
            assert!(t.contains(n), "{code} needs {n}: {t}");
        }
        // Mode change lays inputs over the card, never add-ons: it cannot bring a guide picture back.
        if code == "GuideMissing" {
            assert!(
                !t.contains("change"),
                "{code} must not suggest mode change: {t}"
            );
        }
        // A card made before cards is not "not generated": the next step must not contradict the core's message.
        if msg.contains("before OVS kept") {
            assert!(!t.contains("Only a picture"), "{code}: {t}");
        }
    }
}

/// cancel_job asks the core to cancel a job this agent started, and says what came of it.
#[tokio::test]
async fn cancel_job_cancels_by_id_and_says_what_came_of_it() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    for (state, says) in [
        ("cancelled", "Nothing it was making is left"),
        ("done", "finished already"),
        ("running", "being stopped"),
    ] {
        *core.job.lock().unwrap() =
            Some(json!({"id": "g 1", "kind": "pipeline", "state": state, "log": []}));
        let r = s
            .call(&core, "cancel_job", args(json!({"id": "g 1"})))
            .await;
        assert_ne!(r.is_error, Some(true), "{r:?}");
        assert!(format!("{r:?}").contains(says), "{state}: {r:?}");
        let (method, path, _) = core.sent().pop().unwrap();
        assert_eq!(
            (method.as_str(), path.as_str()),
            ("POST", "/api/jobs/g%201/cancel-own")
        );
    }
    assert!(ovs_tools::check_args("cancel_job", &args(json!({"id": "a", "all": true}))).is_some());
    assert!(ovs_tools::NOT_IN_A_CHAIN.contains(&"cancel_job"));
    assert!(ovs_tools::READ_TOOLS.contains(&"cancel_job"));
}

/// A client may run a tool marked `readOnlyHint` without asking the user, and several at once: only those are marked that
/// ask the core and change nothing. One that starts work (measuring, finding objects), installs, or writes a file is not.
#[tokio::test]
async fn the_tools_marked_as_reading_only_ask_the_core() {
    let marked: Vec<&str> = ovs_tools::TOOLS_JSON
        .iter()
        .filter(|t| t["annotations"]["readOnlyHint"] == json!(true))
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(marked.len(), 28, "{marked:?}");
    for t in ["get_timeline", "get_frame", "get_pending_edits", "get_job"] {
        assert!(marked.contains(&t), "{t}");
    }
    for t in [
        "render",
        "measure_loudness",
        "find_objects",
        "export_queue",
        "export_style",
        "install_model",
    ] {
        assert!(!marked.contains(&t), "{t}");
    }
    for t in marked {
        let core = FakeCore::default();
        let s = ToolSession::new("external");
        let a = match t {
            "get_frame" | "read_scopes" => json!({"atSec": 1}),
            "get_job" => json!({"id": "p1"}),
            "get_scene_example" => json!({"name": "text-title"}),
            "get_guide" => json!({"topic": "sound"}),
            "inspect_model" | "read_model_docs" => json!({"repo": "a/b"}),
            "find_addons" => json!({"family": "sdxl"}),
            "get_control_map" => json!({"asset": "m1", "model": "sdxl"}),
            "get_recipe" => json!({"asset": "a1"}),
            "list_effects" => json!({"name": "glitch"}),
            _ => json!({}),
        };
        let r = s.call(&core, t, args(a)).await;
        assert!(
            !format!("{r:?}").contains("Invalid arguments"),
            "{t}: {r:?}"
        );
        assert!(ovs_tools::READ_TOOLS.contains(&t), "{t}");
        for (method, path, _) in core.sent() {
            assert_eq!(method, "GET", "{t}: {path}");
        }
    }
}

/// 3a: strict schemas, and the tools' places in the lists: get_recipe reads, make_again is a chain step.
#[test]
fn recipe_tools_have_strict_schemas_and_places() {
    use ovs_tools::{NOT_IN_A_CHAIN, READ_TOOLS, check_args};
    let bad = |name: &str, v: Value| check_args(name, &args(v)).is_some();
    assert!(!bad(
        "make_again",
        json!({"asset": "a1", "mode": "more", "count": 4})
    ));
    assert!(bad("make_again", json!({"asset": "a1", "mode": "again"})));
    assert!(bad(
        "make_again",
        json!({"asset": "a1", "mode": "more", "count": 5})
    ));
    assert!(bad(
        "make_again",
        json!({"asset": "a1", "mode": "more", "count": 0})
    ));
    assert!(bad("make_again", json!({"mode": "exact"})));
    // count is a whole number: 2.5 is refused before the call.
    assert!(bad(
        "make_again",
        json!({"asset": "a1", "mode": "more", "count": 2.5})
    ));
    assert!(bad("get_recipe", json!({})));
    assert!(READ_TOOLS.contains(&"get_recipe"));
    assert!(!READ_TOOLS.contains(&"make_again"));
    assert!(!NOT_IN_A_CHAIN.contains(&"make_again"));
}

/// 3a review: inside a chain `more` with several jobs is refused (a step waits for one job), with what to do instead;
/// a 404 points to list_assets, NoRecipe says the next step by why, and an answer without jobs is an error.
#[tokio::test]
async fn make_again_in_a_chain_and_the_other_refusals() {
    let core = FakeCore::default();
    let chain = ToolSession::new("external").with_run("r1".into());
    let r = chain
        .call(
            &core,
            "make_again",
            args(json!({"asset": "a1", "mode": "more", "count": 2})),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    let t = text_of(&r);
    assert!(
        t.contains("count 1") && t.contains("outside a chain"),
        "{t}"
    );
    assert!(
        !core
            .sent()
            .iter()
            .any(|(_, p, _)| p == "/api/recipes/again"),
        "nothing started"
    );
    let r = chain
        .call(
            &core,
            "make_again",
            args(json!({"asset": "a1", "mode": "more", "count": 1})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    // Outside a chain several are fine.
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "make_again",
            args(json!({"asset": "nojobs", "mode": "exact"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    for (status, code, msg, needle) in [
        (404, "NotFound", "asset z not found", "list_assets"),
        (
            409,
            "NoRecipe",
            "a1's recipe card is from a newer OVS.",
            "pdate OVS",
        ),
        (
            409,
            "NoRecipe",
            "a1's recipe card cannot be read (bad).",
            "damaged",
        ),
    ] {
        let core = FakeCore::default();
        *core.fail.lock().unwrap() = Some((
            "/api/recipes/again".into(),
            CoreError {
                status,
                code: code.into(),
                message: msg.into(),
                item: None,
                link: None,
            },
        ));
        let r = s
            .call(
                &core,
                "make_again",
                args(json!({"asset": "a1", "mode": "exact"})),
            )
            .await;
        let t = text_of(&r);
        assert!(
            r.is_error == Some(true) && t.contains(msg) && t.contains(needle),
            "{msg}: {t}"
        );
    }
}

fn core_err(path: &str, status: u16, code: &str, message: &str) -> FakeCore {
    let core = FakeCore::default();
    *core.fail.lock().unwrap() = Some((
        path.into(),
        CoreError {
            status,
            code: code.into(),
            message: message.into(),
            item: None,
            link: None,
        },
    ));
    core
}

fn sent_body(core: &FakeCore, path: &str) -> Value {
    core.sent()
        .into_iter()
        .find(|(_, p, _)| p == path)
        .and_then(|(_, _, b)| b)
        .unwrap_or_else(|| panic!("nothing sent to {path}: {:?}", core.sent()))
}

/// 3b: `list_looks` is a read; it answers each look short (no preview, no timestamps) with its pin, whether an
/// update is waiting and whether the model changed, and a deleted look the project still pins as deleted.
#[tokio::test]
async fn list_looks_answers_short_with_pins_and_deleted_looks() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s.call(&core, "list_looks", args(json!({}))).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let looks = v["looks"].as_array().unwrap();
    assert_eq!(looks.len(), 2, "{v}");
    let neon = &looks[0];
    assert_eq!(
        (&neon["id"], &neon["name"], &neon["version"], &neon["model"]),
        (&json!("neon"), &json!("Neon"), &json!(2), &json!("sdxl")),
        "{neon}"
    );
    // The project pins version 1: the agent sees what its generations use (version 1's ingredients), as people do.
    assert_eq!(
        neon["addons"],
        json!([{"id": "a-sdxl", "strength": 0.4}, {"id": "a-cn", "strength": 0.8}])
    );
    assert_eq!(neon["style"], json!({"before": "ink"}));
    assert_eq!(neon["defaults"], json!({"steps": 10}));
    assert_eq!(
        neon["references"],
        json!([{"kind": "control", "addon": "a-cn"}])
    );
    assert_eq!(neon["versions"], json!([1, 2]));
    assert_eq!(neon["updateAvailable"], true);
    assert_eq!(neon["pin"], json!({"version": 1}));
    assert!(
        neon.get("preview").is_none() && neon.get("at").is_none() && neon.get("pinned").is_none(),
        "{neon}"
    );
    let next = neon["next"].as_str().unwrap();
    assert!(
        next.contains("update_look") && next.contains("version 1") && next.contains("version 2"),
        "which version is in use, and an update waiting says what to do: {neon}"
    );
    assert_eq!(looks[1]["deleted"], true, "{}", looks[1]);
    assert!(
        looks[1]["next"].as_str().unwrap().contains("deleted"),
        "{}",
        looks[1]
    );
    // A read: no control is claimed for it.
    assert!(
        core.sent()
            .iter()
            .all(|(_, p, _)| p != "/api/control/claim")
    );
}

/// 3b: `save_look` from a card or from ingredients sends the agent and answers short; both or neither is refused
/// before the core; a name that exists says to pass overwrite.
#[tokio::test]
async fn save_look_from_a_card_or_from_ingredients() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "save_look",
            args(json!({"name": "Neon", "from": {"asset": "a1"}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["version"]),
        (&json!("neon"), &json!(1)),
        "{v}"
    );
    assert!(v["next"].as_str().unwrap().contains("generate"), "{v}");
    assert!(v.get("at").is_none(), "{v}");
    let b = sent_body(&core, "/api/looks");
    assert_eq!(b["from"], json!({"asset": "a1"}));
    assert_eq!(b["name"], "Neon");
    assert_eq!(b["actor"], json!({"kind": "agent", "name": "Claude"}));
    assert!(b.get("overwrite").is_none(), "{b}");

    let core = FakeCore::default();
    let ing = json!({"name": "Ink", "model": "sdxl", "addons": [{"id": "a-sdxl", "strength": 0.5}],
        "style": {"before": "ink drawing"}, "references": ["a1", {"asset": "a2", "addon": "a-ip"}],
        "defaults": {"steps": 20}, "overwrite": true});
    let r = s.call(&core, "save_look", args(ing.clone())).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let b = sent_body(&core, "/api/looks");
    for k in [
        "name",
        "model",
        "addons",
        "style",
        "references",
        "defaults",
        "overwrite",
    ] {
        assert_eq!(b[k], ing[k], "{k}: {b}");
    }

    // Both, or neither: refused here, nothing sent.
    let core = FakeCore::default();
    for bad in [
        json!({"name": "x", "from": {"asset": "a1"}, "model": "sdxl"}),
        json!({"name": "x"}),
    ] {
        let r = s.call(&core, "save_look", args(bad)).await;
        assert_eq!(r.is_error, Some(true), "{r:?}");
        assert!(
            text_of(&r).contains("from") && text_of(&r).contains("model"),
            "{}",
            text_of(&r)
        );
    }
    assert!(core.sent().iter().all(|(_, p, _)| p != "/api/looks"));

    // A name that exists: the core's message, and what to do.
    let core = core_err(
        "/api/looks",
        409,
        "LookExists",
        "A look named Neon is there already.",
    );
    let r = s
        .call(
            &core,
            "save_look",
            args(json!({"name": "Neon", "from": {"asset": "a1"}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    assert!(
        t.contains("there already") && t.contains("overwrite") && t.contains("name"),
        "{t}"
    );

    // A pipeline's result: the core's message, and save_technique as the next step.
    let core = core_err(
        "/api/looks",
        400,
        "PipelineCard",
        "a1 was made by a pipeline.",
    );
    let r = s
        .call(
            &core,
            "save_look",
            args(json!({"name": "Piped", "from": {"asset": "a1"}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    assert!(
        t.contains("made by a pipeline") && t.contains("save_technique with from"),
        "{t}"
    );
}

/// 3b: `update_look` moves this project's pin; each refusal says what to do next.
#[tokio::test]
async fn update_look_sends_the_agent_and_refusals_say_what_next() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(&core, "update_look", args(json!({"look": "neon"})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["version"]),
        (&json!("neon"), &json!(2)),
        "{v}"
    );
    assert_eq!(v["updateAvailable"], false);
    // The model changed: the answer says to tell the user.
    assert!(v["next"].as_str().unwrap().contains("model"), "{v}");
    assert_eq!(
        sent_body(&core, "/api/looks/neon/update")["actor"],
        json!({"kind": "agent", "name": "Claude"})
    );
    for (status, code, needle) in [
        (404, "LookNotFound", "list_looks"),
        (409, "LookDeleted", "save_look"),
        (409, "LookNotPinned", "generate"),
    ] {
        let core = core_err("/api/looks/neon/update", status, code, "core says so.");
        let r = s
            .call(&core, "update_look", args(json!({"look": "neon"})))
            .await;
        assert_eq!(r.is_error, Some(true), "{code}");
        let t = text_of(&r);
        assert!(
            t.contains("core says so.") && t.contains(needle),
            "{code}: {t}"
        );
    }
}

/// 3b: `rename_look` renames a look (its name only, as people do in Settings › Models); a name another look has says
/// to choose another.
#[tokio::test]
async fn rename_look_sends_the_agent_and_refusals_say_what_next() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "rename_look",
            args(json!({"look": "neon", "name": "네온 밤"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["name"], &v["version"]),
        (&json!("neon"), &json!("네온 밤"), &json!(2)),
        "{v}"
    );
    assert!(v["next"].as_str().unwrap().contains("neon"), "{v}");
    assert_eq!(
        sent_body(&core, "/api/looks/neon/rename"),
        json!({"name": "네온 밤", "actor": {"kind": "agent", "name": "Claude"}})
    );
    for (status, code, needle) in [
        (409, "LookExists", "another name"),
        (404, "LookNotFound", "list_looks"),
        (409, "Stopped", "core says so."),
    ] {
        let core = core_err("/api/looks/neon/rename", status, code, "core says so.");
        let r = s
            .call(
                &core,
                "rename_look",
                args(json!({"look": "neon", "name": "Pastel"})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{code}");
        let t = text_of(&r);
        assert!(
            t.contains("core says so.") && t.contains(needle),
            "{code}: {t}"
        );
    }
}

/// 3b: `generate` with a look sends `look` and `withoutMissing`, needs no model, and answers a job a chain step can
/// wait for, with what the look did (pins, notes, notExact, familyChanged) and what to tell the user.
#[tokio::test]
async fn generate_with_a_look_answers_the_job_and_what_the_look_did() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "generate",
            args(json!({"look": "neon", "inputs": {"prompt": "a fox"}, "withoutMissing": true})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let b = sent_body(&core, "/api/generate");
    assert_eq!(b["look"], "neon");
    assert_eq!(b["withoutMissing"], true);
    assert!(b.get("model").is_none(), "no model unless given: {b}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["kind"], &v["state"]),
        (&json!("g1"), &json!("generate"), &json!("queued")),
        "{v}"
    );
    assert!(
        v["next"]
            .as_str()
            .unwrap()
            .contains(r#"get_job({"id": "g1", "waitSec": 60})"#),
        "{v}"
    );
    let look = &v["look"];
    assert_eq!(
        (&look["id"], &look["version"]),
        (&json!("neon"), &json!(2)),
        "{v}"
    );
    assert_eq!(look["without"], json!(["a-ink"]));
    assert_eq!(look["notExact"], json!({"transformer": "q8"}));
    assert_eq!(look["familyChanged"], true);
    assert_eq!(look["droppedDefaults"], json!(["steps"]));
    let say = v["tell"].as_array().unwrap();
    let all = say
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    for needle in [
        "a-ink",
        "not exact",
        "model changed",
        "steps",
        "transformer q8",
    ] {
        assert!(all.contains(needle), "{needle}: {all}");
    }
    // Words, not JSON.
    assert!(!all.contains('{'), "{all}");
    // A model with a look is sent as given (the core refuses a mismatch).
    s.call(
        &core,
        "generate",
        args(json!({"look": "neon", "model": "sdxl", "inputs": {}})),
    )
    .await;
    let bodies: Vec<Value> = core
        .sent()
        .into_iter()
        .filter(|(_, p, _)| p == "/api/generate")
        .filter_map(|(_, _, b)| b)
        .collect();
    assert_eq!(bodies[1]["model"], "sdxl");

    // Without a look a model is needed, and withoutMissing means nothing.
    let core = FakeCore::default();
    let r = s.call(&core, "generate", args(json!({"inputs": {}}))).await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    assert!(
        text_of(&r).contains("model") && text_of(&r).contains("look"),
        "{}",
        text_of(&r)
    );
    let r = s
        .call(
            &core,
            "generate",
            args(json!({"model": "sdxl", "inputs": {}, "withoutMissing": true})),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    assert!(core.sent().iter().all(|(_, p, _)| p != "/api/generate"));
    // withoutMissing: false asks nothing: as if left out.
    let r = s
        .call(
            &core,
            "generate",
            args(json!({"model": "sdxl", "inputs": {}, "withoutMissing": false})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert!(
        sent_body(&core, "/api/generate")
            .get("withoutMissing")
            .is_none()
    );
    // A generation without a look keeps its answer.
    let r = s
        .call(
            &core,
            "generate",
            args(json!({"model": "sdxl", "inputs": {}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
}

/// 3b: each look refusal of `generate` says what to do next.
#[tokio::test]
async fn generate_with_a_look_refusals_say_what_to_do_next() {
    let s = ToolSession::new("external");
    for (status, code, needles) in [
        (404, "LookNotFound", vec!["list_looks"]),
        (409, "LookDeleted", vec!["save_look", "without"]),
        (400, "LookOtherModel", vec!["model", "without the look"]),
        (
            409,
            "ModelNotInstalled",
            vec!["install_model", "find_models"],
        ),
        (
            409,
            "LookAddonMissing",
            vec!["install_addon", "withoutMissing", "user"],
        ),
        (409, "LookPictureMissing", vec!["save_look", "overwrite"]),
    ] {
        let core = core_err("/api/generate", status, code, "core says so.");
        let r = s
            .call(
                &core,
                "generate",
                args(json!({"look": "neon", "inputs": {}})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{code}");
        let t = text_of(&r);
        assert!(t.contains("core says so."), "{code}: {t}");
        for n in needles {
            assert!(t.contains(n), "{code} needs {n}: {t}");
        }
    }
    // The core's message already says what to do: the hint is not said twice (live check, 3b).
    let core = core_err(
        "/api/generate",
        400,
        "LookOtherModel",
        "the look Neon belongs to the model sdxl, not flux: leave model out, or generate without the look.",
    );
    let r = s
        .call(
            &core,
            "generate",
            args(json!({"look": "neon", "model": "flux", "inputs": {}})),
        )
        .await;
    let t = text_of(&r);
    assert_eq!(t.matches("leave model out").count(), 1, "{t}");
}

/// 3b: strict schemas and the lists: list_looks reads, the others edit, none is kept out of a chain; generate's
/// model is optional (a look has its own) and the new keys are typed.
#[test]
fn look_tools_have_strict_schemas_and_places() {
    use ovs_tools::{NOT_IN_A_CHAIN, READ_TOOLS, check_args};
    let bad = |name: &str, v: Value| check_args(name, &args(v)).is_some();
    assert!(!bad("list_looks", json!({})));
    assert!(!bad(
        "save_look",
        json!({"name": "x", "from": {"asset": "a1"}})
    ));
    assert!(!bad(
        "save_look",
        json!({"name": "x", "model": "m", "references": ["a1", {"asset": "a2", "addon": "ip"}],
            "addons": [{"id": "l", "strength": 1}], "style": {"before": "b"}, "defaults": {"steps": 4}, "overwrite": false})
    ));
    assert!(bad("save_look", json!({"from": {"asset": "a1"}})));
    assert!(bad("save_look", json!({"name": "x", "from": {}})));
    assert!(bad(
        "save_look",
        json!({"name": "x", "model": "m", "overwrite": "yes"})
    ));
    assert!(bad(
        "save_look",
        json!({"name": "x", "model": "m", "addons": [{"id": "a", "weight": 1}]})
    ));
    assert!(bad(
        "save_look",
        json!({"name": "x", "model": "m", "style": {"middle": "z"}})
    ));
    assert!(bad(
        "save_look",
        json!({"name": "x", "model": "m", "extra": 1})
    ));
    assert!(!bad("update_look", json!({"look": "neon"})));
    assert!(bad("update_look", json!({})));
    assert!(bad("update_look", json!({"look": "neon", "x": 1})));
    assert!(!bad("rename_look", json!({"look": "neon", "name": "Ink"})));
    assert!(bad("rename_look", json!({"look": "neon"})));
    assert!(bad("rename_look", json!({"look": "neon", "name": ""})));
    assert!(bad(
        "rename_look",
        json!({"look": "neon", "name": "Ink", "x": 1})
    ));
    // One picture per ControlNet and IP-Adapter: at most two references.
    assert!(bad(
        "save_look",
        json!({"name": "x", "model": "m", "references": ["a1", "a2", "a3"]})
    ));
    assert!(!bad(
        "generate",
        json!({"look": "neon", "inputs": {}, "withoutMissing": true})
    ));
    assert!(bad(
        "generate",
        json!({"look": "neon", "inputs": {}, "withoutMissing": "yes"})
    ));
    assert!(bad("generate", json!({"model": "m"})));
    assert!(READ_TOOLS.contains(&"list_looks"));
    for t in ["save_look", "update_look", "rename_look"] {
        assert!(!READ_TOOLS.contains(&t), "{t}");
        assert!(!NOT_IN_A_CHAIN.contains(&t), "{t}");
    }
}

/// 3c: `GET /api/techniques` as the core answers it: a technique the project pins at an older version (its own
/// fields and what is missing for it), one with models and add-ons not installed (not verified), and a deleted one
/// the project still pins.
fn techniques_list() -> Value {
    let photo = json!({"id": "photo", "type": "asset", "label": "Photo", "required": true, "accepts": ["image"]});
    let prompt = json!({"id": "prompt", "type": "text", "label": "Prompt", "required": true});
    json!([
        {"id": "depth-style", "name": "Depth style", "version": 2, "description": "A photo's shape, a new picture",
         "code": "v2-pipeline.py", "inputs": [photo, prompt], "models": ["depth-anything-v2-small", "sdxl"],
         "addons": ["cn-union", "ink"], "preview": "v2-preview.png", "at": 9, "versions": [1, 2], "missing": [],
         "pin": {"version": 1, "models": {"sdxl": {"familyVersion": "abc", "variants": {"unet": "fp16"}}}},
         "updateAvailable": true, "familyChanged": true,
         "pinned": {"id": "depth-style", "name": "Depth style", "version": 1, "code": "v1-pipeline.py",
            "description": "A photo's shape, a new picture",
            "inputs": [photo], "models": ["depth-anything-v2-small", "sdxl"], "addons": ["cn-union"], "at": 3,
            "missing": [
                {"id": "sdxl", "kind": "model", "name": "SDXL", "verified": true},
                {"id": "cn-union", "kind": "addon", "name": "Union", "verified": true}
            ]}},
        {"id": "zoom", "name": "Zoom", "version": 1, "code": "v1-pipeline.py", "inputs": [prompt],
         "models": ["z-image-turbo", "hf--a--b"], "addons": ["hf--x--lora"], "at": 4, "versions": [1],
         "missing": [
            {"id": "hf--a--b", "kind": "model", "name": "b", "verified": false},
            {"id": "hf--x--lora", "kind": "addon", "name": "x", "verified": false}
         ],
         "pin": null, "updateAvailable": false, "familyChanged": false},
        {"id": "gone", "deleted": true, "pin": {"version": 1, "models": {}}, "updateAvailable": false, "familyChanged": false}
    ])
}

/// 3c: `run_pipeline` sends the code, the declared models and add-ons, the inputs, the agent and its run, with no
/// approval step, and answers the job with what to do next (wait, look, keep what worked).
#[tokio::test]
async fn run_pipeline_sends_the_code_and_answers_the_job() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    s.call(&core, "begin_run", args(json!({"description": "x"})))
        .await;
    let code = "def pipeline(kit, inputs):\n    kit.save_image(kit.run('sdxl', {'prompt': 'x'}).image())\n";
    let r = s
        .call(
            &core,
            "run_pipeline",
            args(json!({
                "code": code, "name": "Depth style", "models": ["depth-anything-v2-small", "sdxl"],
                "addons": ["cn-union"], "inputs": {"photo": {"asset": "a1"}, "prompt": "a fox"}
            })),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["kind"], &v["state"]),
        (&json!("p1"), &json!("pipeline"), &json!("queued")),
        "{v}"
    );
    let next = v["next"].as_str().unwrap();
    for n in [
        r#"get_job({"id": "p1", "waitSec": 60})"#,
        "get_frame",
        "pipeline.py line",
        "save_technique",
    ] {
        assert!(next.contains(n), "{n} in {next}");
    }
    let body = sent_body(&core, "/api/pipelines/run");
    assert_eq!(body["code"], code);
    assert_eq!(body["name"], "Depth style");
    assert_eq!(body["models"], json!(["depth-anything-v2-small", "sdxl"]));
    assert_eq!(body["addons"], json!(["cn-union"]));
    assert_eq!(
        body["inputs"],
        json!({"photo": {"asset": "a1"}, "prompt": "a fox"})
    );
    assert_eq!(body["actor"], json!({"kind": "agent", "name": "Claude"}));
    assert_eq!(body["runId"], "r9");
    // No approval: nothing but the run (and the control claim) is sent, after a look at its models' notes.
    assert!(
        core.sent().iter().all(|(_, p, _)| p == "/api/pipelines/run"
            || p == "/api/models"
            || p == "/api/control/claim"
            || p == "/api/runs"),
        "{:?}",
        core.sent()
    );
    // Left out, the optional keys are not sent.
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.call(
        &core,
        "run_pipeline",
        args(json!({"code": code, "models": ["sdxl"]})),
    )
    .await;
    let body = sent_body(&core, "/api/pipelines/run");
    for k in ["name", "addons", "inputs", "runId"] {
        assert!(body.get(k).is_none(), "{k}: {body}");
    }
}

/// 3c: each refusal of `run_pipeline` says what it means and what to do next.
#[tokio::test]
async fn run_pipeline_refusals_say_what_to_do_next() {
    let s = ToolSession::new("external");
    for (status, code, msg, needles) in [
        (
            409,
            "ModelNotInstalled",
            "SDXL is not installed.",
            vec!["install_model", "list_models"],
        ),
        (
            409,
            "AddonMissing",
            "the add-on ink is not installed.",
            vec!["install_addon"],
        ),
        (
            400,
            "AddonDoesNotFit",
            "Ink is not made for any model the pipeline declares.",
            vec!["list_addons"],
        ),
        (
            400,
            "UnknownAsset",
            "inputs name an asset that is not in this project: a9.",
            vec![r#"{"asset": "<id>"}"#, "list_assets"],
        ),
        (
            400,
            "PipelineTooLong",
            "the code is longer than 65536 bytes.",
            vec!["64 KiB"],
        ),
    ] {
        let core = core_err("/api/pipelines/run", status, code, msg);
        let r = s
            .call(
                &core,
                "run_pipeline",
                args(json!({"code": "x", "models": ["sdxl"]})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{code}: {r:?}");
        let t = text_of(&r);
        assert!(t.contains(msg), "{code}: {t}");
        for n in needles {
            assert!(t.contains(n), "{code} needs {n}: {t}");
        }
    }
    // The core's message already names install_model: not said twice.
    let core = core_err(
        "/api/pipelines/run",
        409,
        "ModelNotInstalled",
        "SDXL is not installed: install it first (install_model sdxl, 7 GB).",
    );
    let r = s
        .call(
            &core,
            "run_pipeline",
            args(json!({"code": "x", "models": ["sdxl"]})),
        )
        .await;
    assert_eq!(text_of(&r).matches("install_model").count(), 1, "{r:?}");
}

/// 3c: `list_techniques` is a read; each technique comes short, with the fields of the version this project uses,
/// what is missing here and how to install it, the pin and what to do about it; a deleted pinned one as deleted;
/// with `technique`, only that one and its code.
#[tokio::test]
async fn list_techniques_answers_the_version_in_use_and_what_to_install() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s.call(&core, "list_techniques", args(json!({}))).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let all = v["techniques"].as_array().unwrap();
    assert_eq!(all.len(), 3, "{v}");
    let d = &all[0];
    assert_eq!(
        (&d["id"], &d["name"], &d["version"]),
        (&json!("depth-style"), &json!("Depth style"), &json!(2)),
        "{d}"
    );
    // The project pins version 1: its form, models, add-ons and what it misses are what runs here.
    assert_eq!(d["inputs"].as_array().unwrap().len(), 1, "{d}");
    assert_eq!(d["addons"], json!(["cn-union"]));
    assert_eq!(d["missing"].as_array().unwrap().len(), 2, "{d}");
    assert_eq!(d["versions"], json!([1, 2]));
    assert_eq!(d["pin"]["version"], 1);
    assert_eq!(d["description"], "A photo's shape, a new picture");
    for k in ["code", "preview", "at", "pinned", "from"] {
        assert!(d.get(k).is_none(), "{k}: {d}");
    }
    let next = d["next"].as_str().unwrap();
    for n in [
        "version 1",
        "version 2",
        "update_technique",
        r#"install_model({"id": "sdxl"})"#,
        r#"verified: "cn-union""#,
        "install_addon",
        "tell the user",
    ] {
        assert!(next.contains(n), "{n} in {next}");
    }
    let z = &all[1];
    let next = z["next"].as_str().unwrap();
    assert!(
        next.contains("find_models")
            && next.contains("find_addons")
            && !next.contains("install_model("),
        "not verified: found first, not installed by id: {next}"
    );
    assert_eq!(all[2]["deleted"], true, "{}", all[2]);
    assert!(all[2]["next"].as_str().unwrap().contains("deleted"));
    assert!(
        core.sent()
            .iter()
            .all(|(_, p, _)| p != "/api/control/claim"),
        "a read"
    );
    // One technique, with the code of the version this project uses.
    let core = FakeCore::default();
    let r = s
        .call(
            &core,
            "list_techniques",
            args(json!({"technique": "depth-style"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let all = v["techniques"].as_array().unwrap();
    assert_eq!(all.len(), 1, "{v}");
    assert!(all[0]["code"].as_str().unwrap().starts_with("def pipeline"));
    assert!(
        core.sent()
            .iter()
            .any(|(_, p, _)| p == "/api/techniques/depth-style/code?version=1"),
        "{:?}",
        core.sent()
    );
    let r = s
        .call(&core, "list_techniques", args(json!({"technique": "nope"})))
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    assert!(text_of(&r).contains("list_techniques"), "{r:?}");
}

/// 3c: `save_technique` from a pipeline result's card or from code, models and a form; both or neither is refused
/// before the core; a name that exists says to ask about overwrite.
#[tokio::test]
async fn save_technique_from_a_card_or_from_code() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "save_technique",
            args(json!({"name": "Depth style", "from": {"asset": "a1"}, "description": "d"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["name"], &v["version"]),
        (&json!("depth-style"), &json!("Depth style"), &json!(1))
    );
    assert!(v["next"].as_str().unwrap().contains("run_technique"), "{v}");
    let body = sent_body(&core, "/api/techniques");
    assert_eq!(body["from"], json!({"asset": "a1"}));
    assert_eq!(body["description"], "d");
    assert_eq!(body["actor"], json!({"kind": "agent", "name": "Claude"}));
    for k in ["code", "models", "addons", "inputs", "overwrite"] {
        assert!(body.get(k).is_none(), "{k}: {body}");
    }
    let core = FakeCore::default();
    let form = json!([{"id": "prompt", "type": "text", "label": "Prompt", "required": true}]);
    s.call(
        &core,
        "save_technique",
        args(json!({"name": "Zoom", "code": "def pipeline(kit, inputs): pass", "models": ["z-image-turbo"],
            "addons": [], "inputs": form, "overwrite": true})),
    )
    .await;
    let body = sent_body(&core, "/api/techniques");
    assert_eq!(body["code"], "def pipeline(kit, inputs): pass");
    assert_eq!(body["models"], json!(["z-image-turbo"]));
    assert_eq!(body["inputs"], form);
    assert_eq!(body["overwrite"], true);
    // from with code, and neither: refused before the core.
    for bad in [
        json!({"name": "x", "from": {"asset": "a1"}, "code": "c"}),
        json!({"name": "x"}),
        json!({"name": "x", "code": "c"}),
    ] {
        let core = FakeCore::default();
        let r = s.call(&core, "save_technique", args(bad.clone())).await;
        assert_eq!(r.is_error, Some(true), "{bad}: {r:?}");
        assert!(
            core.sent().iter().all(|(_, p, _)| p != "/api/techniques"),
            "{bad}"
        );
    }
    let core = core_err(
        "/api/techniques",
        409,
        "TechniqueExists",
        "there is a technique named Zoom already.",
    );
    let r = s
        .call(
            &core,
            "save_technique",
            args(json!({"name": "Zoom", "from": {"asset": "a1"}})),
        )
        .await;
    let t = text_of(&r);
    assert!(
        t.contains("there is a technique named Zoom") && t.contains("overwrite: true"),
        "{t}"
    );
    let core = core_err(
        "/api/techniques",
        400,
        "Invalid",
        "from: {asset} was not made by a pipeline (a look keeps a model's settings: save_look)",
    );
    let r = s
        .call(
            &core,
            "save_technique",
            args(json!({"name": "Zoom", "from": {"asset": "a1"}})),
        )
        .await;
    assert!(text_of(&r).contains("not made by a pipeline"), "{r:?}");
    // A card whose code is not its sha256 (changed by hand) says what to do instead.
    let core = core_err(
        "/api/techniques",
        409,
        "CardInvalid",
        "the recipe card of a1 does not match its code.",
    );
    let r = s
        .call(
            &core,
            "save_technique",
            args(json!({"name": "Zoom", "from": {"asset": "a1"}})),
        )
        .await;
    let t = text_of(&r);
    assert!(
        t.contains("does not match") && t.contains("run_pipeline"),
        "{t}"
    );
}

/// 3c: `run_technique` answers the job, the technique (version, pins) and what to tell the user: the pinned version
/// gone, add-ons left out, model parts not exact (per model), a model's code changed.
#[tokio::test]
async fn run_technique_answers_the_job_and_what_to_tell() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    s.call(&core, "begin_run", args(json!({"description": "x"})))
        .await;
    let r = s
        .call(
            &core,
            "run_technique",
            args(
                json!({"technique": "depth-style", "inputs": {"photo": "a1", "prompt": "a fox"},
                "withoutMissing": true}),
            ),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["kind"], &v["state"]),
        (&json!("p2"), &json!("pipeline"), &json!("queued"))
    );
    assert!(v["next"].as_str().unwrap().contains("get_job"), "{v}");
    assert_eq!(v["technique"]["version"], 2);
    let tell = v["tell"].as_array().unwrap();
    let all: Vec<&str> = tell.iter().filter_map(Value::as_str).collect();
    let joined = all.join("\n");
    for n in [
        "no longer kept",
        "ink",
        "sdxl unet fp16",
        "not exact",
        "changed",
    ] {
        assert!(joined.contains(n), "{n} in {joined}");
    }
    let body = sent_body(&core, "/api/techniques/depth-style/run");
    assert_eq!(body["inputs"], json!({"photo": "a1", "prompt": "a fox"}));
    assert_eq!(body["withoutMissing"], true);
    assert_eq!(body["runId"], "r9");
    assert_eq!(body["actor"], json!({"kind": "agent", "name": "Claude"}));
    // A first run pins the version: said in next; nothing to tell.
    let r = s
        .call(&core, "run_technique", args(json!({"technique": "zoom"})))
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert!(v.get("tell").is_none(), "{v}");
    assert!(v["next"].as_str().unwrap().contains("version 1"), "{v}");
    let body = sent_body(&core, "/api/techniques/zoom/run");
    assert!(
        body.get("inputs").is_none() && body.get("withoutMissing").is_none(),
        "{body}"
    );
}

/// 3c: `run_technique`'s refusals say what to do; TechniqueNeedsModels lists each install (read from the list, as
/// the error's own list does not reach the tools), MissingInput names the input.
#[tokio::test]
async fn run_technique_refusals_say_what_to_do_next() {
    let s = ToolSession::new("external");
    let core = core_err(
        "/api/techniques/depth-style/run",
        409,
        "TechniqueNeedsModels",
        "Depth style needs SDXL, Union, not installed here: install them first (install_model, install_addon).",
    );
    let r = s
        .call(
            &core,
            "run_technique",
            args(json!({"technique": "depth-style", "inputs": {"photo": "a1"}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    let t = text_of(&r);
    for n in [
        "Depth style needs SDXL",
        r#"install_model({"id": "sdxl"})"#,
        r#"verified: "cn-union""#,
        "withoutMissing",
    ] {
        assert!(t.contains(n), "{n} in {t}");
    }
    for (status, code, msg, needles) in [
        (
            400,
            "MissingInput",
            "Depth style needs Photo (photo).",
            vec!["inputs.photo", "list_techniques"],
        ),
        (
            404,
            "TechniqueNotFound",
            "there is no technique nope.",
            vec!["list_techniques"],
        ),
        (
            409,
            "TechniqueDeleted",
            "the technique gone this project used was deleted.",
            vec!["save_technique"],
        ),
        (
            409,
            "TechniqueCodeMissing",
            "the code of Depth style (version 1) is missing from its folder.",
            vec!["update_technique"],
        ),
        (
            400,
            "UnknownAsset",
            "a9 is not an asset of this project.",
            vec!["list_assets"],
        ),
    ] {
        let core = core_err("/api/techniques/depth-style/run", status, code, msg);
        let r = s
            .call(
                &core,
                "run_technique",
                args(json!({"technique": "depth-style"})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{code}: {r:?}");
        let t = text_of(&r);
        assert!(t.contains(msg), "{code}: {t}");
        for n in needles {
            assert!(t.contains(n), "{code} needs {n}: {t}");
        }
    }
}

/// 3c: `update_technique` and `rename_technique` send the agent and answer the technique as listed; refusals say
/// what to do.
#[tokio::test]
async fn update_and_rename_technique() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "update_technique",
            args(json!({"technique": "depth-style"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["pin"]["version"], 2, "{v}");
    let next = v["next"].as_str().unwrap();
    // The update's sentence is added to the entry's own next: what the new version still needs is said too.
    assert!(
        next.contains("version 2") && next.contains(r#"verified: "ink""#),
        "{v}"
    );
    let body = sent_body(&core, "/api/techniques/depth-style/update");
    assert_eq!(body["actor"], json!({"kind": "agent", "name": "Claude"}));
    let r = s
        .call(
            &core,
            "rename_technique",
            args(json!({"technique": "depth-style", "name": "Shape style"})),
        )
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        (&v["id"], &v["name"]),
        (&json!("depth-style"), &json!("Shape style"))
    );
    assert!(v["next"].as_str().unwrap().contains("run_technique"), "{v}");
    let body = sent_body(&core, "/api/techniques/depth-style/rename");
    assert_eq!(body["name"], "Shape style");
    let core = core_err(
        "/api/techniques/depth-style/update",
        409,
        "TechniqueNotPinned",
        "this project has not used the technique Depth style yet: its first run uses the newest version.",
    );
    let r = s
        .call(
            &core,
            "update_technique",
            args(json!({"technique": "depth-style"})),
        )
        .await;
    assert!(text_of(&r).contains("run_technique"), "{r:?}");
    let core = core_err(
        "/api/techniques/depth-style/rename",
        409,
        "TechniqueExists",
        "there is a technique named Zoom already.",
    );
    let r = s
        .call(
            &core,
            "rename_technique",
            args(json!({"technique": "depth-style", "name": "Zoom"})),
        )
        .await;
    let t = text_of(&r);
    assert!(
        t.contains("another name") && !t.contains("overwrite"),
        "{t}"
    );
}

/// 3c (live check F2): the technique tools take a technique's name as well as its id (exact, case-insensitive; a live
/// one before a deleted one); a name several have lists them; no tool message names an HTTP route.
#[tokio::test]
async fn technique_tools_take_a_name_as_well_as_an_id() {
    let core = FakeCore::default();
    let mut list = techniques_list();
    let all = list.as_array_mut().unwrap();
    all.push(json!({"id": "zoom-old", "name": "Zoom", "deleted": true, "pin": {"version": 1, "models": {}},
        "updateAvailable": false, "familyChanged": false}));
    for id in ["ink-a", "ink-b"] {
        all.push(
            json!({"id": id, "name": "Ink", "deleted": true, "pin": {"version": 1, "models": {}},
            "updateAvailable": false, "familyChanged": false}),
        );
    }
    *core.techniques.lock().unwrap() = Some(list);
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    for (tool, given, path) in [
        (
            "run_technique",
            "DEPTH STYLE",
            "/api/techniques/depth-style/run",
        ),
        ("run_technique", "zoom", "/api/techniques/zoom/run"),
        ("run_technique", " Zoom ", "/api/techniques/zoom/run"),
        (
            "update_technique",
            "Depth Style",
            "/api/techniques/depth-style/update",
        ),
    ] {
        let r = s.call(&core, tool, args(json!({"technique": given}))).await;
        assert_ne!(r.is_error, Some(true), "{tool} {given}: {r:?}");
        assert!(
            core.sent().iter().any(|(m, p, _)| m == "POST" && p == path),
            "{tool} {given}: {:?}",
            core.sent()
        );
    }
    let r = s
        .call(
            &core,
            "rename_technique",
            args(json!({"technique": "depth style", "name": "Shape style"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        sent_body(&core, "/api/techniques/depth-style/rename")["name"],
        "Shape style"
    );
    let r = s
        .call(
            &core,
            "list_techniques",
            args(json!({"technique": "Depth style"})),
        )
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["techniques"][0]["id"], "depth-style", "{v}");

    // A name several techniques had: listed, nothing run.
    let before = core.sent().len();
    let r = s
        .call(&core, "run_technique", args(json!({"technique": "ink"})))
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    let t = text_of(&r);
    assert!(t.contains("ink-a") && t.contains("ink-b"), "{t}");
    assert!(!t.contains("/api/"), "{t}");
    assert!(
        core.sent()[before..]
            .iter()
            .all(|(m, p, _)| m == "GET" || !p.starts_with("/api/techniques")),
        "{:?}",
        core.sent()
    );

    // Neither an id nor a name: the core's refusal, with no route in it.
    let core = core_err(
        "/api/techniques/Depth%20relight/run",
        404,
        "TechniqueNotFound",
        "there is no technique Depth relight.",
    );
    let r = s
        .call(
            &core,
            "run_technique",
            args(json!({"technique": "Depth relight"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    let t = text_of(&r);
    assert!(t.contains("list_techniques") && !t.contains("/api/"), "{t}");
}

/// 3c: Make again of a technique's result passes on the per-model notExact and the technique, and says when the
/// version that made it is gone.
#[tokio::test]
async fn make_again_of_a_technique_result_says_the_version_and_per_model_parts() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "make_again",
            args(json!({"asset": "t1", "mode": "exact", "allowNotExact": true})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["notExact"], json!({"sdxl": {"unet": "q8"}}), "{v}");
    assert_eq!(v["technique"]["note"], "versionGone", "{v}");
    let tell = v["tell"].as_array().unwrap();
    assert!(
        tell.iter()
            .any(|t| t.as_str().unwrap().contains("no longer kept")),
        "{v}"
    );
    // A card changed by hand cannot be made again: said, with what to do instead.
    let core = core_err(
        "/api/recipes/again",
        409,
        "CardInvalid",
        "the recipe card of t1 does not match its code.",
    );
    let r = s
        .call(
            &core,
            "make_again",
            args(json!({"asset": "t1", "mode": "exact"})),
        )
        .await;
    let t = text_of(&r);
    assert!(
        t.contains("does not match")
            && t.contains("cannot be made again")
            && t.contains("run_pipeline"),
        "{t}"
    );
}

/// 3c: strict schemas and the tools' places: list_techniques reads; run_pipeline and run_technique are not chain
/// steps (and say so); a misspelt key is refused.
#[tokio::test]
async fn technique_tools_have_strict_schemas_and_places() {
    use ovs_tools::{NOT_IN_A_CHAIN, READ_TOOLS, check_args};
    let bad = |name: &str, v: Value| check_args(name, &args(v)).is_some();
    assert!(!bad(
        "run_pipeline",
        json!({"code": "c", "models": ["m"], "addons": ["a"], "inputs": {"x": 1}, "name": "n"})
    ));
    assert!(bad("run_pipeline", json!({"code": "c"})));
    assert!(bad("run_pipeline", json!({"code": "c", "models": []})));
    assert!(bad("run_pipeline", json!({"code": "", "models": ["m"]})));
    assert!(bad(
        "run_pipeline",
        json!({"code": "c", "models": ["m"], "addon": ["a"]})
    ));
    assert!(!bad("list_techniques", json!({})));
    assert!(bad("list_techniques", json!({"x": 1})));
    assert!(!bad(
        "save_technique",
        json!({"name": "x", "code": "c", "models": ["m"], "inputs": [
            {"id": "photo", "type": "asset", "label": "Photo", "required": true, "accepts": ["image"]},
            {"id": "steps", "type": "integer", "label": "Steps", "default": 4, "min": 1, "max": 50, "hint": "h"},
            {"id": "mood", "type": "choice", "label": "Mood", "options": ["a", "b"]}
        ]})
    ));
    assert!(bad(
        "save_technique",
        json!({"name": "x", "code": "c", "models": ["m"], "inputs": [{"id": "p", "type": "text", "label": "P", "kind": "x"}]})
    ));
    assert!(bad(
        "save_technique",
        json!({"name": "x", "code": "c", "models": ["m"], "inputs": [{"id": "p", "type": "picture", "label": "P"}]})
    ));
    assert!(bad(
        "save_technique",
        json!({"name": "x", "from": {"asset": "a1", "x": 1}})
    ));
    assert!(bad(
        "save_technique",
        json!({"name": "x", "frm": {"asset": "a1"}})
    ));
    assert!(!bad(
        "run_technique",
        json!({"technique": "t", "inputs": {"photo": "a1"}, "withoutMissing": true})
    ));
    assert!(bad("run_technique", json!({"inputs": {}})));
    assert!(bad(
        "run_technique",
        json!({"technique": "t", "withoutmissing": true})
    ));
    assert!(!bad("update_technique", json!({"technique": "t"})));
    assert!(bad("update_technique", json!({"technique": "t", "x": 1})));
    assert!(!bad(
        "rename_technique",
        json!({"technique": "t", "name": "n"})
    ));
    assert!(bad("rename_technique", json!({"technique": "t"})));
    assert!(READ_TOOLS.contains(&"list_techniques"));
    for t in [
        "run_pipeline",
        "save_technique",
        "run_technique",
        "update_technique",
        "rename_technique",
    ] {
        assert!(!READ_TOOLS.contains(&t), "{t}");
    }
    for t in ["run_pipeline", "run_technique"] {
        assert!(NOT_IN_A_CHAIN.contains(&t), "{t}");
    }
    for t in ["save_technique", "update_technique", "rename_technique"] {
        assert!(!NOT_IN_A_CHAIN.contains(&t), "{t}");
    }
    let core = FakeCore::default();
    let chain = ToolSession::new("external").with_run("r1".into());
    for (t, a) in [
        ("run_pipeline", json!({"code": "c", "models": ["m"]})),
        ("run_technique", json!({"technique": "t"})),
    ] {
        let r = chain.call(&core, t, args(a)).await;
        assert_eq!(r.is_error, Some(true), "{t}");
        assert!(text_of(&r).contains("cannot be a step of a chain"), "{t}");
    }
}

// --- spec 2026-12-12-hide-track-blur-area ---------------------------------------------------------------------

/// V1 with a clip over 0..3 s, A1, CC, and V2 with a clip over 0..1 s (30 fps).
fn timeline() -> FakeCore {
    let core = FakeCore::default();
    *core.sequence.lock().unwrap() = Some(json!({"id": "s1", "tracks": [
        {"id": "tv1", "kind": "video", "name": "V1", "muted": false, "items": [
            {"id": "c1", "type": "clip", "start": 0, "in": 0, "out": 90, "version": 1}]},
        {"id": "ta1", "kind": "audio", "name": "A1", "muted": false, "items": []},
        {"id": "tcc", "kind": "caption", "name": "CC", "muted": false, "items": []},
        {"id": "tv2", "kind": "video", "name": "V2", "muted": false, "items": [
            {"id": "c2", "type": "clip", "start": 0, "in": 0, "out": 30, "version": 1}]}
    ]}));
    core
}

#[tokio::test]
async fn set_track_hides_or_mutes_a_track_by_name() {
    let core = timeline();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_track",
            args(json!({"track": "cc", "hidden": true})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        core.ops_bodies()[0]["ops"],
        json!([{"op": "setTrack", "sequence": "s1", "track": "tcc", "patch": {"muted": true}}])
    );
    s.call(
        &core,
        "set_track",
        args(json!({"track": "ta1", "muted": false})),
    )
    .await;
    assert_eq!(
        core.ops_bodies()[1]["ops"][0]["patch"],
        json!({"muted": false})
    );
    for bad in [
        json!({"track": "CC"}),
        json!({"track": "CC", "hidden": true, "muted": false}),
    ] {
        let r = s.call(&core, "set_track", args(bad.clone())).await;
        assert_eq!(r.is_error, Some(true), "{bad}");
    }
    let r = s
        .call(
            &core,
            "set_track",
            args(json!({"track": "nope", "hidden": true})),
        )
        .await;
    assert!(text_of(&r).contains("not found"), "{}", text_of(&r));
    assert_eq!(core.ops_bodies().len(), 2);
}

#[tokio::test]
async fn add_blur_goes_on_the_first_free_video_track_above_the_pictures() {
    let core = timeline();
    let s = ToolSession::new("external");
    let region = json!({"x": 10, "y": 20, "w": 300, "h": 40});
    // 1..3 s: V2 is free there, and above V1's picture.
    let r = s
        .call(
            &core,
            "add_blur",
            args(json!({"region": region, "startSec": 1, "durationSec": 2})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        core.ops_bodies()[0]["ops"],
        json!([{"op": "addItem", "sequence": "s1", "track": "tv2", "item": {
            "type": "blur", "start": 30, "duration": 60, "region": region, "kind": "blur", "strength": 20}}])
    );
    // 0..1 s: V2 has a picture there, so a new track in front of it.
    s.call(
        &core,
        "add_blur",
        args(json!({"region": region, "startSec": 0, "durationSec": 1, "kind": "pixelate", "strength": 8})),
    )
    .await;
    let ops = &core.ops_bodies()[1]["ops"];
    assert_eq!(ops[0]["op"], "addTrack");
    assert_eq!(ops[0]["kind"], "video");
    assert_eq!(ops[0]["name"], "Blur");
    let item = ops.as_array().unwrap().last().unwrap();
    assert_eq!(item["track"], ops[0]["id"]);
    assert_eq!(item["item"]["kind"], "pixelate");
    assert_eq!(item["item"]["strength"], 8);
    // A track given by name.
    s.call(
        &core,
        "add_blur",
        args(json!({"region": region, "startSec": 5, "durationSec": 1, "track": "V1"})),
    )
    .await;
    assert_eq!(core.ops_bodies()[2]["ops"][0]["track"], "tv1");
}

#[tokio::test]
async fn add_adjustment_goes_where_a_blur_goes_and_carries_its_colour() {
    let core = timeline();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "add_adjustment",
            args(json!({"startSec": 1, "durationSec": 2, "color": {"exposure": 0.5}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        core.ops_bodies()[0]["ops"],
        json!([{"op": "addItem", "sequence": "s1", "track": "tv2", "item": {
            "type": "adjustment", "start": 30, "duration": 60, "color": {"exposure": 0.5}}}])
    );
    s.call(
        &core,
        "add_adjustment",
        args(json!({"startSec": 0, "durationSec": 1})),
    )
    .await;
    let ops = &core.ops_bodies()[1]["ops"];
    assert_eq!(ops[0]["name"], "Adjustment");
    assert_eq!(
        ops.as_array().unwrap().last().unwrap()["item"],
        json!({"type": "adjustment", "start": 0, "duration": 30})
    );
}

/// A timeline whose item c1 is this.
fn item_core(item: Value) -> FakeCore {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(item);
    core
}

#[tokio::test]
async fn set_chroma_key_fills_in_a_new_key_and_changes_only_what_it_is_given() {
    let core = item_core(clip_json(0, 0));
    let s = ToolSession::new("external");
    let r = s
        .call(&core, "set_chroma_key", args(json!({"item": "c1"})))
        .await;
    assert_eq!(r.is_error, Some(true), "a new key needs its colour");
    s.call(
        &core,
        "set_chroma_key",
        args(json!({"item": "c1", "color": "#1ec832", "spill": 1})),
    )
    .await;
    assert_eq!(
        patch_of(&core),
        json!({"op": "setItem", "sequence": "s1", "item": "c1", "expect": 4,
            "patch": {"chroma": {"color": "#1ec832", "range": 0.4, "edge": 0.2, "spill": 1}}})
    );
    let mut keyed = clip_json(0, 0);
    keyed["chroma"] = json!({"color": "#1ec832", "range": 0.25, "edge": 0.5, "spill": 0.75});
    let core = item_core(keyed);
    let s = ToolSession::new("external");
    s.call(
        &core,
        "set_chroma_key",
        args(json!({"item": "c1", "edge": 0.125})),
    )
    .await;
    assert_eq!(
        patch_of(&core)["patch"],
        json!({"chroma": {"color": "#1ec832", "range": 0.25, "edge": 0.125, "spill": 0.75}})
    );
    s.call(
        &core,
        "set_chroma_key",
        args(json!({"item": "c1", "remove": true})),
    )
    .await;
    assert_eq!(patch_of(&core)["patch"], json!({"chroma": null}));
    let core = item_core(scene_json(0, 0));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_chroma_key",
            args(json!({"item": "c1", "color": "#1ec832"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "a scene has no key");
}

#[tokio::test]
async fn set_shape_masks_names_the_shapes_and_keeps_keys_on_the_footage() {
    let core = item_core(clip_json(30, 100));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_shape_masks",
            args(json!({"item": "c1", "shapes": [
                {"kind": "ellipse", "x": [{"atSec": 1, "value": 0}, {"atSec": 2, "value": 50, "ease": "inOut"}],
                 "y": 0, "w": 100, "h": 80, "feather": 10, "invert": false},
                {"id": "sky", "kind": "rect", "x": 0, "y": 0, "w": 10, "h": 10, "invert": true}]})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        patch_of(&core)["patch"],
        json!({"shapes": [
            {"id": "m1", "kind": "ellipse", "x": {"keys": [{"f": 100, "v": 0.0}, {"f": 130, "v": 50.0, "ease": "inOut"}]},
             "y": 0, "w": 100, "h": 80, "feather": 10},
            {"id": "sky", "kind": "rect", "x": 0, "y": 0, "w": 10, "h": 10, "invert": true}]})
    );
    s.call(
        &core,
        "set_shape_masks",
        args(json!({"item": "c1", "shapes": []})),
    )
    .await;
    assert_eq!(patch_of(&core)["patch"], json!({"shapes": null}));
}

#[tokio::test]
async fn an_adjustment_clip_takes_colour_keys_and_built_in_looks_only() {
    let adjustment =
        json!({"type": "adjustment", "id": "c1", "start": 30, "version": 4, "duration": 90});
    let core = item_core(adjustment);
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "color.exposure", "keys": [{"atSec": 1, "value": 0}, {"atSec": 2, "value": 1}]})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        patch_of(&core)["patch"],
        json!({"color": {"exposure": {"keys": [{"f": 0, "v": 0.0}, {"f": 30, "v": 1.0}]}}})
    );
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "transform.x", "keys": 5})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "shake"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let effects = &patch_of(&core)["patch"]["effects"];
    assert_eq!(effects[0]["effect"], "shake", "{effects}");
}

#[tokio::test]
async fn set_blur_sends_only_what_it_changes_with_the_seen_version() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_blur",
            args(json!({"item": "b1", "kind": "pixelate", "region": {"x": 0, "y": 0, "w": 5, "h": 6}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        core.ops_bodies()[0]["ops"][0],
        json!({"op": "setItem", "sequence": "s1", "item": "b1", "expect": 4,
            "patch": {"kind": "pixelate", "region": {"x": 0, "y": 0, "w": 5, "h": 6}}})
    );
    let r = s.call(&core, "set_blur", args(json!({"item": "b1"}))).await;
    assert_eq!(r.is_error, Some(true));
}

// --- keyframes and native looks (stage 1) ---

fn clip_json(start: i64, r#in: i64) -> Value {
    json!({"type": "clip", "id": "c1", "start": start, "version": 4, "asset": "a1", "in": r#in, "out": r#in + 300,
        "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}})
}

fn scene_json(start: i64, r#in: i64) -> Value {
    json!({"type": "scene", "id": "c1", "start": start, "version": 4, "duration": 90, "src": "scenes/a.html",
        "in": r#in, "props": {}, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}})
}

fn patch_of(core: &FakeCore) -> Value {
    core.ops_bodies().last().unwrap()["ops"][0].clone()
}

#[tokio::test]
async fn set_keys_turns_seconds_into_source_frames() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(30, 60));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_keys",
            args(
                json!({"item": "c1", "property": "transform.scale", "keys": [
                {"atSec": 3, "value": 1.5, "ease": "out"}, {"atSec": 2, "value": 1}]}),
            ),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    // atSec 2 -> in 60 + round(2*30) - start 30 = 90; atSec 3 -> 120; sorted.
    assert_eq!(
        patch_of(&core),
        json!({"op": "setItem", "sequence": "s1", "item": "c1", "expect": 4, "patch": {"transform": {"scale":
            {"keys": [{"f": 90, "v": 1.0}, {"f": 120, "v": 1.5, "ease": "out"}]}}}})
    );
}

#[tokio::test]
async fn set_keys_takes_named_curves_and_handles() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(30, 60));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "transform.x", "keys": [
                {"atSec": 1, "value": 0, "ease": "overshoot"},
                {"atSec": 2, "value": 100, "ease": "bezier", "out": {"x": 0.5, "value": 20}},
                {"atSec": 3, "value": 100, "in": {"x": 0.25, "value": -5}, "ease": "smooth"}]})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        patch_of(&core)["patch"]["transform"]["x"]["keys"],
        json!([
            {"f": 60, "v": 0.0, "ease": "bezier", "out": {"x": 0.3, "v": 0.0}},
            {"f": 90, "v": 100.0, "ease": "bezier", "in": {"x": 0.6, "v": 50.0}, "out": {"x": 0.5, "v": 20.0}},
            {"f": 120, "v": 100.0, "in": {"x": 0.25, "v": -5.0}}
        ])
    );
}

#[tokio::test]
async fn set_keys_on_a_scene_counts_in_scene_frames_and_colour_goes_on_a_clip() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(0, 0));
    let s = ToolSession::new("external");
    s.call(
        &core,
        "set_keys",
        args(json!({"item": "c1", "property": "color.exposure", "keys": [{"atSec": 0, "value": 0}, {"atSec": 1, "value": -1}]})),
    )
    .await;
    assert_eq!(
        patch_of(&core)["patch"],
        json!({"color": {"exposure": {"keys": [{"f": 0, "v": 0.0}, {"f": 30, "v": -1.0}]}}})
    );
    s.call(
        &core,
        "set_keys",
        args(json!({"item": "c1", "property": "volumeDb", "keys": [{"atSec": 1, "value": -6}]})),
    )
    .await;
    assert_eq!(
        patch_of(&core)["patch"],
        json!({"volumeDb": {"keys": [{"f": 30, "v": -6.0}]}})
    );
    // A scene trimmed at its start (in 20): second 1 at start 10 is scene frame 20 + 30 - 10.
    *core.item.lock().unwrap() = Some(scene_json(10, 20));
    s.call(
        &core,
        "set_keys",
        args(json!({"item": "c1", "property": "transform.x", "keys": [{"atSec": 1, "value": 5}]})),
    )
    .await;
    assert_eq!(
        patch_of(&core)["patch"],
        json!({"transform": {"x": {"keys": [{"f": 40, "v": 5.0}]}}})
    );
}

#[tokio::test]
async fn set_keys_refuses_a_property_that_is_not_keyable() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(0, 0));
    let s = ToolSession::new("external");
    for property in ["in", "x.out", "transform.flipX", "color.lut", "start"] {
        let r = s
            .call(
                &core,
                "set_keys",
                args(json!({"item": "c1", "property": property, "keys": 5})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{property}: {r:?}");
        let t = text_of(&r);
        assert!(
            t.contains(property) && t.contains("transform.cropBottom") && t.contains("volumeDb"),
            "{t}"
        );
    }
    // Nothing was sent: the clip is not trimmed.
    assert!(core.ops_bodies().is_empty());
}

#[tokio::test]
async fn set_keys_with_a_number_clears_keys() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(0, 0));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "transform.opacity", "keys": 0.5})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        patch_of(&core)["patch"],
        json!({"transform": {"opacity": 0.5}})
    );
}

#[tokio::test]
async fn set_keys_refuses_two_keys_on_one_frame() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(0, 0));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "transform.x", "keys": [
                {"atSec": 1, "value": 1}, {"atSec": 1.01, "value": 2}]})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let text = format!("{r:?}");
    assert!(
        text.contains('1') && text.contains("1.01") && text.contains("frame"),
        "{text}"
    );
    assert!(core.ops_bodies().is_empty());
}

#[tokio::test]
async fn set_keys_refuses_colour_on_a_scene() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(scene_json(0, 0));
    let s = ToolSession::new("external");
    for p in ["color.contrast", "volumeDb"] {
        let r = s
            .call(
                &core,
                "set_keys",
                args(json!({"item": "c1", "property": p, "keys": 0.2})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{p}");
    }
    assert!(core.ops_bodies().is_empty());
}

#[tokio::test]
async fn set_transform_sets_crop_and_blend() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_transform",
            args(json!({"item": "c1", "cropLeft": 0.1, "scaleX": 1.2, "anchorY": -40, "flipX": true, "blend": "screen"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        patch_of(&core)["patch"],
        json!({"transform": {"scaleX": 1.2, "anchorY": -40, "cropLeft": 0.1, "flipX": true, "blend": "screen"}})
    );
    let r = s
        .call(
            &core,
            "set_transform",
            args(json!({"item": "c1", "blend": "overlay"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
}

#[tokio::test]
async fn add_effect_writes_channels_and_set_effect_rewrites_them() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(30, 60));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "zoomPunch", "settings": {"atSec": 2, "lengthSec": 0.5, "strength": 0.3}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let patch = patch_of(&core)["patch"].clone();
    let fx = &patch["effects"][0];
    assert_eq!(fx["effect"], "zoomPunch");
    assert_eq!(fx["on"], true);
    assert_eq!(fx["settings"]["at"], 90);
    assert_eq!(fx["settings"]["length"], 15);
    assert_eq!(fx["settings"]["strength"], 0.3);
    assert!(fx["id"].as_str().is_some_and(|i| !i.is_empty()));
    assert_eq!(fx["channels"]["scale"][0]["f"], 90);
    // Defaults: no settings -> the clip's first frame (in 60) and the preset's own length.
    s.call(
        &core,
        "add_effect",
        args(json!({"item": "c1", "effect": "flash"})),
    )
    .await;
    let fx = patch_of(&core)["patch"]["effects"][0].clone();
    assert_eq!(fx["settings"]["at"], 60);
    assert_eq!(fx["settings"]["color"], "#ffffff");
    assert!(fx["channels"]["wash"].is_array());
    // set_effect: new settings are merged and the channels worked out again.
    let mut clip = clip_json(30, 60);
    clip["effects"] = json!([fx.clone()]);
    *core.item.lock().unwrap() = Some(clip);
    let id = fx["id"].as_str().unwrap();
    let r = s
        .call(&core, "set_effect", args(json!({"item": "c1", "id": id, "settings": {"color": "#ff0000", "strength": 0.5}, "on": false})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let ne = patch_of(&core)["patch"]["effects"][0].clone();
    assert_eq!(ne["id"], id);
    assert_eq!(ne["on"], false);
    assert_eq!(ne["settings"]["color"], "#ff0000");
    assert_eq!(ne["settings"]["at"], 60);
    assert_ne!(ne["channels"], fx["channels"]);
    let r = s
        .call(
            &core,
            "set_effect",
            args(json!({"item": "c1", "id": "nope", "on": true})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "shake", "settings": {"strength": 900}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
}

#[tokio::test]
async fn remove_effect_takes_it_off() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    *core.item.lock().unwrap() = Some(clip_json(0, 0));
    s.call(
        &core,
        "add_effect",
        args(json!({"item": "c1", "effect": "pushIn"})),
    )
    .await;
    s.call(
        &core,
        "add_effect",
        args(json!({"item": "c1", "effect": "shake"})),
    )
    .await;
    let a = patch_of(&core)["patch"]["effects"][0].clone();
    let mut clip = clip_json(0, 0);
    clip["effects"] = json!([a.clone(), {"id": "fxkeep", "effect": "flash", "on": true,
        "settings": {"at": 0, "length": 9, "strength": 1, "color": "#ffffff"}, "channels": {"wash": []}}]);
    *core.item.lock().unwrap() = Some(clip);
    let r = s
        .call(
            &core,
            "remove_effect",
            args(json!({"item": "c1", "id": a["id"]})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let list = patch_of(&core)["patch"]["effects"].clone();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], "fxkeep");
    let r = s
        .call(
            &core,
            "remove_effect",
            args(json!({"item": "c1", "id": "gone"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
}

// --- effect pages (stage 3) ---

/// `clip_json` with a vignette page effect `fxv` at its defaults.
fn clip_with_vignette(start: i64, r#in: i64) -> Value {
    let mut clip = clip_json(start, r#in);
    clip["effects"] = json!([{"id": "fxv", "effect": "effects/vignette.html", "on": true,
        "settings": {"amount": 0.4, "softness": 0.5, "color": "#000000"}}]);
    clip
}

fn sent_to(core: &FakeCore, path: &str) -> Vec<(String, Option<Value>)> {
    core.sent()
        .into_iter()
        .filter(|(_, p, _)| p == path)
        .map(|(m, _, b)| (m, b))
        .collect()
}

#[tokio::test]
async fn add_effect_of_a_built_in_page_copies_it_then_adds_it_with_its_defaults() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(30, 60));
    let s = ToolSession::new("external");
    // A run that is not open is refused before anything is copied.
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "builtin:vignette", "runId": "r1"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(sent_to(&core, "/api/effects/use").is_empty());
    s.call(&core, "begin_run", args(json!({"description": "x"})))
        .await;
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "builtin:vignette", "runId": "r9"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(core.ops_bodies().last().unwrap()["runId"], "r9");
    // Copied first, as the agent (no runId: the effect routes refuse keys they do not know).
    let used = sent_to(&core, "/api/effects/use");
    assert_eq!(used.len(), 1);
    assert_eq!(
        used[0].1,
        Some(json!({"use": "builtin:vignette", "actor": {"kind": "agent", "name": "agent"}}))
    );
    let fx = patch_of(&core)["patch"]["effects"][0].clone();
    assert_eq!(fx["effect"], "effects/vignette.html");
    assert_eq!(fx["on"], true);
    assert_eq!(
        fx["settings"],
        json!({"amount": 0.4, "softness": 0.5, "color": "#000000"})
    );
    assert!(fx.get("channels").is_none(), "{fx}");
    let id = fx["id"].as_str().unwrap();
    let last = r.content.last().unwrap().as_text().unwrap().text.clone();
    assert_eq!(
        serde_json::from_str::<Value>(&last).unwrap(),
        json!({"effect": id, "path": "effects/vignette.html"})
    );
    // Settings given are checked by the header and replace the defaults.
    s.call(
        &core,
        "add_effect",
        args(json!({"item": "c1", "effect": "effects/vignette.html", "settings": {"amount": 0.8, "color": "#ff0000"}})),
    )
    .await;
    assert_eq!(
        patch_of(&core)["patch"]["effects"][0]["settings"],
        json!({"amount": 0.8, "softness": 0.5, "color": "#ff0000"})
    );
    let before = core.ops_bodies().len();
    let copies = sent_to(&core, "/api/effects/use").len();
    for (settings, want) in [
        (json!({"amount": 2}), "0..1"),
        (json!({"color": "red"}), "#rrggbb"),
        (json!({"glow": 1}), "amount, softness, color"),
    ] {
        let r = s
            .call(
                &core,
                "add_effect",
                args(json!({"item": "c1", "effect": "builtin:vignette", "settings": settings})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{settings}");
        assert!(text_of(&r).contains(want), "{}", text_of(&r));
    }
    assert_eq!(core.ops_bodies().len(), before);
    // The settings are checked against the page's header before anything is copied: a refusal leaves no copy.
    assert_eq!(sent_to(&core, "/api/effects/use").len(), copies);
}

#[tokio::test]
async fn add_effect_takes_page_settings_named_like_a_looks_settings() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(0, 0));
    let s = ToolSession::new("external");
    // glitch's speed is 0..30 changes per second and its strength 0..1: not the shake's 1..30 and 1..200 px.
    for speed in [0.5, 0.0] {
        let r = s
            .call(
                &core,
                "add_effect",
                args(json!({"item": "c1", "effect": "builtin:glitch", "settings": {"speed": speed, "strength": 0.2}})),
            )
            .await;
        assert_ne!(r.is_error, Some(true), "{speed}: {r:?}");
        let fx = patch_of(&core)["patch"]["effects"][0].clone();
        assert_eq!(fx["effect"], "effects/glitch.html");
        assert_eq!(fx["settings"]["speed"], json!(speed));
        assert_eq!(fx["settings"]["strength"], json!(0.2));
    }
    // The looks still check their own settings, with a sentence.
    let before = core.ops_bodies().len();
    for (effect, settings, want) in [
        (
            "shake",
            json!({"speed": 50}),
            "speed must be between 1 and 30",
        ),
        (
            "shake",
            json!({"speed": 0.5}),
            "speed must be between 1 and 30",
        ),
        ("shake", json!({"seed": 1.5}), "seed is a whole number"),
        ("shake", json!({"strength": "big"}), "strength is a number"),
        ("flash", json!({"color": true}), "color is a colour #rrggbb"),
        (
            "pushIn",
            json!({"atSec": -1}),
            "atSec is a number of seconds from 0",
        ),
        (
            "zoomPunch",
            json!({"lengthSec": 0}),
            "lengthSec is a number of seconds above 0",
        ),
    ] {
        let r = s
            .call(
                &core,
                "add_effect",
                args(json!({"item": "c1", "effect": effect, "settings": settings})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{effect} {settings}");
        assert!(
            text_of(&r).contains(want),
            "{effect} {settings}: {}",
            text_of(&r)
        );
    }
    assert_eq!(core.ops_bodies().len(), before);
}

#[tokio::test]
async fn add_effect_refuses_what_is_no_effect_and_names_the_ways() {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(clip_json(0, 0));
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "glow"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    for want in [
        "shake",
        "flash",
        "effects/",
        "builtin:",
        "kept:",
        "list_effects",
    ] {
        assert!(t.contains(want), "{want} in {t}");
    }
    assert!(sent_to(&core, "/api/effects/use").is_empty());
    // A page the core does not have: its message.
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "builtin:nope"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("list_effects"), "{}", text_of(&r));
    // A preset setting misspelt is refused, naming the preset's settings.
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "shake", "settings": {"strenght": 5}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("strength"), "{}", text_of(&r));
    assert!(core.ops_bodies().is_empty());
}

#[tokio::test]
async fn effects_go_on_clips_of_video_and_images_only() {
    let s = ToolSession::new("external");
    let mut audio = clip_json(0, 0);
    audio["asset"] = json!("au1");
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(audio.clone());
    for effect in ["builtin:vignette", "shake"] {
        let r = s
            .call(
                &core,
                "add_effect",
                args(json!({"item": "c1", "effect": effect})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{effect}");
        assert!(text_of(&r).contains("sound"), "{}", text_of(&r));
    }
    let mut audio_fx = clip_with_vignette(0, 0);
    audio_fx["asset"] = json!("au1");
    *core.item.lock().unwrap() = Some(audio_fx);
    let r = s
        .call(
            &core,
            "set_effect",
            args(json!({"item": "c1", "id": "fxv", "settings": {"amount": 0.2}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    *core.item.lock().unwrap() = Some(scene_json(0, 0));
    let r = s
        .call(
            &core,
            "add_effect",
            args(json!({"item": "c1", "effect": "builtin:vignette"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("clips"), "{}", text_of(&r));
    // A clip of a picture on an audio track is sound only too (as the render's preflight says), for effects and for
    // keys on a page's setting.
    let core = speed_world(vec![clip_with_vignette(0, 0)]);
    core.sequence.lock().unwrap().as_mut().unwrap()["tracks"][0]["kind"] = json!("audio");
    for (tool, a) in [
        (
            "add_effect",
            json!({"item": "c1", "effect": "builtin:vignette"}),
        ),
        ("add_effect", json!({"item": "c1", "effect": "shake"})),
        (
            "set_effect",
            json!({"item": "c1", "id": "fxv", "on": false}),
        ),
        (
            "set_keys",
            json!({"item": "c1", "property": "effects.fxv.amount", "keys": 0.5}),
        ),
    ] {
        let r = s.call(&core, tool, args(a.clone())).await;
        assert_eq!(r.is_error, Some(true), "{tool} {a}");
        assert!(
            text_of(&r).contains("the clip c1 is sound only: effects go on video and image clips"),
            "{tool}: {}",
            text_of(&r)
        );
    }
    assert!(core.ops_bodies().is_empty());
    assert!(sent_to(&core, "/api/effects/use").is_empty());
}

#[tokio::test]
async fn set_effect_checks_a_page_effects_settings_by_its_header() {
    let core = FakeCore::default();
    let mut clip = clip_with_vignette(30, 60);
    clip["effects"][0]["settings"]["amount"] =
        json!({"keys": [{"f": 60, "v": 0}, {"f": 90, "v": 1}]});
    *core.item.lock().unwrap() = Some(clip);
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_effect",
            args(json!({"item": "c1", "id": "fxv", "settings": {"amount": 3}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("0..1"), "{}", text_of(&r));
    assert!(core.ops_bodies().is_empty());
    // The header is read from the project's page; a plain value replaces that setting's keys.
    let r = s
        .call(
            &core,
            "set_effect",
            args(json!({"item": "c1", "id": "fxv", "settings": {"amount": 0.7, "color": "#102030"}, "on": false})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert!(
        core.sent()
            .iter()
            .any(|(m, p, _)| m == "GET" && p == "/api/effects/source?use=effects%2Fvignette.html")
    );
    let fx = patch_of(&core)["patch"]["effects"][0].clone();
    assert_eq!(
        fx,
        json!({"id": "fxv", "effect": "effects/vignette.html", "on": false,
            "settings": {"amount": 0.7, "softness": 0.5, "color": "#102030"}})
    );
    // Preset settings (atSec, lengthSec) mean nothing to a page.
    let r = s
        .call(
            &core,
            "set_effect",
            args(json!({"item": "c1", "id": "fxv", "settings": {"atSec": 1}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
}

/// The loop write_effect → add_effect → write_effect again with another header → set_effect: the clip keeps the
/// settings it had under the old header (here: `strength`, renamed away; `softness`, now a colour in the old header's
/// place; `amount` 5 and keys at -2 and 3, from a range since narrowed to 0..1). set_effect still works: settings the
/// header no longer declares or whose kind changed are dropped (the page takes its defaults), numbers outside the range
/// are brought inside it, and only what is given is checked.
#[tokio::test]
async fn set_effect_works_after_the_pages_header_changed() {
    let core = FakeCore::default();
    let mut clip = clip_with_vignette(30, 60);
    clip["effects"][0]["settings"] = json!({"strength": 0.3, "amount": 5, "softness": "#ffffff",
        "color": "#000000"});
    *core.item.lock().unwrap() = Some(clip.clone());
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_effect",
            args(json!({"item": "c1", "id": "fxv", "settings": {"color": "#112233"}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{}", text_of(&r));
    assert_eq!(
        patch_of(&core)["patch"]["effects"][0]["settings"],
        json!({"amount": 1, "color": "#112233"})
    );
    // Keys out of the narrowed range are brought inside it, each key's frame and ease kept.
    clip["effects"][0]["settings"] = json!({"amount": {"keys": [{"f": 0, "v": -2}, {"f": 10, "v": 0.5, "ease": "out"},
        {"f": 20, "v": 3}]}, "softness": 0.2});
    *core.item.lock().unwrap() = Some(clip.clone());
    let r = s
        .call(
            &core,
            "set_effect",
            args(json!({"item": "c1", "id": "fxv", "settings": {"softness": 0.6}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{}", text_of(&r));
    assert_eq!(
        patch_of(&core)["patch"]["effects"][0]["settings"],
        json!({"amount": {"keys": [{"f": 0, "v": 0}, {"f": 10, "v": 0.5, "ease": "out"}, {"f": 20, "v": 1}]},
            "softness": 0.6})
    );
    // null clears a setting: the page takes its default.
    let r = s
        .call(
            &core,
            "set_effect",
            args(json!({"item": "c1", "id": "fxv", "settings": {"softness": null}})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{}", text_of(&r));
    assert_eq!(
        patch_of(&core)["patch"]["effects"][0]["settings"],
        json!({"amount": {"keys": [{"f": 0, "v": 0}, {"f": 10, "v": 0.5, "ease": "out"}, {"f": 20, "v": 1}]}})
    );
    // What is given is still checked, a null for a name the page does not have too.
    for bad in [
        json!({"amount": 3}),
        json!({"strength": 0.2}),
        json!({"strength": null}),
    ] {
        let r = s
            .call(
                &core,
                "set_effect",
                args(json!({"item": "c1", "id": "fxv", "settings": bad.clone()})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{bad}");
    }
}

#[tokio::test]
async fn set_keys_on_a_page_effect_setting_writes_keys_at_source_frames() {
    // Half speed: timeline frame 30 + n shows source frame n / 2.
    let slow = with_fields(
        video_clip("c1", 30, 0, 60),
        json!({"speed": 0.5, "speedFrom": 0, "duration": 120,
            "effects": [{"id": "fxv", "effect": "effects/vignette.html", "on": true,
                "settings": {"amount": 0.4, "softness": 0.5, "color": "#000000"}}]}),
    );
    let core = speed_world(vec![slow]);
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_keys",
            args(
                json!({"item": "c1", "property": "effects.fxv.amount", "keys": [
                {"atSec": 3, "value": 1, "ease": "out"}, {"atSec": 2, "value": 0}]}),
            ),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    // 2 s = timeline frame 60 = 30 frames into the clip = source frame 15; 3 s = 60 frames in = source frame 30.
    let fx = patch_of(&core)["patch"]["effects"][0].clone();
    assert_eq!(
        fx["settings"],
        json!({"amount": {"keys": [{"f": 15, "v": 0.0}, {"f": 30, "v": 1.0, "ease": "out"}]},
            "softness": 0.5, "color": "#000000"})
    );
    // A key outside the setting's range is refused with the range.
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "effects.fxv.amount", "keys": [{"atSec": 2, "value": 5}]})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("0..1"), "{}", text_of(&r));
    // Only number settings take keys.
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "effects.fxv.color", "keys": [{"atSec": 2, "value": 1}]})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("number"), "{}", text_of(&r));
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "effects.nope.amount", "keys": 1})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("fxv"), "{}", text_of(&r));
}

#[tokio::test]
async fn set_keys_refuses_keys_on_a_preset_effects_settings() {
    let core = FakeCore::default();
    let mut clip = clip_json(0, 0);
    clip["effects"] = json!([{"id": "fxs", "effect": "shake", "on": true,
        "settings": {"at": 0, "length": 15, "strength": 20, "speed": 12, "seed": 1}, "channels": {}}]);
    *core.item.lock().unwrap() = Some(clip);
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "effects.fxs.strength", "keys": [{"atSec": 0, "value": 30}]})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    assert!(t.contains("shake") && t.contains("set_effect"), "{t}");
    assert!(core.ops_bodies().is_empty());
}

#[tokio::test]
async fn write_effect_checks_the_header_line_then_writes_as_the_agent() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "write_effect",
            args(json!({"path": "glow", "source": "<!doctype html><script>ovs.shader({glsl: ''})</script>"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(
        text_of(&r).contains(ovs_project::effect_page::HEADER_FORM),
        "{}",
        text_of(&r)
    );
    assert!(sent_to(&core, "/api/effects/write").is_empty());
    let source = "<!-- ovs-effect: {\"title\": \"Glow\", \"about\": \"\", \"settings\": []} -->\n<script></script>";
    let r = s
        .call(
            &core,
            "write_effect",
            args(json!({"path": "glow", "source": source})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        sent_to(&core, "/api/effects/write")[0].1,
        Some(
            json!({"path": "glow", "source": source, "actor": {"kind": "agent", "name": "agent"}})
        )
    );
    let a = answer(&r);
    assert_eq!(a["path"], "effects/glow.html");
    assert_eq!(a["version"], "v7");
    assert!(a["next"].as_str().is_some_and(|n| n.contains("add_effect")));
    // Its description says what it answers and that it writes the page only (no other files).
    let tool = ovs_tools::TOOLS_JSON
        .iter()
        .find(|t| t["name"] == "write_effect")
        .unwrap();
    let d = tool["description"].as_str().unwrap();
    assert!(d.contains("{path, version, next}"), "{d}");
    assert!(d.contains("only the page"), "{d}");
    assert!(!d.contains("files of its own"), "{d}");
}

#[tokio::test]
async fn list_effects_and_keep_effect_reach_the_effect_routes() {
    let core = FakeCore::default();
    let s = ToolSession::new("external");
    let r = s.call(&core, "list_effects", args(json!({}))).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(answer(&r)["builtin"][0]["use"], "builtin:vignette");
    // A read: it never claims control.
    assert!(sent_to(&core, "/api/control/claim").is_empty());
    let r = s
        .call(
            &core,
            "list_effects",
            args(json!({"name": "builtin:vignette"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(answer(&r)["source"], VIGNETTE);
    let r = s
        .call(&core, "list_effects", args(json!({"name": "builtin:nope"})))
        .await;
    assert_eq!(r.is_error, Some(true));
    let r = s
        .call(
            &core,
            "keep_effect",
            args(json!({"path": "effects/glow.html"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        sent_to(&core, "/api/effects/keep")[0].1,
        Some(json!({"path": "effects/glow.html", "actor": {"kind": "agent", "name": "agent"}}))
    );
    assert_eq!(answer(&r)["use"], "kept:glow");
}

// --- clip speed (stage 2) ---

fn video_clip(id: &str, start: i64, r#in: i64, out: i64) -> Value {
    json!({"type": "clip", "id": id, "start": start, "version": 4, "asset": "v1", "in": r#in, "out": out,
        "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}})
}

fn with_fields(mut clip: Value, fields: Value) -> Value {
    for (k, v) in fields.as_object().unwrap() {
        clip[k] = v.clone();
    }
    clip
}

/// A sequence with one video track holding `items`, and `items[0]` as the item the tools read.
fn speed_world(items: Vec<Value>) -> FakeCore {
    let core = FakeCore::default();
    *core.item.lock().unwrap() = Some(items[0].clone());
    *core.sequence.lock().unwrap() = Some(json!({"id": "s1", "name": "Main", "tracks": [
        {"id": "tv1", "kind": "video", "name": "V1", "muted": false, "items": items}],
        "markers": [], "comments": []}));
    core
}

/// Runs the last ops the tools sent through the project engine, on the world's sequence with `v1` a 300-frame
/// video, and gives back each item's `[start, end, in, out]` after them by id. The edit must apply.
fn applied(core: &FakeCore) -> std::collections::BTreeMap<String, [i64; 4]> {
    use ovs_project::{ApplyOpts, Item, Project, Sequence, State, apply_json, parse_json};
    let project: Project = parse_json(json!({"schema": 1, "id": "p1", "name": "T", "fps": 30, "width": 1920,
        "height": 1080, "sampleRate": 48000, "mainSequence": "s1", "sequenceIds": ["s1"], "assets": {
        "v1": {"id": "v1", "path": "media/v1.mp4", "kind": "video", "durationFrames": 300, "srcFps": 30,
            "width": 1920, "height": 1080, "hasAudio": true, "vfr": false, "proxy": null, "meta": {}}},
        "settings": {"loudnessLufs": -14}}))
    .expect("project");
    let seq: Sequence =
        parse_json(core.sequence.lock().unwrap().clone().unwrap()).expect("sequence");
    let mut state = State::new(project, vec![seq]);
    let actor = serde_json::from_value(json!({"kind": "agent", "name": "Claude"})).unwrap();
    // The fake core's item versions are its own: the engine checks the timing, not them.
    let mut ops = core.ops_bodies().last().expect("an edit was sent")["ops"].clone();
    for op in ops.as_array_mut().unwrap() {
        op.as_object_mut().unwrap().remove("expect");
    }
    apply_json(
        &mut state,
        &actor,
        ops.as_array().unwrap(),
        ApplyOpts { locks: None },
    )
    .unwrap_or_else(|e| {
        panic!(
            "the engine refused the tool's ops: {}: {}",
            e.code, e.message
        )
    });
    state.sequences["s1"]
        .tracks
        .iter()
        .flat_map(|t| &t.items)
        .filter_map(|i| match i {
            Item::Clip(c) => Some((
                c.id.clone(),
                [
                    c.start,
                    c.start + c.duration.unwrap_or(c.out - c.r#in),
                    c.r#in,
                    c.out,
                ],
            )),
            _ => None,
        })
        .collect()
}

fn answer(r: &ovs_tools::CallToolResult) -> Value {
    serde_json::from_str(&text_of(r)).unwrap_or_else(|e| panic!("{e}: {r:?}"))
}

#[tokio::test]
async fn set_speed_half_doubles_the_length() {
    let core = speed_world(vec![video_clip("c1", 0, 0, 30)]);
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_speed",
            args(json!({"item": "c1", "speed": 0.5})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        patch_of(&core),
        json!({"op": "setItem", "sequence": "s1", "item": "c1", "expect": 4, "patch": {
            "speed": 0.5, "speedFrom": 0, "speedCut": null, "duration": 60}})
    );
    let a = answer(&r);
    assert_eq!(a["lengthSec"], json!(2.0));
    assert!(a.get("shortened").is_none(), "{a}");
    assert!(a.get("rev").is_some());
}

#[tokio::test]
async fn set_speed_makes_it_smooth_or_says_why_not() {
    let core = speed_world(vec![video_clip("c1", 0, 0, 30)]);
    let s = ToolSession::new("external");
    let call = async |a: Value| s.call(&core, "set_speed", args(a)).await;
    let r = call(json!({"item": "c1", "speed": 0.25, "smooth": true})).await;
    assert_eq!(
        sent_to(&core, "/api/smooth")[0].1,
        Some(
            json!({"sequence": "s1", "items": ["c1"], "on": true, "actor": {"kind": "agent", "name": "agent"}})
        )
    );
    let a = answer(&r);
    assert_eq!(
        (&a["lengthSec"], &a["smooth"]["kind"]),
        (&json!(4.0), &json!("smooth"))
    );
    // Only the switch: no edit of the speed.
    let edits = core.ops_bodies().len();
    let r = call(json!({"item": "c1", "smooth": false})).await;
    assert_eq!(answer(&r)["kind"], "smooth");
    assert_eq!(
        sent_to(&core, "/api/smooth")[1].1.as_ref().unwrap()["on"],
        false
    );
    assert_eq!(core.ops_bodies().len(), edits);
    // Without a model the speed is set all the same.
    *core.fail.lock().unwrap() = Some((
        "/api/smooth".into(),
        CoreError {
            status: 409,
            code: "NeedsModel".into(),
            message: "No installed model can do this job (frames-between).".into(),
            item: None,
            link: None,
        },
    ));
    let r = call(json!({"item": "c1", "speed": 0.5, "smooth": true})).await;
    let a = answer(&r);
    assert!(
        r.is_error != Some(true) && a["lengthSec"] == json!(2.0),
        "{a}"
    );
    assert!(
        a["smoothError"]
            .as_str()
            .unwrap()
            .contains("frames-between"),
        "{a}"
    );
    let r = call(json!({"item": "c1", "smooth": true})).await;
    assert_eq!(r.is_error, Some(true));
    let r = call(json!({"item": "c1"})).await;
    assert!(text_of(&r).contains("speed is a number"), "{r:?}");
}

#[tokio::test]
async fn set_speed_into_a_neighbour_stops_at_it() {
    let core = speed_world(vec![
        video_clip("c1", 0, 0, 30),
        video_clip("c2", 45, 0, 30),
    ]);
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_speed",
            args(json!({"item": "c1", "speed": 0.5})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    // 60 frames would run into c2 at 45: the clip ends there, nothing else moves.
    assert_eq!(patch_of(&core)["patch"]["duration"], json!(45));
    assert_eq!(
        core.ops_bodies().last().unwrap()["ops"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let a = answer(&r);
    assert_eq!(a["lengthSec"], json!(1.5));
    assert_eq!(a["shortened"], json!(true));
}

#[tokio::test]
async fn set_speed_keys_land_on_speed_frames() {
    let s = ToolSession::new("external");
    // A clip with no speed: the map starts at the clip, so seconds are frames from its start.
    let core = speed_world(vec![video_clip("c1", 30, 0, 60)]);
    let r = s
        .call(
            &core,
            "set_speed",
            args(json!({"item": "c1", "speed": [{"atSec": 2, "value": 3}, {"atSec": 1, "value": 1, "ease": "in"}]})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        patch_of(&core)["patch"]["speed"],
        json!({"keys": [{"f": 0, "v": 1, "ease": "in"}, {"f": 30, "v": 3}]})
    );
    // A ramp that already skipped 10 speed frames (speedCut) and is edited into another ramp keeps its map:
    // 0 s is speedCut + 0, 1 s is speedCut + 30.
    let ramp = with_fields(
        video_clip("c1", 0, 10, 40),
        json!({"speed": {"keys": [{"f": 0, "v": 1}, {"f": 60, "v": 2}]}, "speedFrom": 0, "speedCut": 10, "duration": 30}),
    );
    let core = speed_world(vec![ramp]);
    let r = s
        .call(
            &core,
            "set_speed",
            args(json!({"item": "c1", "speed": [{"atSec": 0, "value": 1}, {"atSec": 1, "value": 2}]})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let p = patch_of(&core);
    assert_eq!(
        p["patch"]["speed"],
        json!({"keys": [{"f": 10, "v": 1}, {"f": 40, "v": 2}]})
    );
    assert_eq!(p["patch"]["speedCut"], json!(10));
}

#[tokio::test]
async fn set_keys_speed_is_set_speed() {
    let keys = json!([{"atSec": 0, "value": 1}, {"atSec": 1, "value": 0.5, "ease": "out"}]);
    let s = ToolSession::new("external");
    let core = speed_world(vec![video_clip("c1", 0, 0, 60)]);
    s.call(
        &core,
        "set_speed",
        args(json!({"item": "c1", "speed": keys})),
    )
    .await;
    let a = core.ops_bodies();
    let core2 = speed_world(vec![video_clip("c1", 0, 0, 60)]);
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core2,
            "set_keys",
            args(json!({"item": "c1", "property": "speed", "keys": keys})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(a, core2.ops_bodies());
    assert!(answer(&r).get("lengthSec").is_some());
    // A plain number is a constant speed.
    let core3 = speed_world(vec![video_clip("c1", 0, 0, 60)]);
    let s = ToolSession::new("external");
    s.call(
        &core3,
        "set_keys",
        args(json!({"item": "c1", "property": "speed", "keys": -1})),
    )
    .await;
    assert_eq!(patch_of(&core3)["patch"]["speed"], json!(-1));
    assert_eq!(patch_of(&core3)["patch"]["speedFrom"], json!(60));
}

#[tokio::test]
async fn set_speed_refuses_what_has_no_speed_or_a_bad_size() {
    let s = ToolSession::new("external");
    let scene = speed_world(vec![scene_json(0, 0)]);
    let still = {
        let mut c = video_clip("c1", 0, 0, 30);
        c["asset"] = json!("a1"); // an image in the fake project
        speed_world(vec![c])
    };
    let clip = speed_world(vec![video_clip("c1", 0, 0, 30)]);
    let cases: Vec<(&FakeCore, Value, &str)> = vec![
        (&scene, json!(2), "not a clip"),
        (&still, json!(2), "still image"),
        (&clip, json!(20), "0.1 to 16"),
        (&clip, json!(0.05), "0.1 to 16"),
        (&clip, json!(0), "0.1 to 16"),
        (
            &clip,
            json!([{"atSec": 0, "value": 1}, {"atSec": 1, "value": -1}]),
            "cross 0",
        ),
        (
            &clip,
            json!([{"atSec": 1, "value": 1}, {"atSec": 1, "value": 2}]),
            "same frame",
        ),
    ];
    for (core, speed, want) in cases {
        let r = s
            .call(
                core,
                "set_speed",
                args(json!({"item": "c1", "speed": speed})),
            )
            .await;
        assert_eq!(r.is_error, Some(true), "{speed}: {r:?}");
        assert!(text_of(&r).contains(want), "{speed}: {}", text_of(&r));
        assert!(core.ops_bodies().is_empty(), "{speed}");
    }
}

#[tokio::test]
async fn set_speed_back_to_one_removes_speed_and_cuts_at_the_neighbour() {
    let s = ToolSession::new("external");
    let fast = with_fields(
        video_clip("c1", 0, 0, 30),
        json!({"speed": 2, "speedFrom": 0, "duration": 15}),
    );
    let core = speed_world(vec![fast.clone()]);
    let r = s
        .call(&core, "set_speed", args(json!({"item": "c1", "speed": 1})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let ops = core.ops_bodies().last().unwrap()["ops"].clone();
    assert_eq!(ops.as_array().unwrap().len(), 1);
    assert_eq!(ops[0]["patch"], json!({"speed": null}));
    assert_eq!(answer(&r)["lengthSec"], json!(1.0));
    // Its 30 frames of footage would run into the next item at 20: cut there, in the same edit.
    let core = speed_world(vec![fast, video_clip("c2", 20, 0, 30)]);
    let r = s
        .call(&core, "set_speed", args(json!({"item": "c1", "speed": 1})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let ops = core.ops_bodies().last().unwrap()["ops"].clone();
    assert_eq!(ops.as_array().unwrap().len(), 1);
    assert_eq!(ops[0]["patch"], json!({"speed": null}));
    assert_eq!(applied(&core)["c1"], [0, 20, 0, 20]);
    assert_eq!(answer(&r)["shortened"], json!(true));
}

#[tokio::test]
async fn set_keys_in_one_source_frame_of_slow_motion_names_slow_motion() {
    let slow = with_fields(
        video_clip("c1", 0, 0, 30),
        json!({"speed": 0.25, "speedFrom": 0, "duration": 120}),
    );
    let core = speed_world(vec![slow]);
    let s = ToolSession::new("external");
    // At 0.25x, timeline frames 0 and 1 (0 s and 1/30 s) both show source frame 0.
    let r = s
        .call(
            &core,
            "set_keys",
            args(
                json!({"item": "c1", "property": "transform.opacity", "keys": [
                {"atSec": 0, "value": 1}, {"atSec": 0.0334, "value": 0.5}]}),
            ),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "{r:?}");
    assert!(
        text_of(&r).contains("slower than its footage"),
        "{}",
        text_of(&r)
    );
    assert!(core.ops_bodies().is_empty());
}

#[tokio::test]
async fn set_speed_works_on_an_audio_clip() {
    let mut clip = video_clip("c1", 0, 0, 30);
    clip["asset"] = json!("au1");
    let core = speed_world(vec![clip]);
    let s = ToolSession::new("external");
    let r = s
        .call(&core, "set_speed", args(json!({"item": "c1", "speed": 2})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(patch_of(&core)["patch"]["duration"], json!(15));
}

#[tokio::test]
async fn a_ramp_that_changes_direction_starts_its_map_again() {
    // A forward ramp (speedCut 10) edited into a backwards one: the map starts again at the end of the shown range, its
    // keys counted from the clip's start (the old speedCut taken off), as with_speed's ruling says.
    let ramp = with_fields(
        video_clip("c1", 0, 10, 40),
        json!({"speed": {"keys": [{"f": 0, "v": 1}, {"f": 60, "v": 2}]}, "speedFrom": 0, "speedCut": 10, "duration": 30}),
    );
    let core = speed_world(vec![ramp]);
    let s = ToolSession::new("external");
    let r = s
        .call(
            &core,
            "set_speed",
            args(json!({"item": "c1", "speed": [{"atSec": 0, "value": -1}, {"atSec": 1, "value": -2}]})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let p = patch_of(&core)["patch"].clone();
    assert_eq!(p["speedFrom"], json!(40));
    assert_eq!(p["speedCut"], json!(null));
    assert_eq!(
        p["speed"],
        json!({"keys": [{"f": 0, "v": -1}, {"f": 30, "v": -2}]})
    );
}

#[tokio::test]
async fn speed_one_on_a_clip_without_speed_is_not_an_edit() {
    let core = speed_world(vec![video_clip("c1", 0, 0, 30)]);
    let s = ToolSession::new("external");
    let r = s
        .call(&core, "set_speed", args(json!({"item": "c1", "speed": 1})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert!(core.ops_bodies().is_empty());
    assert_eq!(answer(&r), json!({"unchanged": true, "lengthSec": 1.0}));
}

#[tokio::test]
async fn a_key_far_beyond_the_project_is_refused_not_overflowed() {
    let core = speed_world(vec![video_clip("c1", 0, 0, 30)]);
    let s = ToolSession::new("external");
    for (tool, a) in [
        (
            "set_speed",
            json!({"item": "c1", "speed": [{"atSec": 1e300, "value": 2}]}),
        ),
        (
            "set_keys",
            json!({"item": "c1", "property": "transform.x", "keys": [{"atSec": 1e300, "value": 2}]}),
        ),
        (
            "set_keys",
            json!({"item": "c1", "property": "speed", "keys": [{"atSec": 1e300, "value": 2}]}),
        ),
    ] {
        let r = s.call(&core, tool, args(a)).await;
        assert_eq!(r.is_error, Some(true), "{tool}: {r:?}");
        assert!(text_of(&r).contains("too far"), "{}", text_of(&r));
    }
    assert!(core.ops_bodies().is_empty());
    // A missing keys list names the argument that was wrong.
    let r = s
        .call(
            &core,
            "set_keys",
            args(json!({"item": "c1", "property": "speed", "keys": "x"})),
        )
        .await;
    assert!(text_of(&r).contains("keys is a number"), "{}", text_of(&r));
}

#[tokio::test]
async fn speed_one_into_a_neighbour_cuts_the_linked_copy_too() {
    let fast = with_fields(
        video_clip("c1", 0, 0, 30),
        json!({"speed": 2, "speedFrom": 0, "duration": 15}),
    );
    let mut copy = fast.clone();
    copy["id"] = json!("c3");
    copy["linkedTo"] = json!("c1");
    let core = speed_world(vec![fast, video_clip("c2", 20, 0, 30)]);
    // The copy sits on its own track.
    let mut sq = core.sequence.lock().unwrap().clone().unwrap();
    sq["tracks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "tv2", "kind": "video", "name": "V2", "muted": false, "items": [copy]}));
    *core.sequence.lock().unwrap() = Some(sq);
    let s = ToolSession::new("external");
    let r = s
        .call(&core, "set_speed", args(json!({"item": "c1", "speed": 1})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let ops = core.ops_bodies().last().unwrap()["ops"].clone();
    let ops = ops.as_array().unwrap();
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert_eq!(ops[0]["patch"], json!({"speed": null}));
    // The engine ends the clip at its neighbour and the copy with it, in this one edit.
    let after = applied(&core);
    assert_eq!(after["c1"], [0, 20, 0, 20]);
    assert_eq!(after["c3"], [0, 20, 0, 20]);
}

/// The colour tools write `color` patches as the studio's Colour tab does.
#[tokio::test]
async fn colour_tools_set_and_match() {
    let core = FakeCore::default();
    let mut clip = clip_json(30, 60);
    clip["color"] = json!({"exposure": {"keys": [{"f": 60, "v": 0.0}, {"f": 80, "v": 1.0}]}, "gainR": 0.2,
        "lut": "luts/a.cube", "lutStrength": 0.5});
    *core.item.lock().unwrap() = Some(clip);
    let s = ToolSession::new("external");
    let call = async |name: &str, a: Value| s.call(&core, name, args(a)).await;

    let r = call(
        "set_grade",
        json!({"item": "c1", "lift": [0.1, 0, -0.1], "curve": [[0, 0], [1, 0.9]]}),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(
        patch_of(&core),
        json!({"op": "setItem", "sequence": "s1", "item": "c1", "expect": 4, "patch": {"color":
            {"liftR": 0.1, "liftG": null, "liftB": -0.1, "curve": [[0, 0], [1, 0.9]]}}})
    );
    for bad in [json!({"item": "c1"}), json!({"item": "c1", "tint": 1})] {
        assert_eq!(
            call("set_grade", bad.clone()).await.is_error,
            Some(true),
            "{bad}"
        );
    }

    // The seconds go to the core as frames.
    call(
        "match_grade",
        json!({"item": "c1", "to": "c2", "toAtSec": 2}),
    )
    .await;
    let body = sent_body(&core, "/api/colour/match");
    assert_eq!(
        body,
        json!({"sequence": "s1", "item": "c1", "to": "c2", "toAt": 60})
    );
}

#[tokio::test]
async fn set_steady_and_track_object_ask_the_core_as_the_studio_does() {
    let core = item_core(clip_json(0, 0));
    let s = ToolSession::new("external");
    let last = || core.sent().last().cloned().unwrap();
    s.call(
        &core,
        "set_steady",
        args(json!({"item": "c1", "amount": 0.5})),
    )
    .await;
    let (_, path, body) = last();
    let body = body.unwrap();
    assert_eq!(path, "/api/track/steady");
    assert_eq!(
        (&body["item"], &body["amount"]),
        (&json!("c1"), &json!(0.5))
    );
    assert_eq!(body["actor"]["kind"], "agent", "{body}");
    s.call(
        &core,
        "set_steady",
        args(json!({"item": "c1", "remove": true})),
    )
    .await;
    let body = last().2.unwrap();
    assert!(
        body.get("remove").is_none() && body["amount"].is_null(),
        "{body}"
    );
    assert!(
        body.as_object().unwrap().contains_key("amount"),
        "null takes it off: {body}"
    );

    // Nothing pointed at: said without asking the core.
    let asked = || {
        let sent = core.sent();
        sent.iter().filter(|r| r.1 == "/api/track/follow").count()
    };
    let r = s
        .call(&core, "track_object", args(json!({"item": "c1"})))
        .await;
    assert_eq!((r.is_error, asked()), (Some(true), 0));
    let r = s
        .call(
            &core,
            "track_object",
            args(json!({"item": "c1", "box": {"x": 0.1, "y": 0.2, "w": 0.3, "h": 0.4}, "method": "area", "atSec": 1, "size": true})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let (_, path, body) = last();
    let body = body.unwrap();
    assert_eq!(path, "/api/track/follow");
    assert_eq!(body["box"]["w"], json!(0.3));
    assert_eq!(
        (&body["method"], &body["size"], &body["atSec"]),
        (&json!("area"), &json!(true), &json!(1))
    );
    let r = s
        .call(
            &core,
            "track_object",
            args(json!({"item": "c1", "box": {"x": 2, "y": 0, "w": 1, "h": 1}})),
        )
        .await;
    assert_eq!(r.is_error, Some(true), "outside the frame");
}

#[tokio::test]
async fn reframe_asks_for_the_clips_named_or_for_the_whole_timeline() {
    let core = item_core(clip_json(0, 0));
    let s = ToolSession::new("external");
    let last = || core.sent().last().cloned().unwrap();
    let r = s.call(&core, "reframe", args(json!({}))).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let (_, path, body) = last();
    let body = body.unwrap();
    assert_eq!(path, "/api/track/reframe");
    assert!(body.get("items").is_none(), "{body}");
    assert_eq!(body["actor"]["kind"], "agent", "{body}");
    let ask = json!({"items": ["c1"], "whole": "blur", "atSec": 2});
    s.call(&core, "reframe", args(ask)).await;
    let body = last().2.unwrap();
    assert_eq!(
        (&body["items"], &body["whole"], &body["atSec"]),
        (&json!(["c1"]), &json!("blur"), &json!(2))
    );
    let r = s
        .call(&core, "reframe", args(json!({"whole": "stretch"})))
        .await;
    assert_eq!(r.is_error, Some(true), "no such way");
}

/// An agent that went on hears once, with its next call, that a job it started failed; an answer that says so itself
/// gets no second line.
#[tokio::test]
async fn a_failed_job_is_told_with_the_next_call_and_once() {
    let (core, s) = (FakeCore::default(), ToolSession::new("external"));
    let job = |id: &str| json!({"id": id, "kind": "pipeline", "state": "failed", "label": "Pipeline: Fox", "error": "no module named x", "log": []});
    *core.job.lock().unwrap() = Some(job("p7"));
    let marker = args(json!({"atSec": 1, "label": "x"}));
    assert!(!text_of(&s.call(&core, "add_marker", marker.clone()).await).contains("failed"));
    *core.failed.lock().unwrap() = vec!["p7".into()];
    let r = s.call(&core, "add_marker", marker.clone()).await;
    assert_ne!(r.is_error, Some(true), "{}", text_of(&r));
    let last = r.content.last().unwrap().as_text().unwrap().text.clone();
    assert_eq!(
        last,
        "A job you started has failed: Pipeline: Fox (p7): no module named x. get_job says more."
    );
    let r = s.call(&core, "add_marker", marker).await;
    assert!(!text_of(&r).contains("failed"));
    *core.job.lock().unwrap() = Some(job("p8"));
    *core.failed.lock().unwrap() = vec!["p7".into(), "p8".into()];
    let r = s.call(&core, "get_job", args(json!({"id": "p8"}))).await;
    assert_eq!(r.content.len(), 1, "{}", text_of(&r));
}

/// A run the core did not end is still open here; one it no longer has, or of a project that was left, is not.
#[tokio::test]
async fn a_run_is_open_until_the_core_ended_it_or_the_project_is_left() {
    let (core, s) = (FakeCore::default(), ToolSession::new("external"));
    s.call(&core, "begin_run", args(json!({"description": "x"})))
        .await;
    let run = s.open_runs();
    assert_eq!(run.len(), 1);
    let path = format!("/api/runs/{}/end", run[0]);
    let failing = |status: u16| {
        let e = CoreError {
            status,
            code: "Internal".into(),
            message: "save failed".into(),
            item: None,
            link: None,
        };
        *core.fail.lock().unwrap() = Some((path.clone(), e));
    };
    failing(500);
    assert_eq!(
        s.call(&core, "end_run", args(json!({}))).await.is_error,
        Some(true)
    );
    assert_eq!(s.open_runs(), run);
    failing(404);
    s.call(&core, "end_run", args(json!({}))).await;
    assert!(s.open_runs().is_empty());
    s.call(&core, "begin_run", args(json!({"description": "y"})))
        .await;
    assert_eq!(s.open_runs().len(), 1);
    s.call(&core, "open_project", args(json!({"dir": "C:/other"})))
        .await;
    assert!(s.open_runs().is_empty());
}
