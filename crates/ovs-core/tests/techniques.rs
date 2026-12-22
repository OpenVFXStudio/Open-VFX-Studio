//! Techniques (stage 3c, Decisions 6 and 7): a named pipeline kept per user in `<home>/techniques/<id>/`
//! (`technique.json`, its code as `v<n>-pipeline.py`, the declared inputs as a form), saved from ingredients or from a
//! pipeline card, versioned (a save over a name keeps the old version), run with a form's inputs as a pipeline whose
//! card names the technique, pinned per project (`techniquePins`), updated, renamed and deleted (by the user only) as
//! looks are. No approval step, for agents or people.
//!
//! The fake engine of `pipeline_bench` plays the engine; no Python or GPU is used. The home, the project and the names
//! carry spaces and Korean.
use crate::common;
use crate::pipeline_bench;

use std::path::PathBuf;

use common::*;
use ovs_core::models::recipe_card::family_version;
use pipeline_bench::*;
use serde_json::{Value, json};

/// A form: a prompt (required), steps (a default) and a photo (an image asset, required).
fn form() -> Value {
    json!([
        {"id": "prompt", "type": "text", "label": "Prompt", "required": true},
        {"id": "steps", "type": "integer", "label": "Steps", "min": 1, "max": 8, "default": 4},
        {"id": "photo", "type": "asset", "label": "Photo", "accepts": ["image"], "required": true}
    ])
}

/// [`form`] as a technique keeps it (the recipe input schema: `required` always said, bounds as numbers).
fn form_kept() -> Value {
    json!([
        {"id": "prompt", "type": "text", "label": "Prompt", "required": true},
        {"id": "steps", "type": "integer", "label": "Steps", "required": false, "default": 4, "min": 1.0, "max": 8.0},
        {"id": "photo", "type": "asset", "label": "Photo", "required": true, "accepts": ["image"]}
    ])
}

impl Bench {
    fn techniques(&self) -> PathBuf {
        self.core.home.path().join("techniques")
    }

    async fn save(&self, body: Value) -> Resp {
        self.core.api("POST", "/api/techniques", Some(body)).await
    }

