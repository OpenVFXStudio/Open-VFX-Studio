//! Pipeline runs (stage 3c, Decisions 1, 3, 4, 5): `POST /api/pipelines/run` sends code the agent wrote to the
//! engine's `pipeline` op with every declared model (a family: its pick and files; a one-shot model: `oneShot`), the
//! declared add-ons' records and the inputs (assets by id become their paths; a seed is always set). One-shot models
//! run inline in the same GPU-lane job when the engine asks (the callback). The results land in one undoable step, each
//! with the code on its recipe card; Make again runs the card's code again. No approval step, for agents or people.
//!
//! A fake spawner plays the engine (the `pipeline` op, asks and answers) and the one-shot runner processes; no Python
//! or GPU is used.
use crate::common;
use crate::pipeline_bench;

use std::path::PathBuf;
use std::time::Duration;

use common::*;
use ovs_core::models::recipe_card::family_version;
use pipeline_bench::*;
use serde_json::{Value, json};

#[tokio::test]
async fn human_runs_a_pipeline_and_gets_assets_with_the_code_on_the_card() {
    let b = bench().await;
    let code = format!("{CODE}#two\n");
    let job = b
        .started(
            json!({"code": code, "name": "Two pictures", "models": ["fam-test"],
            "inputs": {"prompt": "a cat"}, "actor": human()}),
        )
        .await;
    assert_eq!(job["kind"], "pipeline");
    let assets = b.made(&job).await;
    assert_eq!(assets.len(), 2);

    // The engine got the code, the family's pick and files, and the inputs with a seed.
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(req["code"], code);
    assert_eq!(req["name"], "Two pictures");
    let fam = &req["models"]["fam-test"];
    assert!(
        fam["family"].as_str().unwrap().ends_with("pipe-fam"),
        "{req}"
    );
    assert!(fam["pick"]["transformer"]["variant"].is_string(), "{req}");
    assert!(fam["files"].is_object(), "{req}");
    assert_eq!(req["addons"], json!({}));
    assert_eq!(req["inputs"]["prompt"], "a cat");
    let seed = req["inputs"]["seed"].as_i64().unwrap();
    assert!((0..=i64::from(u32::MAX)).contains(&seed));
    let out = PathBuf::from(req["out"].as_str().unwrap());
    assert_eq!(
        out,
        b.proj.join("generated").join(job["id"].as_str().unwrap())
    );

    // Each asset carries the code on its card, the steps the engine reported and the model's licence.
    let fv = family_version(&b.m.family("pipe-fam").unwrap(), &b.m.engine_src);
    for (i, a) in assets.iter().enumerate() {
        let card = &a["meta"]["recipe"];
        assert_eq!(card["v"], 1);
        assert_eq!(card["model"], "fam-test");
        assert_eq!(card["modelName"], "Two pictures");
        assert_eq!(card["index"], i);
        assert_eq!(card["seed"], seed);
        assert_eq!(card["inputs"], json!({"prompt": "a cat", "seed": seed}));
        assert_eq!(card["engine"]["torch"], "2.7.0+cu128");
        assert_eq!(card["engine"]["ovs"], ovs_core::VERSION);
        assert!(card.get("family").is_none(), "{card}");
        let p = &card["pipeline"];
        assert_eq!(p["code"], code);
        assert_eq!(p["sha256"], sha(&code));
        assert_eq!(p["name"], "Two pictures");
        assert_eq!(p["models"], json!(["fam-test"]));
        assert_eq!(p["addons"], json!([]));
        assert_eq!(
            p["steps"],
            json!([{"model": "fam-test", "familyVersion": fv, "variants": picked(&req, "fam-test")}])
        );
        assert!(card.get("technique").is_none(), "{card}");
        assert_eq!(a["meta"]["made"]["model"], "fam-test");
        assert_eq!(a["meta"]["made"]["pipeline"], true);
        assert_eq!(
            a["meta"]["made"]["status"],
            json!({"use": "commercial", "credit": false})
        );
        assert!(
            a["path"]
                .as_str()
                .unwrap()
                .starts_with(&format!("generated/{}/", job["id"].as_str().unwrap()))
        );
    }

    // One undo takes both pictures.
    let entries = b.core.get("/api/history?summary=1").await.json()["entries"]
        .as_array()
        .unwrap()
        .clone();
    let last = entries.last().unwrap()["id"].as_str().unwrap().to_string();
    let r = b
        .core
        .post("/api/undo", json!({"entryId": last, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    for a in &assets {
        assert!(b.asset(a["id"].as_str().unwrap()).await.is_null());
    }
}

#[tokio::test]
async fn agent_runs_a_pipeline_without_an_approval() {
    let b = bench().await;
    let job = b
        .started(
            json!({"code": CODE, "models": ["fam-test"], "inputs": {"prompt": "x", "seed": 7},
            "actor": agent()}),
        )
        .await;
    let assets = b.made(&job).await;
    assert_eq!(assets.len(), 1);
    assert_eq!(b.got("pipeline")[0]["inputs"]["seed"], 7);
    assert_eq!(assets[0]["meta"]["recipe"]["seed"], 7);
    // No name: the card says the first model's.
    assert_eq!(assets[0]["meta"]["recipe"]["modelName"], "Fam Test");
    // Nothing waits for the user.
    let approvals = b.core.get("/api/models/approvals").await.json();
    assert_eq!(approvals["approvals"], json!([]), "{approvals}");
}

#[tokio::test]
async fn too_long_code() {
    let b = bench().await;
    let long = format!("{CODE}#{}\n", "x".repeat(64 * 1024));
    let r = b
        .run(json!({"code": long, "models": ["fam-test"], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(error(&r)["code"], "PipelineTooLong");
    assert_eq!(error(&r)["max"], 64 * 1024);
    let r = b
        .run(json!({"code": "  ", "models": ["fam-test"], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .run(json!({"code": CODE, "models": ["fam-test"], "seed": 3, "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "an unknown key: {}", r.text());
    let r = b
        .run(
            json!({"code": CODE, "models": ["fam-test"], "inputs": {"seed": -1}, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "a seed out of range: {}", r.text());
    assert!(b.got("pipeline").is_empty());
}

#[tokio::test]
async fn an_import_that_is_not_there_is_refused_before_the_job_waits() {
    let b = bench().await;
    let code = format!("{CODE}\n#lacks: soundfile\n");
    let r = b
        .run(json!({"code": code, "models": ["fam-test"], "actor": agent()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let e = error(&r);
    assert_eq!(e["code"], "PipelineImports");
    assert_eq!(e["missing"], json!(["soundfile"]));
    let said = e["message"].as_str().unwrap();
    let line = code.lines().count();
    assert!(
        said.starts_with(&format!("pipeline.py line {line}: soundfile is not in")),
        "{said}"
    );
    assert!(said.contains("kit.open_audio(path)"), "{said}");
    let jobs = b.core.handle().service().jobs().list();
    assert!(jobs.is_empty(), "no job was queued");
    assert_eq!(b.got("imports")[0]["code"], code);
}

#[tokio::test]
async fn undeclared_or_missing_model() {
    let b = bench().await;
    let r = b
        .run(json!({"code": CODE, "models": [], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b.run(json!({"code": CODE, "actor": human()})).await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .run(json!({"code": CODE, "models": ["fam-test", "fam-test"], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "declared twice: {}", r.text());

    let r = b
        .run(json!({"code": CODE, "models": ["fam-test", "off-test"], "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = error(&r);
    assert_eq!(e["code"], "ModelNotInstalled");
    assert_eq!(e["model"], "off-test");
    assert_eq!(e["whyCode"], "modelNotInstalled");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("install_model off-test"),
        "{e}"
    );
    let r = b
        .run(json!({"code": CODE, "models": ["no-such-model"], "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["model"], "no-such-model");
    assert_eq!(error(&r)["whyCode"], "modelUnavailable");
    assert!(b.got("pipeline").is_empty());

    // A callback for a one-shot model the pipeline did not declare, or for a family model, is refused: the error
    // reaches the code, and no runner starts.
    for (model, words) in [
        ("pose-test", "did not declare"),
        ("fam-test", "not a one-shot model"),
    ] {
        let code = format!("{CODE}#ask:{model}\n");
        let job = b
            .started(json!({"code": code, "models": ["fam-test", "depth-test"], "actor": human()}))
            .await;
        let j = b.end(job["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "failed", "{j}");
        let msg = j["error"].as_str().unwrap();
        assert!(msg.starts_with("pipeline.py line 3: "), "{msg}");
        assert!(msg.contains(words), "{msg}");
    }
    assert!(b.got("generate").is_empty());
}

#[tokio::test]
async fn addon_that_fits_no_model() {
    let b = bench().await;
    let r = b
        .run(json!({"code": CODE, "models": ["fam-test"], "addons": ["elsewhere"], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(error(&r)["code"], "AddonDoesNotFit");
    assert_eq!(error(&r)["addon"], "elsewhere");
    // A one-shot model takes no add-ons.
    let r = b
        .run(json!({"code": CODE, "models": ["depth-test"], "addons": ["style"], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(error(&r)["code"], "AddonDoesNotFit");
    let r = b
        .run(json!({"code": CODE, "models": ["fam-test"], "addons": ["gone"], "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "AddonMissing");
    assert_eq!(error(&r)["addon"], "gone");
    assert!(b.got("pipeline").is_empty());

    // One that fits goes to the engine as its record (no per-run fields), and on the card by version.
    let job = b
        .started(json!({"code": CODE, "models": ["fam-test"], "addons": ["style"], "inputs": {"prompt": "x"},
            "actor": human()}))
        .await;
    let a = b.made(&job).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    let rec = &req["addons"]["style"];
    assert_eq!(rec["id"], "style");
    assert_eq!(rec["kind"], "lora");
    assert_eq!(rec["weight"], "a.safetensors");
    assert_eq!(rec["bytes"], 1000);
    assert!(rec["dir"].as_str().unwrap().contains("style"), "{rec}");
    assert!(rec.get("strength").is_none(), "{rec}");
    assert_eq!(
        a["meta"]["recipe"]["pipeline"]["addons"],
        json!([{"id": "style", "kind": "lora", "revision": ADDON_REV, "sha256": SHA_WEIGHT}])
    );
    assert_eq!(a["meta"]["made"]["addons"][0]["id"], "style");
}

#[tokio::test]
async fn asset_inputs_become_paths_and_unknown_or_foreign_ids_are_refused() {
    let b = bench().await;
    let inputs = json!({"picture": {"asset": "ref"}, "more": {"list": [{"asset": "ref"}, "text"]}, "prompt": "x"});
    let job = b
        .started(json!({"code": CODE, "models": ["fam-test"], "inputs": inputs, "actor": human()}))
        .await;
    let a = b.made(&job).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    let path = |v: &Value| PathBuf::from(v.as_str().unwrap());
    let want = b.proj.join("media").join("ref.png");
    assert_eq!(
        path(&req["inputs"]["picture"]).canonicalize().unwrap(),
        want.canonicalize().unwrap()
    );
    assert!(path(&req["inputs"]["picture"]).is_absolute());
    assert_eq!(
        path(&req["inputs"]["more"]["list"][0])
            .canonicalize()
            .unwrap(),
        want.canonicalize().unwrap()
    );
    assert_eq!(req["inputs"]["more"]["list"][1], "text");
    // The card keeps the asset ids, never a path.
    let card_inputs = &a["meta"]["recipe"]["inputs"];
    assert_eq!(card_inputs["picture"], json!({"asset": "ref"}));
    assert_eq!(card_inputs["more"]["list"][0], json!({"asset": "ref"}));

    // Another project's asset, a path, a file name: none is an asset of this project.
    let before = b.got("pipeline").len();
    let other = b.proj.join("media").join("ref.png");
    for id in [
        json!("asset-of-another-project"),
        json!(other.to_string_lossy()),
        json!("media/ref.png"),
        json!("../ref"),
        json!(5),
    ] {
        let r = b
            .run(
                json!({"code": CODE, "models": ["fam-test"], "inputs": {"deep": [{"asset": id}]},
                "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 400, "{id}: {}", r.text());
        assert_eq!(error(&r)["code"], "UnknownAsset", "{id}");
    }
    assert_eq!(b.got("pipeline").len(), before);
}

#[tokio::test]
async fn the_callback_runs_a_one_shot_model_inline_and_errors_reach_the_code() {
    let b = bench().await;
    let code = format!("{CODE}#ask:depth-test\n");
    let job = b
        .started(
            json!({"code": code, "models": ["fam-test", "depth-test"], "inputs": {"prompt": "x"},
            "actor": human()}),
        )
        .await;
    let a = b.made(&job).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(req["models"]["depth-test"], json!({"oneShot": true}));
    // The one-shot model ran once, offline, in its own process, writing into the ask's folder.
    let runs = b.got("generate");
    assert_eq!(runs.len(), 1);
    let one = &runs[0];
    assert_eq!(one["model"], "depth-test");
    assert_eq!(one["runner"], "depth");
    assert_eq!(one["envOffline"], true);
    assert_eq!(one["offline"], true);
    let ask_out = PathBuf::from(req["out"].as_str().unwrap())
        .join("_work")
        .join("ask-1");
    assert_eq!(PathBuf::from(one["out"].as_str().unwrap()), ask_out);
    assert!(one["inputs"]["image"].as_str().unwrap().ends_with("in.png"));
    // The engine got the answer for its ask: the runner's result.
    let answers = b.got("answer");
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["id"], job["id"]);
    assert_eq!(answers[0]["ask"], 1);
    assert_eq!(answers[0]["result"]["kind"], "image");
    assert_eq!(answers[0]["result"]["files"], json!(["map.png"]));
    assert!(answers[0].get("error").is_none());
    // In the same job: no other model job started (the picture's own thumbnail job aside).
    let jobs = b.core.get("/api/jobs").await.json();
    let list = jobs.as_array().or(jobs["jobs"].as_array()).unwrap().clone();
    let others: Vec<&Value> = list.iter().filter(|j| j["kind"] != "thumbs").collect();
    assert_eq!(others.len(), 1, "{jobs}");
    // The steps list both models; the card's licence is the strictest of the two.
    let steps = &a["meta"]["recipe"]["pipeline"]["steps"];
    assert_eq!(steps[1]["model"], "depth-test");
    assert_eq!(steps[1]["familyVersion"], RUNNER_REV);
    assert!(steps[1].get("variants").is_none(), "{steps}");

    // A one-shot model that fails: its error reaches the code as the answer's error, and the job fails with the
    // code's line; the lane is free for the next run.
    let code = format!("{CODE}#ask:depth-test #fail\n");
    let job = b
        .started(json!({"code": code, "models": ["fam-test", "depth-test"], "actor": human()}))
        .await;
    let j = b.end(job["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    let answers = b.got("answer");
    assert_eq!(
        answers.last().unwrap()["error"],
        "the depth model found no picture"
    );
    assert_eq!(
        j["error"],
        "pipeline.py line 3: the depth model found no picture"
    );
    let job = b
        .started(json!({"code": CODE, "models": ["fam-test"], "actor": human()}))
        .await;
    assert_eq!(b.made(&job).await.len(), 1);
}

/// A waiting pipeline is timed by earlier runs of its own code; one that never ran has no estimate, and the GPU's
/// "free in" is unknown with it. (It was the time of the last pipeline of any kind.)
#[tokio::test]
async fn a_waiting_pipeline_is_timed_by_its_own_code_or_not_at_all() {
    let b = bench().await;
    let ask = |marks: &str, inputs: Value| {
        json!({"code": format!("{CODE}{marks}\n"), "models": ["fam-test", "depth-test"], "inputs": inputs,
            "actor": agent()})
    };
    // Four pictures of 512 wide, once.
    let known = json!({"prompt": "a cat on a mat", "width": 512, "n": 4});
    let job = b.started(ask("#known", known.clone())).await;
    b.made(&job).await;
    let running = b
        .started(ask("#ask:depth-test #hold", json!({"prompt": "x"})))
        .await;
    let mut waiting = vec![];
    for (marks, inputs) in [
        ("#known", known.clone()),
        (
            "#known",
            json!({"prompt": "another picture altogether", "width": 768, "n": 4, "seed": 5}),
        ),
        (
            "#known",
            json!({"prompt": "a cat on a mat", "width": 512, "n": 40}),
        ),
        ("#new", known),
    ] {
        waiting.push(b.started(ask(marks, inputs)).await);
    }
    let s = b.core.get("/api/status").await.json();
    let gpu = &s["lanes"]["gpu"];
    let q = gpu["queued"].as_array().unwrap();
    assert_eq!(q.len(), 4, "{s}");
    let sec = |i: usize| q[i]["etaSec"].as_f64();
    assert!(sec(0).is_some() && q[0]["guess"] == true, "{s}");
    assert!(
        (sec(1).unwrap() - 1.5 * sec(0).unwrap()).abs() < 1e-6,
        "{s}"
    );
    for i in [2, 3] {
        assert_eq!(sec(i), None, "{s}");
        let why = q[i]["noEstimate"].as_str().unwrap();
        assert!(why.contains("not finished a job like this one"), "{s}");
    }
    assert!(gpu["running"][0]["noEstimate"].is_string(), "{s}");
    assert!(s["freeInSec"].is_null(), "{s}");
    for j in waiting.iter().rev().chain([&running]) {
        let id = j["id"].as_str().unwrap();
        b.core
            .post(&format!("/api/jobs/{id}/cancel"), json!({}))
            .await;
    }
    assert_eq!(
        b.end(running["id"].as_str().unwrap()).await["state"],
        "cancelled"
    );
}

#[tokio::test]
async fn cancel_kills_a_stuck_pipeline_and_the_lane_frees() {
    let b = bench().await;
    // Stuck in the code: the engine answers nothing, not even the cancel; it is killed after the limit.
    let job = b
        .started(
            json!({"code": format!("{CODE}#stuck\n"), "models": ["fam-test"], "actor": human()}),
        )
        .await;
    let id = job["id"].as_str().unwrap().to_string();
    for _ in 0..500 {
        if !b.got("pipeline").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let started = std::time::Instant::now();
    let r = b
        .core
        .post(&format!("/api/jobs/{id}/cancel"), json!({}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = b.end(&id).await;
    assert_eq!(j["state"], "cancelled", "{j}");
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(4) && took < Duration::from_secs(9),
        "{took:?}"
    );
    assert_eq!(b.got("cancel").len(), 1);
    let left = |id: &str| b.proj.join("generated").join(id).exists();
    assert!(!left(&id), "a cancelled run leaves its folder");
    // The next run starts a fresh engine and works.
    let readies_before = b.engine_spawns();
    let job = b
        .started(json!({"code": CODE, "models": ["fam-test"], "actor": human()}))
        .await;
    assert_eq!(b.made(&job).await.len(), 1);
    assert_eq!(b.engine_spawns(), readies_before + 1);

    // Stopped while a one-shot model runs for it: the runner is killed, the engine told, the job ends cancelled
    // at once, and the lane frees.
    let job = b
        .started(json!({"code": format!("{CODE}#ask:depth-test #hold\n"),
            "models": ["fam-test", "depth-test"], "actor": human()}))
        .await;
    let id = job["id"].as_str().unwrap().to_string();
    for _ in 0..500 {
        if b.got("generate").len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(b.got("generate").len(), 1);
    let started = std::time::Instant::now();
    b.core
        .post(&format!("/api/jobs/{id}/cancel"), json!({}))
        .await;
    let j = b.end(&id).await;
    assert_eq!(j["state"], "cancelled", "{j}");
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(b.got("cancel").len(), 2);
    assert!(!left(&id), "a cancelled run leaves its folder");
    assert!(b.got("answer").is_empty());
    let job = b
        .started(json!({"code": CODE, "models": ["fam-test"], "actor": human()}))
        .await;
    assert_eq!(b.made(&job).await.len(), 1);
}

#[tokio::test]
async fn make_again_exact_forces_variants_and_more_changes_the_seed() {
    let b = bench().await;
    let code = format!("{CODE}# again\n");
    put_addon(&b.m, "style", "lora", json!({}));
    b.put_card(
        "src",
        b.pipeline_card(
            &code,
            json!({"prompt": "a cat", "seed": 4242, "picture": {"asset": "ref"}}),
        ),
    )
    .await;

    let r = b
        .again(json!({"asset": "src", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let jobs = r.json()["jobs"].as_array().unwrap().clone();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["kind"], "pipeline");
    let a = b.made(&jobs[0]).await.remove(0);
    let req = b.got("pipeline").pop().unwrap();
    assert_eq!(req["code"], code);
    assert_eq!(
        picked(&req, "fam-test"),
        json!({"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"})
    );
    assert_eq!(req["inputs"]["seed"], 4242);
    assert_eq!(req["inputs"]["prompt"], "a cat");
    assert!(PathBuf::from(req["inputs"]["picture"].as_str().unwrap()).is_absolute());
    assert!(req["addons"]["style"].is_object());
    let card = &a["meta"]["recipe"];
    assert_eq!(card["from"], json!({"asset": "src", "mode": "exact"}));
    assert!(card.get("approximate").is_none(), "{card}");
    assert_eq!(card["pipeline"]["code"], code);
    assert_eq!(card["inputs"]["picture"], json!({"asset": "ref"}));
    assert_eq!(card["seed"], 4242);

    // More: new seeds, the variants left to this PC.
    let r = b
        .again(json!({"asset": "src", "mode": "more", "count": 2, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let jobs = r.json()["jobs"].as_array().unwrap().clone();
    assert_eq!(jobs.len(), 2);
    let mut seeds = vec![];
    for j in &jobs {
        let a = b.made(j).await.remove(0);
        assert_eq!(a["meta"]["recipe"]["from"]["mode"], "more");
        seeds.push(a["meta"]["recipe"]["seed"].as_i64().unwrap());
    }
    assert!(seeds.iter().all(|s| *s != 4242), "{seeds:?}");
    assert_ne!(seeds[0], seeds[1]);
    let reqs = b.got("pipeline");
    for req in &reqs[reqs.len() - 2..] {
        assert_eq!(picked(req, "fam-test")["transformer"], "bf16");
        assert_ne!(req["inputs"]["seed"], 4242);
    }

    // Change: the inputs overlaid.
    let r = b
        .again(json!({"asset": "src", "mode": "change", "inputs": {"prompt": "a dog"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let a = b.made(&r.json()["jobs"][0]).await.remove(0);
    assert_eq!(a["meta"]["recipe"]["inputs"]["prompt"], "a dog");
    assert_ne!(a["meta"]["recipe"]["seed"], 4242);

    // The family's code changed since: exact still runs, marked approximate.
    let mut changed = b.pipeline_card(&code, json!({"prompt": "a cat", "seed": 4242}));
    changed["pipeline"]["steps"][0]["familyVersion"] = json!("000000000000");
    b.put_card("old", changed).await;
    let r = b
        .again(json!({"asset": "old", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let a = b.made(&r.json()["jobs"][0]).await.remove(0);
    assert_eq!(a["meta"]["recipe"]["approximate"], "familyChanged");

    // A variant that is not installed: refused by name, unless allowed (then not exact).
    install(&b.m, "fam-test", &[("transformer", "q4")]);
    let r = b
        .again(json!({"asset": "src", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "VariantMissing");
    assert_eq!(error(&r)["model"], "fam-test");
    assert_eq!(error(&r)["part"], "transformer");
    let r = b
        .again(json!({"asset": "src", "mode": "exact", "allowNotExact": true, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.json()["notExact"],
        json!({"fam-test": {"transformer": "q4"}})
    );
    let a = b.made(&r.json()["jobs"][0]).await.remove(0);
    let step = &a["meta"]["recipe"]["pipeline"]["steps"][0];
    assert_eq!(step["notExact"], json!({"transformer": "q4"}));
    install(&b.m, "fam-test", &[]);

    // An input picture gone: refused by name.
    let mut gone = b.pipeline_card(
        &code,
        json!({"prompt": "x", "seed": 1, "picture": {"asset": "nope"}}),
    );
    gone["seed"] = json!(1);
    b.put_card("gone", gone).await;
    let r = b
        .again(json!({"asset": "gone", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "InputMissing");
    assert_eq!(error(&r)["asset"], "nope");
}

#[tokio::test]
async fn licence_is_the_strictest_of_what_was_declared() {
    let b = bench().await;
    let job = b
        .started(
            json!({"code": CODE, "models": ["fam-test", "depth-test"], "addons": ["style"],
            "actor": human()}),
        )
        .await;
    let a = b.made(&job).await.remove(0);
    let made = &a["meta"]["made"];
    // The depth model was declared but never called: it still counts.
    assert_eq!(
        made["status"],
        json!({"use": "nonCommercial", "credit": true})
    );
    assert_eq!(
        made["label"],
        json!({"use": "nonCommercial", "credit": true})
    );
    assert_eq!(made["licence"], "cc-by-nc-4.0");
    let models = made["models"].as_array().unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0]["id"], "fam-test");
    assert_eq!(models[0]["licence"], "apache-2.0");
    assert_eq!(models[1]["id"], "depth-test");
    assert_eq!(models[1]["name"], "Depth Test");
    assert_eq!(models[1]["licence"], "cc-by-nc-4.0");

    // The render's licence notes name each model by its own licence.
    let p = b.core.get("/api/project").await.json();
    let seq = p["project"]["mainSequence"].as_str().unwrap().to_string();
    let seqv = b.core.get(&format!("/api/sequence/{seq}")).await.json();
    let track = seqv["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut clip = clip_op(&seq, &track, "c1", 0, 1);
    clip["item"]["asset"] = a["id"].clone();
    let r = b
        .core
        .post("/api/ops", json!({"actor": human(), "ops": [clip]}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let notes = b
        .core
        .get(&format!("/api/render/licences?sequence={seq}"))
        .await
        .json();
    assert_eq!(
        notes["status"],
        json!({"use": "nonCommercial", "credit": true})
    );
    let items = notes["items"].as_array().unwrap();
    // Only the non-commercial model is listed (a commercial one asks nothing), under its own licence.
    assert_eq!(items.len(), 1, "{notes}");
    assert_eq!(items[0]["name"], "Depth Test");
    assert_eq!(items[0]["licence"], "cc-by-nc-4.0");
}

#[tokio::test]
async fn three_a_and_three_b_cards_still_make_again() {
    let b = bench().await;
    let fam = b.m.family("pipe-fam").unwrap();
    let mut engine = versions();
    engine["ovs"] = json!(ovs_core::VERSION);
    // A 3a card, as written before pipelines.
    let card_3a = json!({
        "v": 1, "model": "fam-test", "modelName": "Fam Test", "family": "pipe-fam",
        "familyVersion": family_version(&fam, &b.m.engine_src),
        "variants": {"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"},
        "quality": "balanced", "addons": [], "inputs": {"prompt": "a cat", "seed": 9}, "seed": 9,
        "size": {"width": 1, "height": 1}, "engine": engine, "gpu": "NVIDIA Test GPU", "at": 1
    });
    // A 3b card: a look's, with its style.
    let mut card_3b = card_3a.clone();
    card_3b["look"] = json!({"id": "neon", "version": 2});
    card_3b["style"] = json!({"before": "neon", "after": "glow"});
    b.put_card("a3", card_3a).await;
    b.put_card("b3", card_3b).await;
    for (asset, look) in [
        ("a3", Value::Null),
        ("b3", json!({"id": "neon", "version": 2})),
    ] {
        let r = b
            .again(json!({"asset": asset, "mode": "exact", "actor": human()}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        let job = r.json()["jobs"][0].clone();
        assert_eq!(job["kind"], "generate");
        let a = b.made(&job).await.remove(0);
        let run = b.got("run").pop().unwrap();
        let picked: serde_json::Map<String, Value> = run["pick"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(p, c)| (p.clone(), c["variant"].clone()))
            .collect();
        assert_eq!(
            Value::Object(picked),
            json!({"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"})
        );
        assert_eq!(run["inputs"]["seed"], 9);
        let card = &a["meta"]["recipe"];
        assert_eq!(card["from"], json!({"asset": asset, "mode": "exact"}));
        assert!(card.get("pipeline").is_none(), "{card}");
        assert!(card.get("technique").is_none(), "{card}");
        assert!(card.get("approximate").is_none(), "{card}");
        if look.is_null() {
            assert!(card.get("look").is_none());
            assert_eq!(run["inputs"]["prompt"], "a cat");
        } else {
            assert_eq!(card["look"], look);
            assert_eq!(run["inputs"]["prompt"], "neon a cat glow");
        }
    }
}

#[tokio::test]
async fn results_outside_the_run_folder_fail_and_a_file_given_twice_is_imported_once() {
    let b = bench().await;
    let assets = |p: &Value| p["project"]["assets"].as_object().unwrap().len();
    let before = assets(&b.core.get("/api/project").await.json());
    // The engine names a file outside `generated/<job>`: the project's own picture, or one beside the folder.
    for marker in ["#outside", "#escape"] {
        let job = b
            .started(json!({"code": format!("{CODE}{marker}\n"), "models": ["fam-test"], "actor": human()}))
            .await;
        let j = b.end(job["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "failed", "{marker}: {j}");
        assert!(
            j["error"]
                .as_str()
                .unwrap()
                .contains("not a file in its folder"),
            "{marker}: {j}"
        );
    }
    assert_eq!(assets(&b.core.get("/api/project").await.json()), before);

    // The same file returned twice (by its path and by its name) is one asset.
    let job = b
        .started(json!({"code": format!("{CODE}#dup\n"), "models": ["fam-test"], "actor": human()}))
        .await;
    assert_eq!(b.made(&job).await.len(), 1);
    assert_eq!(assets(&b.core.get("/api/project").await.json()), before + 1);
}

#[tokio::test]
async fn the_callback_refuses_a_folder_outside_the_run_and_a_model_no_longer_installed() {
    let b = bench().await;
    // The ask's folder must be a folder inside the run's, not the run's own (however written), nor beside it, nor
    // relative.
    for kind in ["self", "up", "sibling", "rel"] {
        let code = format!("{CODE}#ask:depth-test #askout:{kind}\n");
        let job = b
            .started(json!({"code": code, "models": ["fam-test", "depth-test"], "actor": human()}))
            .await;
        let j = b.end(job["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "failed", "{kind}: {j}");
        let msg = j["error"].as_str().unwrap();
        assert!(
            msg.contains("not inside the pipeline's folder"),
            "{kind}: {msg}"
        );
    }
    assert!(b.got("generate").is_empty());

    // The model was uninstalled after the run was accepted: the ask is refused, and no runner starts.
    let job = b
        .started(json!({"code": format!("{CODE}#ask:depth-test #waitgo\n"), "models": ["fam-test", "depth-test"],
            "actor": human()}))
        .await;
    std::fs::remove_file(b.m.paths.marker("depth-test")).unwrap();
    let out = b.proj.join("generated").join(job["id"].as_str().unwrap());
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("go"), "").unwrap();
    let j = b.end(job["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    assert!(
        j["error"]
            .as_str()
            .unwrap()
            .contains("is not installed any more"),
        "{j}"
    );
    assert!(b.got("generate").is_empty());
}

#[tokio::test]
async fn one_shot_progress_stays_where_the_pipeline_is() {
    let b = bench().await;
    // The engine says 0.5 (the job: 0.475), then asks; the one-shot model says 0.9 of its own work, which must not
    // move the job's bar.
    let job = b
        .started(json!({"code": format!("{CODE}#ask:depth-test #hold\n"),
            "models": ["fam-test", "depth-test"], "actor": human()}))
        .await;
    let id = job["id"].as_str().unwrap().to_string();
    for _ in 0..500 {
        if b.got("generate").len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let j = b.core.get(&format!("/api/jobs/{id}")).await.json();
    let p = j["progress"].as_f64().unwrap();
    assert!((p - 0.475).abs() < 1e-6, "{j}");
    b.core
        .post(&format!("/api/jobs/{id}/cancel"), json!({}))
        .await;
    assert_eq!(b.end(&id).await["state"], "cancelled");
}

/// Starts a pipeline that asks `asks` one after the other; its job's id.
async fn asking(b: &Bench, asks: &str) -> String {
    let job = b
        .started(json!({"code": format!("{CODE}#asks:{asks}\n"), "inputs": {"prompt": "x"}, "actor": human(),
            "models": ["fam-test", "depth-test", "voice-test"]}))
        .await;
    job["id"].as_str().unwrap().to_string()
}

/// [`asking`], and the job when it ended.
async fn asked(b: &Bench, asks: &str) -> Value {
    b.end(&asking(b, asks).await).await
}

/// The process each call of the kept model ran in.
fn pids(b: &Bench) -> Vec<i64> {
    b.got("keep")
        .iter()
        .map(|j| j["pid"].as_i64().unwrap())
        .collect()
}

/// How the kept processes that were told to end did.
fn ends(b: &Bench) -> Vec<Value> {
    b.got("gone").iter().map(|g| g["how"].clone()).collect()
}

#[tokio::test]
async fn a_model_that_may_stay_loaded_is_loaded_once_for_a_pipeline() {
    let b = bench().await;
    let j = asked(&b, "voice-test,voice-test,voice-test").await;
    assert_eq!(j["state"], "done", "{j}");
    let req = b.got("pipeline").pop().unwrap();
    let voice = json!({"oneShot": true, "keepLoaded": true});
    assert_eq!(req["models"]["voice-test"], voice);
    assert_eq!(req["models"]["depth-test"], json!({"oneShot": true}));
    assert_eq!(pids(&b), [1, 1, 1]);
    assert_eq!(b.got("kept"), [json!({"op": "kept", "envOffline": true})]);
    // Each call is the job a process of its own would get, and gets its own answer.
    for (i, c) in b.got("keep").iter().enumerate() {
        assert_eq!(c["call"], i + 1);
        assert_eq!(c["inputs"]["seed"], i);
        assert_eq!(c["model"], "voice-test");
        assert_eq!(c["offline"], true);
        let answer = &b.got("answer")[i];
        assert_eq!(answer["result"]["files"], json!(["line.wav"]), "{answer}");
        let made = PathBuf::from(c["out"].as_str().unwrap()).join("line.wav");
        assert_eq!(std::fs::read_to_string(made).unwrap(), format!("seed {i}"));
    }
    // It goes with the pipeline, and the next pipeline loads its own.
    assert_eq!(ends(&b), ["eof"]);
    let log = j["log"].to_string();
    assert!(log.contains("speaking 2"), "{log}");
    assert!(log.contains("Unloading Voice Test"), "{log}");
    assert_eq!(asked(&b, "voice-test").await["state"], "done");
    assert_eq!(pids(&b), [1, 1, 1, 2]);
    assert!(b.got("generate").is_empty());
}

#[tokio::test]
async fn a_kept_model_goes_when_another_model_needs_the_gpu() {
    let b = bench().await;
    // Another one-shot model, then the kit's word before a family runs.
    let j = asked(&b, "voice-test,depth-test,voice-test,release,voice-test").await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(pids(&b), [1, 2, 3]);
    let got = b.fake.got.lock().unwrap().clone();
    let ops: Vec<&str> = got
        .iter()
        .filter_map(|v| v["op"].as_str())
        .filter(|op| ["keep", "gone", "generate"].contains(op))
        .collect();
    assert_eq!(
        ops,
        ["keep", "gone", "generate", "keep", "gone", "keep", "gone"]
    );
    assert_eq!(b.got("answer")[3]["result"], json!({}));
}

#[tokio::test]
async fn a_kept_model_that_died_is_started_again_once() {
    for (how, why) in [
        (
            "crash",
            "Voice Test stopped (the driver went away); starting it again",
        ),
        (
            "memory",
            "Voice Test ran out of memory while it was kept loaded; starting it again",
        ),
    ] {
        let b = bench().await;
        let j = asked(&b, &format!("voice-test,voice-test!{how},voice-test")).await;
        assert_eq!(j["state"], "done", "{j}");
        assert_eq!(pids(&b), [1, 1, 2, 2], "{how}");
        assert!(j["log"].to_string().contains(why), "{j}");
        // The call runs again as it was, in the folder as it was.
        let calls = b.got("keep");
        assert_eq!(calls[1]["inputs"], calls[2]["inputs"]);
        assert_eq!(calls[1]["out"], calls[2]["out"]);
        assert_eq!(
            (&calls[1]["found"], &calls[2]["found"]),
            (&json!(1), &json!(1))
        );
        assert!(b.got("answer").iter().all(|a| a["error"].is_null()));
    }
    // It exited between two calls.
    let b = bench().await;
    let j = asked(&b, "voice-test!last,voice-test").await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(pids(&b).last(), Some(&2));
    assert!(j["log"].to_string().contains("starting it again"), "{j}");
}

#[tokio::test]
async fn a_kept_models_first_crash_and_its_own_errors_reach_the_code() {
    let b = bench().await;
    // Crashing at its first call is not for having been kept: no second try.
    asked(&b, "voice-test!crash-first").await;
    assert_eq!(pids(&b), [1]);
    let e = b.got("answer")[0]["error"].as_str().unwrap().to_string();
    assert!(e.ends_with("failed: the driver went away"), "{e}");
    // Nor is an error of the model's own; it ends the process (what it left behind is unknown).
    asked(&b, "voice-test,voice-test!bad,voice-test").await;
    assert_eq!(pids(&b), [1, 2, 2, 3]);
    assert_eq!(b.got("answer")[2]["error"], "no such voice");
}

#[tokio::test]
async fn stop_ends_a_kept_model_that_works_or_waits() {
    for (asks, calls) in [
        ("voice-test,voice-test!hold", 2),
        ("voice-test #then-stuck", 1),
    ] {
        let b = bench().await;
        let id = asking(&b, asks).await;
        for _ in 0..500 {
            if b.got("keep").len() == calls && b.got("answer").len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let j = b.core.get(&format!("/api/jobs/{id}")).await.json();
        let p = j["progress"].as_f64().unwrap();
        assert!((p - 0.475).abs() < 1e-6, "the pipeline's own bar: {j}");
        let r = b
            .core
            .post(&format!("/api/jobs/{id}/cancel"), json!({}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(b.end(&id).await["state"], "cancelled", "{asks}");
        assert_eq!(ends(&b), ["kill"], "{asks}");
        assert_eq!(pids(&b).len(), calls, "{asks}: not started again");
    }
}

#[tokio::test]
async fn a_changed_adapter_gets_a_fresh_process() {
    let b = bench().await;
    let j = asked(&b, "voice-test,voice-test!edit,voice-test,voice-test").await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(pids(&b), [1, 1, 2, 2]);
}

#[tokio::test]
async fn make_again_refuses_a_card_whose_code_is_not_its_sha256() {
    let b = bench().await;
    let mut card = b.pipeline_card(CODE, json!({"prompt": "a cat", "seed": 4242}));
    card["pipeline"]["code"] = json!(format!("{CODE}# changed by hand\n"));
    b.put_card("edited", card).await;
    for mode in ["exact", "more", "change"] {
        let mut body = json!({"asset": "edited", "mode": mode, "actor": human()});
        if mode == "change" {
            body["inputs"] = json!({"prompt": "a dog"});
        }
        let r = b.again(body).await;
        assert_eq!(r.status, 409, "{mode}: {}", r.text());
        assert_eq!(error(&r)["code"], "CardInvalid");
        assert_eq!(error(&r)["whyCode"], "cardInvalid");
        assert_eq!(error(&r)["asset"], "edited");
    }
    assert!(b.got("pipeline").is_empty());
}

#[tokio::test]
async fn save_look_refuses_a_pipeline_card_and_names_save_technique() {
    let b = bench().await;
    let card = b.pipeline_card(CODE, json!({"prompt": "a cat", "seed": 4242}));
    b.put_card("piped", card).await;
    let r = b
        .core
        .post(
            "/api/looks",
            json!({"from": {"asset": "piped"}, "name": "Piped", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(error(&r)["code"], "PipelineCard");
    assert_eq!(error(&r)["asset"], "piped");
    let msg = error(&r)["message"].as_str().unwrap().to_string();
    assert!(
        msg.contains("technique") && msg.contains("save_technique"),
        "{msg}"
    );
    let looks = b.core.get("/api/looks").await.json();
    assert_eq!(looks, json!([]), "{looks}");
}

/// A pipeline belongs to the project it was asked in: waiting in the queue while another is opened, it is made in its
/// own project's folder, and its picture lands there when that is opened again. It runs once.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_pipeline_is_made_in_the_project_it_was_asked_in() {
    let b = bench().await;
    let held = b.core.hold_the_queue().await;
    let job = b
        .started(json!({"code": CODE, "models": ["fam-test"], "inputs": {"prompt": "a cat"}, "actor": human()}))
        .await;
    let copy = b.core.open_a_copy(&b.proj).await;
    let before = b.core.contents().await;
    held.let_go();
    let j = b.end(job["id"].as_str().unwrap()).await;
    b.core.waits_for(&j, &b.proj, &copy, &before).await;
    b.core.lands_in(&b.proj, &before).await;
    let p = b.core.get("/api/project").await.json();
    let path = format!("generated/{}/image-1.png", job["id"].as_str().unwrap());
    let assets = p["project"]["assets"].as_object().unwrap();
    assert!(assets.values().any(|a| a["path"] == path), "{p}");
    assert_eq!(b.got("pipeline").len(), 1);
}

/// Its project's folder went while it waited: the job says so before a model runs, and does not make the folder again.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_pipeline_whose_project_is_gone_runs_nothing() {
    let b = bench().await;
    let held = b.core.hold_the_queue().await;
    let job = b
        .started(json!({"code": CODE, "models": ["fam-test"], "inputs": {"prompt": "a cat"}, "actor": human()}))
        .await;
    b.core.open_a_copy(&b.proj).await;
    std::fs::remove_dir_all(&b.proj).unwrap();
    held.let_go();
    let j = b.end(job["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    assert!(j["error"].as_str().unwrap().contains("is not there"), "{j}");
    assert_eq!(b.got("pipeline").len(), 0);
    assert!(!b.proj.exists());
}