    /// Saves technique `name` with `code` and the form (it must be accepted).
    async fn saved(&self, name: &str, code: &str, overwrite: bool) -> Value {
        let r = self
            .save(
                json!({"name": name, "code": code, "inputs": form(), "models": ["fam-test"],
                "overwrite": overwrite, "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    }

    async fn use_technique(&self, id: &str, body: Value) -> Resp {
        self.core
            .api("POST", &format!("/api/techniques/{id}/run"), Some(body))
            .await
    }

    /// Runs technique `id` with `inputs` (it must be accepted): the answer (the job, with `technique`).
    async fn ran(&self, id: &str, inputs: Value) -> Value {
        let r = self
            .use_technique(id, json!({"inputs": inputs, "actor": human()}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    }

    async fn list(&self) -> Vec<Value> {
        let r = self.core.get("/api/techniques").await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json().as_array().unwrap().clone()
    }

    async fn listed(&self, id: &str) -> Value {
        self.list()
            .await
            .into_iter()
            .find(|t| t["id"] == id)
            .unwrap_or(Value::Null)
    }

    async fn pins(&self) -> Value {
        self.core.get("/api/project").await.json()["project"]["techniquePins"].clone()
    }

    async fn undo_last(&self) {
        let entries = self.core.get("/api/history?summary=1").await.json()["entries"]
            .as_array()
            .unwrap()
            .clone();
        let last = entries.last().unwrap()["id"].as_str().unwrap().to_string();
        let r = self
            .core
            .post("/api/undo", json!({"entryId": last, "actor": human()}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    fn fv(&self) -> String {
        family_version(&self.m.family("pipe-fam").unwrap(), &self.m.engine_src)
    }
}

fn inputs() -> Value {
    json!({"prompt": "a cat", "photo": "ref"})
}

#[tokio::test]
async fn save_from_ingredients_and_from_a_card_new_versions_kept() {
    let b = bench().await;
    let mut ev = b.core.events().await;
    let r = b
        .save(
            json!({"name": "Anime 사진", "code": CODE, "inputs": form(), "models": ["fam-test"],
            "addons": ["style"], "description": "photo to anime", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    ev.wait_for(|v| v["type"] == "techniques").await;
    let t = r.json();
    assert_eq!(t["id"], "anime");
    assert_eq!(t["name"], "Anime 사진");
    assert_eq!(t["version"], 1);
    assert_eq!(t["code"], "v1-pipeline.py");
    assert_eq!(t["models"], json!(["fam-test"]));
    assert_eq!(t["addons"], json!(["style"]));
    assert_eq!(t["description"], "photo to anime");
    assert_eq!(t["inputs"], form_kept());
    assert_eq!(t["versions"], json!([1]));
    let dir = b.techniques().join("anime");
    assert_eq!(
        std::fs::read_to_string(dir.join("v1-pipeline.py")).unwrap(),
        CODE
    );
    let rec: Value =
        serde_json::from_slice(&std::fs::read(dir.join("technique.json")).unwrap()).unwrap();
    assert_eq!(rec["code"], "v1-pipeline.py");
    assert!(rec.get("versions").is_none(), "{rec}");
    let code = b.core.get("/api/techniques/anime/code?version=1").await;
    assert_eq!(code.status, 200, "{}", code.text());
    assert_eq!(code.json()["code"], CODE);
    assert_eq!(code.json()["version"], 1);
    assert_eq!(code.json()["sha256"], sha(CODE));

    // The same name (any case) again: refused unless overwrite, which makes version 2 and keeps version 1.
    let r = b
        .save(
            json!({"name": "anime 사진 ", "code": CODE, "models": ["fam-test"], "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "TechniqueExists");
    assert_eq!(error(&r)["technique"], "anime");
    assert_eq!(error(&r)["version"], 1);
    // Its description, for a new version to start from.
    assert_eq!(error(&r)["description"], "photo to anime");
    let v2 = format!("{CODE}# v2\n");
    let t = b.saved("Anime 사진", &v2, true).await;
    assert_eq!(t["id"], "anime");
    assert_eq!(t["version"], 2);
    assert_eq!(t["code"], "v2-pipeline.py");
    assert_eq!(t["versions"], json!([1, 2]));
    // No description given: the new version keeps the one before's.
    assert_eq!(t["description"], "photo to anime");
    assert_eq!(
        std::fs::read_to_string(dir.join("v1-pipeline.py")).unwrap(),
        CODE
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("v2-pipeline.py")).unwrap(),
        v2
    );
    assert_eq!(
        b.core
            .get("/api/techniques/anime/code?version=1")
            .await
            .json()["code"],
        CODE
    );
    assert_eq!(
        b.core.get("/api/techniques/anime/code").await.json()["code"],
        v2
    );
    assert_eq!(
        b.core
            .get("/api/techniques/anime/code?version=3")
            .await
            .status,
        404
    );

    // From a pipeline card: its code, models and add-ons (by id); a form made from its inputs (the seed left out);
    // the picture as the preview.
    let code = format!("{CODE}#ask:depth-test\n");
    let job = b
        .started(json!({"code": code, "name": "Two step", "models": ["fam-test", "depth-test"],
            "addons": ["style"], "inputs": {"prompt": "a cat", "picture": {"asset": "ref"}, "strength": 0.5, "steps": 3},
            "actor": human()}))
        .await;
    let a = b.made(&job).await.remove(0);
    let r = b
        .save(json!({"from": {"asset": a["id"]}, "name": "From a card", "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let t = r.json();
    assert_eq!(t["id"], "from-a-card");
    assert_eq!(t["models"], json!(["fam-test", "depth-test"]));
    assert_eq!(t["addons"], json!(["style"]));
    assert_eq!(t["from"], json!({"asset": a["id"]}));
    assert_eq!(t["preview"], "v1-preview.png");
    assert!(
        b.techniques()
            .join("from-a-card")
            .join("v1-preview.png")
            .is_file()
    );
    assert_eq!(
        std::fs::read_to_string(b.techniques().join("from-a-card").join("v1-pipeline.py")).unwrap(),
        code
    );
    let inputs = t["inputs"].as_array().unwrap();
    let by = |id: &str| {
        inputs
            .iter()
            .find(|i| i["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(by("prompt")["type"], "text");
    assert_eq!(by("prompt")["required"], true);
    assert_eq!(by("prompt")["default"], "a cat");
    assert_eq!(by("picture")["type"], "asset");
    assert_eq!(by("picture")["accepts"], json!(["image"]));
    assert!(by("picture").get("default").is_none());
    assert_eq!(by("strength")["type"], "number");
    assert_eq!(by("strength")["default"], 0.5);
    assert_eq!(by("steps")["type"], "integer");
    assert_eq!(by("steps")["default"], 3);
    assert!(by("seed").is_null(), "{t}");
    // A form given with the card replaces the one made from it.
    let r = b
        .save(
            json!({"from": {"asset": a["id"]}, "name": "From a card, my form", "inputs": form(),
            "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["inputs"], form_kept());

    // Refused: a card that is not a pipeline's, a card and ingredients together, a form that is not one, code too
    // long, a model OVS does not know.
    let mut plain = b.pipeline_card(CODE, json!({"prompt": "x", "seed": 1}));
    plain.as_object_mut().unwrap().remove("pipeline");
    b.put_card("plain", plain).await;
    let r = b
        .save(json!({"from": {"asset": "plain"}, "name": "Plain", "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(
        error(&r)["message"]
            .as_str()
            .unwrap()
            .contains("not made by a pipeline"),
        "{}",
        r.text()
    );
    let r = b
        .save(json!({"from": {"asset": a["id"]}, "code": CODE, "name": "Both", "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    for bad in [
        json!([{"id": "look", "type": "choice", "label": "Look"}]),
        json!([{"id": "a", "type": "text", "label": "A"}, {"id": "a", "type": "text", "label": "A again"}]),
        json!([{"id": "photo", "type": "asset", "label": "Photo", "default": "ref"}]),
        json!([{"id": "x", "type": "colour", "label": "X"}]),
        json!([{"id": "steps", "type": "integer", "label": "Steps", "min": 1, "max": 8, "default": 9}]),
        json!([{"id": "../x", "type": "text", "label": "X"}]),
        json!([{"id": "addons", "type": "text", "label": "Add-ons"}]),
        json!([{"id": "x", "type": "text", "label": ""}]),
    ] {
        let r = b
            .save(
                json!({"name": "Bad form", "code": CODE, "inputs": bad, "models": ["fam-test"],
                "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
    let r = b
        .save(json!({"name": "Long", "code": "#".repeat(64 * 1024 + 1), "models": ["fam-test"], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(error(&r)["code"], "PipelineTooLong");
    let r = b
        .save(
            json!({"name": "Unknown", "code": CODE, "models": ["no-such-model"], "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .save(json!({"name": "None", "code": CODE, "models": [], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}

#[tokio::test]
async fn a_new_version_keeps_the_description_unless_one_is_given() {
    let b = bench().await;
    let save = |description: Option<&str>, overwrite: bool| {
        let mut body = json!({"name": "Ink", "code": CODE, "inputs": form(), "models": ["fam-test"],
            "overwrite": overwrite, "actor": human()});
        if let Some(d) = description {
            body["description"] = json!(d);
        }
        body
    };
    let r = b.save(save(Some("ink wash"), false)).await;
    assert_eq!(r.json()["description"], "ink wash");
    let r = b.save(save(None, true)).await;
    assert_eq!(
        (&r.json()["version"], &r.json()["description"]),
        (&json!(2), &json!("ink wash"))
    );
    let r = b.save(save(Some("brush and ink"), true)).await;
    assert_eq!(r.json()["description"], "brush and ink");
    // Given empty: cleared.
    let r = b.save(save(Some(" "), true)).await;
    assert_eq!(r.json()["version"], 4);
    assert!(
        r.json().get("description").is_none_or(Value::is_null),
        "{}",
        r.json()
    );
}

#[tokio::test]
async fn agent_saves_and_runs_without_an_approval() {
    let b = bench().await;
    let r = b
        .save(json!({"name": "Anime", "code": CODE, "inputs": form(), "models": ["fam-test"], "actor": agent()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = b
        .use_technique(
            "anime",
            json!({"inputs": {"prompt": "a cat", "photo": "ref"}, "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let job = r.json();
    assert_eq!(job["kind"], "pipeline");
    assert_eq!(job["label"], "Technique: Anime");
    assert_eq!(job["technique"]["id"], "anime");
    assert_eq!(job["technique"]["version"], 1);
    let a = b.made(&job).await.remove(0);
    let card = &a["meta"]["recipe"];
    assert_eq!(card["technique"], json!({"id": "anime", "version": 1}));
    assert_eq!(card["modelName"], "Anime");
    assert_eq!(card["pipeline"]["code"], CODE);
    assert_eq!(card["pipeline"]["sha256"], sha(CODE));
    assert_eq!(card["inputs"]["photo"], json!({"asset": "ref"}));
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(req["code"], CODE);
    assert!(PathBuf::from(req["inputs"]["photo"].as_str().unwrap()).is_absolute());
    // Nothing waits for the user.
    let approvals = b.core.get("/api/models/approvals").await.json();
    assert_eq!(approvals["approvals"], json!([]), "{approvals}");

    // After the user's Stop, an agent's save and run wait like its other edits; the user's do not.
    assert_eq!(
        b.core.post("/api/agent-work/stop", json!({})).await.status,
        200
    );
    let r = b
        .use_technique("anime", json!({"inputs": inputs(), "actor": agent()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let r = b
        .save(json!({"name": "Other", "code": CODE, "models": ["fam-test"], "actor": agent()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let r = b
        .use_technique("anime", json!({"inputs": inputs(), "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

#[tokio::test]
async fn inputs_checked_and_defaults_filled() {
    let b = bench().await;
    b.saved("Anime", CODE, false).await;
    let job = b.ran("anime", inputs()).await;
    b.made(&job).await;
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(req["inputs"]["prompt"], "a cat");
    assert_eq!(req["inputs"]["steps"], 4);
    assert!(req["inputs"]["seed"].is_u64(), "{req}");
    // An asset as `{asset}` too; a seed given goes through.
    let job = b
        .ran(
            "anime",
            json!({"prompt": "a cat", "photo": {"asset": "ref"}, "steps": 2, "seed": 7}),
        )
        .await;
    b.made(&job).await;
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(req["inputs"]["steps"], 2);
    assert_eq!(req["inputs"]["seed"], 7);

    let before = b.got("pipeline").len();
    for (given, input) in [
        (json!({"photo": "ref"}), "prompt"),
        (json!({"prompt": "  ", "photo": "ref"}), "prompt"),
        (json!({"prompt": "x"}), "photo"),
        (json!({"prompt": "x", "photo": null}), "photo"),
    ] {
        let r = b
            .use_technique("anime", json!({"inputs": given, "actor": human()}))
            .await;
        assert_eq!(r.status, 400, "{given}: {}", r.text());
        assert_eq!(error(&r)["code"], "MissingInput", "{given}");
        assert_eq!(error(&r)["input"], input, "{given}");
    }
    for given in [
        json!({"prompt": "x", "photo": "ref", "steps": 9}),
        json!({"prompt": "x", "photo": "ref", "steps": 2.5}),
        json!({"prompt": "x", "photo": "ref", "colour": "red"}),
        json!({"prompt": 5, "photo": "ref"}),
        json!({"prompt": "x", "photo": 5}),
    ] {
        let r = b
            .use_technique("anime", json!({"inputs": given, "actor": human()}))
            .await;
        assert_eq!(r.status, 400, "{given}: {}", r.text());
        assert_eq!(error(&r)["code"], "Invalid", "{given}");
    }
    for photo in [
        json!("nope"),
        json!({"asset": "nope"}),
        json!("media/ref.png"),
    ] {
        let r = b
            .use_technique(
                "anime",
                json!({"inputs": {"prompt": "x", "photo": photo}, "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 400, "{photo}: {}", r.text());
        assert_eq!(error(&r)["code"], "UnknownAsset", "{photo}");
    }
    // A video input takes no picture.
    let r = b
        .save(json!({"name": "Clip", "code": CODE, "models": ["fam-test"],
            "inputs": [{"id": "clip", "type": "asset", "label": "Clip", "accepts": ["video"], "required": true}],
            "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = b
        .use_technique("clip", json!({"inputs": {"clip": "ref"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(b.got("pipeline").len(), before);
    // A run's body has no other keys.
    let r = b
        .use_technique(
            "anime",
            json!({"inputs": inputs(), "model": "x", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .use_technique("nope", json!({"inputs": inputs(), "actor": human()}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    assert_eq!(error(&r)["code"], "TechniqueNotFound");
}

#[tokio::test]
async fn first_run_pins_and_later_runs_force_pinned_variants() {
    let b = bench().await;
    b.saved("Anime", CODE, false).await;
    let fv = b.fv();
    let job = b.ran("anime", inputs()).await;
    assert_eq!(job["technique"]["pins"], true);
    let first = b.made(&job).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(
        b.pins().await,
        json!({"anime": {"version": 1, "models": {"fam-test": {"familyVersion": fv,
            "variants": picked(&req, "fam-test")}}}})
    );
    // One undo takes the pictures and the pin.
    b.undo_last().await;
    assert!(b.asset(first["id"].as_str().unwrap()).await.is_null());
    assert!(b.pins().await.is_null(), "{}", b.pins().await);
    let job = b.ran("anime", inputs()).await;
    b.made(&job).await;

    // The pin names other variants (as a project made on another PC would): later runs force them.
    let pinned = json!({"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"});
    let r = b
        .core
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [{"op": "setTechniquePin", "technique": "anime",
                "pin": {"version": 1, "models": {"fam-test": {"familyVersion": fv, "variants": pinned}}}}]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // A version 2 saved meanwhile: this project still runs version 1.
    b.saved("Anime", &format!("{CODE}# v2\n"), true).await;
    let job = b.ran("anime", inputs()).await;
    assert_eq!(job["technique"]["pins"], false);
    assert_eq!(job["technique"]["version"], 1);
    let a = b.made(&job).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(req["code"], CODE);
    assert_eq!(picked(&req, "fam-test"), pinned);
    assert_eq!(
        a["meta"]["recipe"]["technique"],
        json!({"id": "anime", "version": 1})
    );
    assert_eq!(
        b.pins().await["anime"]["models"]["fam-test"]["variants"],
        pinned
    );

    // A pinned variant no longer installed: the best one runs, and the answer and the card say so.
    install(&b.m, "fam-test", &[("transformer", "q4")]);
    let job = b.ran("anime", inputs()).await;
    assert_eq!(
        job["technique"]["notExact"],
        json!({"fam-test": {"transformer": "q4"}})
    );
    let a = b.made(&job).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    assert_ne!(picked(&req, "fam-test")["transformer"], "q4");
    assert_eq!(picked(&req, "fam-test")["text_encoder"], "fp8");
    assert_eq!(
        a["meta"]["recipe"]["pipeline"]["steps"][0]["notExact"],
        json!({"transformer": "q4"})
    );
    // The pin stays as it was.
    assert_eq!(
        b.pins().await["anime"]["models"]["fam-test"]["variants"],
        pinned
    );
}

#[tokio::test]
async fn update_moves_the_pin_and_undo_restores() {
    let b = bench().await;
    b.saved("Anime", CODE, false).await;
    let fv = b.fv();
    let r = b
        .core
        .post("/api/techniques/anime/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "TechniqueNotPinned");
    let job = b.ran("anime", inputs()).await;
    b.made(&job).await;
    let v1_pin = b.pins().await["anime"].clone();
    assert_eq!(v1_pin["version"], 1);
    let v2 = format!("{CODE}# v2\n");
    b.saved("Anime", &v2, true).await;

    // Update (an agent may): the pin moves to version 2, the family versions now, the variants left to the next run.
    let r = b
        .core
        .post("/api/techniques/anime/update", json!({"actor": agent()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let t = r.json();
    assert_eq!(t["version"], 2);
    assert_eq!(t["pin"]["version"], 2);
    assert_eq!(t["updateAvailable"], false);
    assert_eq!(
        b.pins().await["anime"],
        json!({"version": 2, "models": {"fam-test": {"familyVersion": fv}}})
    );
    // Undo puts version 1's pin back, variants and all.
    b.undo_last().await;
    assert_eq!(b.pins().await["anime"], v1_pin);
    let job = b.ran("anime", inputs()).await;
    b.made(&job).await;
    assert_eq!(b.got("pipeline").pop().unwrap()["code"], CODE);

    // Updated again: the next run is version 2's code and records its variants in the pin.
    let r = b
        .core
        .post("/api/techniques/anime/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let job = b.ran("anime", inputs()).await;
    assert_eq!(job["technique"]["version"], 2);
    let a = b.made(&job).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(req["code"], v2);
    assert_eq!(
        a["meta"]["recipe"]["technique"],
        json!({"id": "anime", "version": 2})
    );
    assert_eq!(
        b.pins().await["anime"],
        json!({"version": 2, "models": {"fam-test": {"familyVersion": fv,
            "variants": picked(&req, "fam-test")}}})
    );
    // Nothing newer: an Update changes nothing. The run's own entries may still be landing: count once they settle.
    let count = || async {
        b.core.get("/api/history?summary=1").await.json()["entries"]
            .as_array()
            .unwrap()
            .len()
    };
    let mut before = count().await;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let now = count().await;
        if now == before {
            break;
        }
        before = now;
    }
    let r = b
        .core
        .post("/api/techniques/anime/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let after = b.core.get("/api/history?summary=1").await.json()["entries"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(before, after);
    let r = b
        .core
        .post("/api/techniques/nope/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
}

#[tokio::test]
#[allow(non_snake_case)]
async fn missing_models_TechniqueNeedsModels() {
    let b = bench().await;
    // Saved while a model is missing (a technique may need one to be installed later).
    let r = b
        .save(json!({"name": "Needs", "code": CODE, "models": ["fam-test", "off-test"], "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let missing =
        json!([{"id": "off-test", "kind": "model", "name": "Off Test", "verified": true}]);
    assert_eq!(b.listed("needs").await["missing"], missing);
    for without in [false, true] {
        let r = b
            .use_technique(
                "needs",
                json!({"inputs": {}, "withoutMissing": without, "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 409, "{}", r.text());
        assert_eq!(error(&r)["code"], "TechniqueNeedsModels");
        assert_eq!(error(&r)["technique"], "needs");
        assert_eq!(error(&r)["missing"], missing);
    }

    // An add-on gone: named the same way; withoutMissing runs without it.
    let r = b
        .save(json!({"name": "Styled", "code": CODE, "models": ["fam-test"], "addons": ["style"], "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    std::fs::remove_dir_all(b.m.paths.addons().join("style")).unwrap();
    let r = b
        .use_technique("styled", json!({"inputs": {}, "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "TechniqueNeedsModels");
    assert_eq!(
        error(&r)["missing"],
        json!([{"id": "style", "kind": "addon", "name": "style", "verified": false}])
    );
    assert!(b.got("pipeline").is_empty());
    let r = b
        .use_technique(
            "styled",
            json!({"inputs": {}, "withoutMissing": true, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["technique"]["without"], json!(["style"]));
    let a = b.made(&r.json()).await.remove(0);
    assert_eq!(b.got("pipeline").pop().unwrap()["addons"], json!({}));
    assert_eq!(
        a["meta"]["recipe"]["technique"],
        json!({"id": "styled", "version": 1, "without": ["style"]})
    );
}

#[tokio::test]
async fn rename_and_delete_like_looks() {
    let b = bench().await;
    let mut ev = b.core.events().await;
    b.saved("Anime", CODE, false).await;
    b.saved("Anime", &format!("{CODE}# v2\n"), true).await;
    b.saved("Ink", CODE, false).await;
    let r = b
        .core
        .post(
            "/api/techniques/anime/rename",
            json!({"name": "Toon 만화", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    ev.wait_for(|v| v["type"] == "techniques").await;
    assert_eq!(r.json()["id"], "anime");
    assert_eq!(r.json()["name"], "Toon 만화");
    assert_eq!(r.json()["versions"], json!([1, 2]));
    let v1: Value = serde_json::from_slice(
        &std::fs::read(b.techniques().join("anime").join("versions").join("1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(v1["name"], "Toon 만화");
    let r = b
        .core
        .post(
            "/api/techniques/anime/rename",
            json!({"name": "ink", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "TechniqueExists");

    // Used here (pinned), then deleted by the user: an agent may not.
    let job = b.ran("anime", inputs()).await;
    let made = b.made(&job).await.remove(0);
    let r = b
        .core
        .api(
            "DELETE",
            "/api/techniques/anime",
            Some(json!({"actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.text());
    let r = b
        .core
        .api(
            "DELETE",
            "/api/techniques/anime",
            Some(json!({"actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["removed"], "anime");
    ev.wait_for(|v| v["type"] == "techniques").await;
    assert!(!b.techniques().join("anime").exists());
    assert!(
        std::fs::read_to_string(b.techniques().join(".retired"))
            .unwrap()
            .lines()
            .any(|l| l == "anime")
    );
    assert!(!b.techniques().join(".partial").exists());
    // The project that pinned it lists it as deleted, with its pin; running or updating it says so.
    let gone = b.listed("anime").await;
    assert_eq!(gone["deleted"], true);
    // Its last name is kept, so the line about it reads as the user knew it.
    assert_eq!(gone["name"], "Toon 만화");
    assert_eq!(gone["pin"]["version"], 2);
    assert_eq!(gone["updateAvailable"], false);
    assert_eq!(gone["familyChanged"], false);
    let r = b
        .use_technique("anime", json!({"inputs": inputs(), "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "TechniqueDeleted");
    let msg = error(&r)["message"].as_str().unwrap().to_string();
    assert!(msg.contains("Toon 만화") && !msg.contains("/api/"), "{msg}");
    let r = b
        .use_technique("nope", json!({"inputs": inputs(), "actor": human()}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    let msg = error(&r)["message"].as_str().unwrap().to_string();
    assert!(!msg.contains("/api/"), "{msg}");
    let r = b
        .core
        .post("/api/techniques/anime/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "TechniqueDeleted");
    assert_eq!(b.core.get("/api/techniques/anime/code").await.status, 404);

    // Make again of its card still runs the code the card holds, and says the version is gone.
    let r = b
        .again(json!({"asset": made["id"], "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.json()["technique"],
        json!({"id": "anime", "version": 2, "note": "versionGone"})
    );
    let a = b.made(&r.json()["jobs"][0]).await.remove(0);
    assert_eq!(
        b.got("pipeline").pop().unwrap()["code"],
        format!("{CODE}# v2\n")
    );
    assert_eq!(
        a["meta"]["recipe"]["technique"],
        json!({"id": "anime", "version": 2, "note": "versionGone"})
    );

    // Its id is never given again.
    let t = b.saved("Anime", CODE, false).await;
    assert_eq!(t["id"], "anime-2");
    let r = b
        .core
        .api(
            "DELETE",
            "/api/techniques/nope",
            Some(json!({"actor": human()})),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    let r = b
        .core
        .api(
            "DELETE",
            "/api/techniques/..",
            Some(json!({"actor": human()})),
        )
        .await;
    assert!([400, 404].contains(&r.status), "{}", r.text());
}

#[tokio::test]
async fn make_again_of_a_technique_card_runs_that_version_s_code() {
    let b = bench().await;
    b.saved("Anime", CODE, false).await;
    let job = b.ran("anime", inputs()).await;
    let a = b.made(&job).await.remove(0);
    b.saved("Anime", &format!("{CODE}# v2\n"), true).await;
    for mode in ["exact", "more"] {
        let r = b
            .again(json!({"asset": a["id"], "mode": mode, "actor": human()}))
            .await;
        assert_eq!(r.status, 200, "{mode}: {}", r.text());
        assert_eq!(r.json()["technique"], json!({"id": "anime", "version": 1}));
        let again = b.made(&r.json()["jobs"][0]).await.remove(0);
        assert_eq!(b.got("pipeline").pop().unwrap()["code"], CODE);
        assert_eq!(
            again["meta"]["recipe"]["technique"],
            json!({"id": "anime", "version": 1})
        );
    }
    // A card naming the technique's version with other code (a project from another PC, whose technique of that id
    // is another one): its own code runs, as when the version is gone, and the answer says so.
    let mut card = a["meta"]["recipe"].clone();
    let other = format!("{CODE}# not the technique's\n");
    card["pipeline"]["code"] = json!(other);
    card["pipeline"]["sha256"] = json!(sha(&other));
    b.put_card("moved", card).await;
    let r = b
        .again(json!({"asset": "moved", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.json()["technique"],
        json!({"id": "anime", "version": 1, "note": "versionGone"})
    );
    b.made(&r.json()["jobs"][0]).await;
    assert_eq!(b.got("pipeline").pop().unwrap()["code"], other);
    // A card whose code is not its own sha's is still refused.
    let mut card = a["meta"]["recipe"].clone();
    card["pipeline"]["code"] = json!(format!("{CODE}# edited by hand\n"));
    b.put_card("forged", card).await;
    let r = b
        .again(json!({"asset": "forged", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "CardInvalid");
}

/// A technique's code, and a card's, came from elsewhere: what it imports may not be here. Said before a job waits.
#[tokio::test]
async fn an_import_that_is_not_there_is_refused_for_a_technique_and_make_again_too() {
    let b = bench().await;
    let lacks = format!("{CODE}\n#lacks: soundfile\n");
    b.saved("Lacking", &lacks, false).await;
    b.saved("Anime", CODE, false).await;
    let job = b.ran("anime", inputs()).await;
    let mut card = b.made(&job).await.remove(0)["meta"]["recipe"].clone();
    card["pipeline"]["code"] = json!(lacks);
    card["pipeline"]["sha256"] = json!(sha(&lacks));
    b.put_card("moved", card).await;
    let before = b.core.handle().service().jobs().list().len();
    let run = json!({"inputs": inputs(), "actor": human()});
    let mut answers = vec![b.use_technique("lacking", run).await];
    for mode in ["exact", "more"] {
        let ask = json!({"asset": "moved", "mode": mode, "actor": human()});
        answers.push(b.again(ask).await);
    }
    for r in answers {
        assert_eq!(r.status, 400, "{}", r.text());
        assert_eq!(error(&r)["code"], "PipelineImports");
        assert_eq!(error(&r)["missing"], json!(["soundfile"]));
    }
    let jobs = b.core.handle().service().jobs().list();
    assert_eq!(jobs.len(), before, "no job was queued");
}

#[tokio::test]
#[allow(non_snake_case)]
async fn list_carries_pinned_and_updateAvailable() {
    let b = bench().await;
    b.saved("Anime", CODE, false).await;
    let t = b.listed("anime").await;
    assert_eq!(t["pin"], Value::Null);
    assert_eq!(t["updateAvailable"], false);
    assert_eq!(t["familyChanged"], false);
    assert_eq!(t["missing"], json!([]));
    assert!(t.get("pinned").is_none(), "{t}");
    let job = b.ran("anime", inputs()).await;
    b.made(&job).await;
    b.saved("Anime", &format!("{CODE}# v2\n"), true).await;
    let t = b.listed("anime").await;
    assert_eq!(t["version"], 2);
    assert_eq!(t["versions"], json!([1, 2]));
    assert_eq!(t["pin"]["version"], 1);
    assert_eq!(t["updateAvailable"], true);
    assert_eq!(t["familyChanged"], false);
    assert_eq!(t["pinned"]["version"], 1);
    assert_eq!(t["pinned"]["code"], "v1-pipeline.py");

    // The family's code is not the pin's any more.
    let mut pin = b.pins().await["anime"].clone();
    pin["models"]["fam-test"]["familyVersion"] = json!("000000000000");
    let r = b
        .core
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [{"op": "setTechniquePin", "technique": "anime", "pin": pin}]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let t = b.listed("anime").await;
    assert_eq!(t["familyChanged"], true);
    // A run then says so, and its card is approximate.
    let job = b.ran("anime", inputs()).await;
    assert_eq!(job["technique"]["familyChanged"], true);
    let a = b.made(&job).await.remove(0);
    assert_eq!(a["meta"]["recipe"]["approximate"], "familyChanged");
}

#[tokio::test]
async fn make_again_change_on_a_technique_result_goes_through_its_form() {
    let b = bench().await;
    b.put("ref2", json!({})).await;
    b.saved("Anime", CODE, false).await;
    let job = b.ran("anime", inputs()).await;
    let a = b.made(&job).await.remove(0);
    // A plain asset id, as run_technique takes one: the run gets its path, the new card keeps {"asset": id}.
    let r = b
        .again(json!({"asset": a["id"], "mode": "change", "inputs": {"photo": "ref2"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let again = b.made(&r.json()["jobs"][0]).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    assert!(
        PathBuf::from(req["inputs"]["photo"].as_str().unwrap()).is_absolute(),
        "{req}"
    );
    let card = &again["meta"]["recipe"];
    assert_eq!(card["inputs"]["photo"], json!({"asset": "ref2"}));
    assert_eq!(card["inputs"]["prompt"], "a cat");
    // What the form refuses is refused here too: an input it does not have, a number out of its range.
    for given in [json!({"mood": "dark"}), json!({"steps": 99})] {
        let r = b
            .again(json!({"asset": a["id"], "mode": "change", "inputs": given, "actor": human()}))
            .await;
        assert_eq!(r.status, 400, "{given}: {}", r.text());
    }
}

#[tokio::test]
async fn the_first_run_pins_every_declared_model_even_one_the_code_skipped() {
    let b = bench().await;
    // The code runs only fam-test; depth-test is declared (a branch it did not take).
    let r = b
        .save(json!({"name": "Branchy", "code": format!("{CODE}#skip:depth-test\n"), "inputs": form(), "models": ["fam-test", "depth-test"],
            "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let job = b.ran("branchy", inputs()).await;
    b.made(&job).await;
    let pin = &b.pins().await["branchy"];
    assert_eq!(pin["models"]["fam-test"]["familyVersion"], b.fv(), "{pin}");
    // Its version only (no step: no variants), so a later change of it is seen.
    let skipped = &pin["models"]["depth-test"];
    assert!(skipped.is_object(), "{pin}");
    assert!(skipped.get("variants").is_none(), "{pin}");
}

#[tokio::test]
async fn saved_from_a_technique_result_the_form_is_that_version_s() {
    let b = bench().await;
    b.saved("Anime", CODE, false).await;
    let job = b.ran("anime", inputs()).await;
    let a = b.made(&job).await.remove(0);
    // Its labels, bounds and defaults, not a form made again from the card's keys.
    let r = b
        .save(json!({"from": {"asset": a["id"]}, "name": "Anime again", "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["inputs"], form_kept());
}

#[tokio::test]
async fn a_pinned_version_no_longer_kept_runs_the_newest_and_says_so() {
    let b = bench().await;
    b.saved("Anime", CODE, false).await;
    let v2 = format!("{CODE}# v2\n");
    b.saved("Anime", &v2, true).await;
    // This project pins version 9, which the technique does not keep (a project from another PC).
    let r = b
        .core
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [{"op": "setTechniquePin", "technique": "anime",
                "pin": {"version": 9, "models": {}}}]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let job = b.ran("anime", inputs()).await;
    assert_eq!(job["technique"]["version"], 2);
    assert_eq!(job["technique"]["note"], "pinnedVersionGone");
    let a = b.made(&job).await.remove(0);
    assert_eq!(b.got("pipeline").pop().unwrap()["code"], v2);
    assert_eq!(a["meta"]["recipe"]["technique"]["version"], 2);
    assert_eq!(
        a["meta"]["recipe"]["technique"]["note"],
        "pinnedVersionGone"
    );
}

#[tokio::test]
async fn path_safety_of_code_and_preview_files() {
    let b = bench().await;
    b.saved("Anime", CODE, false).await;
    let root = b.techniques();
    std::fs::write(root.join("secret.py"), "print('not a technique')").unwrap();
    // Records written by hand that name files outside their folder, another version's code, or another id are not
    // trusted: not listed, not run, their code not served.
    let base: Value =
        serde_json::from_slice(&std::fs::read(root.join("anime").join("technique.json")).unwrap())
            .unwrap();
    for (id, change) in [
        ("up", json!({"code": "../secret.py"})),
        (
            "abs",
            json!({"code": root.join("secret.py").to_string_lossy()}),
        ),
        ("other", json!({"code": "v2-pipeline.py"})),
        ("hidden", json!({"code": ".v1-pipeline.py"})),
        ("pic", json!({"preview": "../anime/v1-pipeline.py"})),
        ("named", json!({"id": "anime"})),
    ] {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let mut rec = base.clone();
        rec["id"] = json!(id);
        rec["name"] = json!(format!("Hand {id}"));
        for (k, v) in change.as_object().unwrap() {
            rec[k] = v.clone();
        }
        std::fs::write(dir.join("v1-pipeline.py"), CODE).unwrap();
        std::fs::write(dir.join("v2-pipeline.py"), CODE).unwrap();
        std::fs::write(dir.join("technique.json"), rec.to_string()).unwrap();
        assert!(b.listed(id).await.is_null(), "{id}");
        let r = b
            .use_technique(id, json!({"inputs": inputs(), "actor": human()}))
            .await;
        assert_eq!(r.status, 404, "{id}: {}", r.text());
        assert_eq!(
            b.core
                .get(&format!("/api/techniques/{id}/code"))
                .await
                .status,
            404,
            "{id}"
        );
    }
    // The code file itself must be a file in the folder.
    std::fs::remove_file(root.join("anime").join("v1-pipeline.py")).unwrap();
    std::fs::create_dir_all(root.join("anime").join("v1-pipeline.py")).unwrap();
    let r = b
        .use_technique("anime", json!({"inputs": inputs(), "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "TechniqueCodeMissing");
    assert_eq!(b.core.get("/api/techniques/anime/code").await.status, 404);
    // Ids and file names from a request never leave the folder.
    for path in [
        "/api/techniques/..%2Fsecret/code",
        "/api/techniques/anime/code?version=0",
        "/api/techniques/anime/picture/..%2Fsecret.py",
        "/api/techniques/anime/picture/technique.json",
        "/api/techniques/anime/picture/v1-pipeline.py",
    ] {
        let r = b.core.get(path).await;
        assert!([400, 404].contains(&r.status), "{path}: {}", r.text());
    }
    let r = b
        .use_technique("..%2Fsecret", json!({"inputs": inputs(), "actor": human()}))
        .await;
    assert!([400, 404].contains(&r.status), "{}", r.text());
    assert!(b.got("pipeline").is_empty());
    // A preview saved from a card is served as a picture.
    let job = b
        .started(json!({"code": CODE, "models": ["fam-test"], "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    let a = b.made(&job).await.remove(0);
    let r = b
        .save(json!({"from": {"asset": a["id"]}, "name": "Pictured", "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = b
        .core
        .get("/api/techniques/pictured/picture/v1-preview.png")
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}
