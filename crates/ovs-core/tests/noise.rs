//! Remove noise (`/api/noise`) and the job it asks a model for (`models/contract.rs`), with a model the user's agent wrote:
//! here a scripted one that gives its sound back at a quarter of its level, or something that does not fit.
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::agent_models::{Hub, ScriptedEngine, agent_actor, approve_first, core_with, job_done};
use crate::common::*;

const ADAPTER: &str = "def generate(inputs, out, report):\n    return {\"kind\": \"audio\", \"files\": [\"clean.wav\"]}\n";

fn recipe() -> Value {
    json!({
        "id": "quiet",
        "name": "Quiet",
        "kind": "audio",
        "capabilities": ["clean-sound"],
        "summary": "Takes noise out of speech.",
        "vramGb": 2,
        "python": { "packages": ["scipy"], "torch": false },
        "files": [{ "repo": "facebook/musicgen-small", "allow": ["model.safetensors"] }],
        "inputs": [
            { "id": "audio", "type": "asset", "label": "Sound", "required": true, "accepts": ["audio"] },
            { "id": "keep", "type": "choice", "label": "Keep", "options": ["everyone", "main voice"], "default": "everyone" },
        ],
        "output": "audio",
        "guide": "Any sound with speech in it, no settings to choose. Source: https://huggingface.co/facebook/musicgen-small"
    })
}

fn body(recipe: Value) -> Value {
    json!({ "recipe": recipe, "adapter": ADAPTER, "example": {}, "notes": { "leavesOut": [] }, "actor": agent_actor() })
}

/// What the scripted model does with the samples it gets (left and right in turn).
type Makes = Arc<dyn Fn(Vec<f32>) -> Vec<f32> + Send + Sync>;

/// The engine as such a model; what it was given each time (`keep`, samples).
fn plays(engine: &ScriptedEngine, makes: Makes) -> Arc<Mutex<Vec<(String, usize)>>> {
    let asked: Arc<Mutex<Vec<(String, usize)>>> = Arc::default();
    let log = asked.clone();
    *engine.reply.lock().unwrap() = Arc::new(move |_, job| {
        let given = std::fs::read(job["inputs"]["audio"]["path"].as_str().unwrap()).unwrap();
        assert_eq!(
            &given[20..28],
            [3, 0, 2, 0, 0x80, 0xbb, 0, 0],
            "32-bit float, two channels, 48 kHz"
        );
        let x: Vec<f32> = (given[44..].as_chunks::<4>().0.iter())
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let keep = job["inputs"]["keep"].as_str().unwrap().to_string();
        log.lock().unwrap().push((keep, x.len() / 2));
        let out = PathBuf::from(job["out"].as_str().unwrap());
        let made = ovs_render::clean::wav(&makes(x)).unwrap();
        std::fs::write(out.join("clean.wav"), made).unwrap();
        (
            vec![
                json!({"progress": 0.5}),
                json!({"result": {"kind": "audio", "files": ["clean.wav"]}}),
            ],
            0,
        )
    });
    asked
}

fn quarter() -> Makes {
    Arc::new(|x: Vec<f32>| x.iter().map(|v| v * 0.25).collect())
}

/// A project (Korean folder name) with one sound of `secs` seconds, and clip `c` over its frames 30 to 90.
async fn project(core: &Core, secs: u32) -> (PathBuf, String) {
    let dir = core.tmp.path().join("내 영상").join("잡음 noise");
    let c = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "Noise" }),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let seq = c.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let track = (s["tracks"].as_array().unwrap().iter())
        .find(|t| t["kind"] == "audio")
        .unwrap()["id"]
        .clone();
    let media = dir.join("generated").join("v");
    std::fs::create_dir_all(&media).unwrap();
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg(format!(
            "aevalsrc=0.4*sin(2*PI*300*t)*(1+sin(2*PI*1.3*t))/2:s=48000:d={secs}"
        ))
        .args(["-c:a", "pcm_s16le"])
        .arg(media.join("말 speech.wav"))
        .status()
        .unwrap();
    assert!(ok.success());
    let imp = core
        .post(
            "/api/import",
            json!({ "paths": ["generated/v/말 speech.wav"] }),
        )
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let asset = imp.json()["assets"][0]["id"].clone();
    let item = json!({ "id": "c", "type": "clip", "start": 0, "asset": asset, "in": 30, "out": 90, "volumeDb": 0, "transform": transform() });
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [{ "op": "addItem", "sequence": seq, "track": track, "item": item }] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    (dir, seq)
}

async fn clip(core: &Core, seq: &str) -> Value {
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    (s["tracks"].as_array().unwrap().iter())
        .flat_map(|t| t["items"].as_array().unwrap())
        .find(|i| i["id"] == "c")
        .unwrap()
        .clone()
}

async fn status(core: &Core, seq: &str) -> Value {
    core.get(&format!("/api/noise?sequence={seq}&item=c"))
        .await
        .json()
}

async fn install(core: &Core) -> Value {
    let r = core.post("/api/models/agent", body(recipe())).await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
    approve_first(core).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recipe_for_the_job_has_its_form() {
    let (core, _) = core_with(ScriptedEngine::new(), Arc::new(Hub)).await;
    let mut no_keep = recipe();
    no_keep["inputs"].as_array_mut().unwrap().pop();
    let mut more = recipe();
    more["inputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "strength", "type": "number", "label": "Strength", "required": true }));
    let mut words = recipe();
    (words["output"], words["kind"]) = (json!("captions"), json!("captions"));
    for (r, says) in [(no_keep, "keep"), (more, "strength"), (words, "output")] {
        let a = core.post("/api/models/agent", body(r)).await;
        assert_eq!(a.status, 400, "{}", a.text());
        assert!(a.text().contains(says), "{}", a.text());
    }
}

/// From no model to a clip with its noise removed: OVS tries the model on its own sound, cleans what the clip plays, and
/// puts it on the clip as one edit. What was cleaned is not made again.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_the_agent_brings_cleans_what_a_clip_plays() {
    let engine = ScriptedEngine::new();
    let asked = plays(&engine, quarter());
    let (core, _) = core_with(engine.clone(), Arc::new(Hub)).await;
    let (dir, seq) = project(&core, 12).await;
    let want = json!({ "sequence": seq, "items": ["c"], "actor": human() });

    let r = core.post("/api/noise", want.clone()).await;
    assert_eq!(
        (r.status, &r.json()["error"]["code"]),
        (409, &json!("NeedsModel")),
        "{}",
        r.text()
    );
    let s = status(&core, &seq).await;
    assert_eq!(
        (&s["model"], &s["seconds"]),
        (&Value::Null, &json!({ "everyone": null, "oneVoice": null })),
        "{s}"
    );

    let j = install(&core).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    assert!(
        j["result"]["output"]["secondsPerMinuteOfSound"].is_number(),
        "{j}"
    );
    assert_eq!(
        *asked.lock().unwrap(),
        [("everyone".into(), 61_337), ("everyone".into(), 481_003)]
    );

    let s = status(&core, &seq).await;
    assert_eq!(
        s["model"],
        json!({ "id": "quiet", "name": "Quiet", "oneVoice": true }),
        "{s}"
    );
    assert_eq!(
        s["cleaned"],
        json!({ "everyone": false, "oneVoice": false }),
        "{s}"
    );
    for who in ["everyone", "oneVoice"] {
        assert!(s["seconds"][who].is_number(), "measured in the try: {s}");
    }
    assert_eq!(clip(&core, &seq).await["sound"], Value::Null);

    asked.lock().unwrap().clear();
    let r = core.post("/api/noise", want.clone()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(
        (&j["state"], &j["result"]["applied"]),
        (&json!("done"), &json!(["c"])),
        "{j}"
    );
    // Frames 30 to 90 are the first cell of the source, and the model hears a second more of it.
    assert_eq!(
        *asked.lock().unwrap(),
        [("everyone".into(), (10 * 48_000 + 2_400 + 48_000) as usize)]
    );
    assert_eq!(clip(&core, &seq).await["sound"], json!({ "clean": 1 }));
    let s = status(&core, &seq).await;
    assert_eq!(s["cleaned"]["everyone"], true, "{s}");
    assert_eq!(s["seconds"]["everyone"], Value::Null, "nothing left: {s}");
    assert!(s["seconds"]["oneVoice"].is_number(), "{s}");

    // The preview's sound is the cleaned one.
    let url = format!("/api/speed/sound?sequence={seq}&item=c&speed=null&tone=%7B%22clean%22:1%7D");
    let r = core.get(&url).await.json();
    job_done(&core, r["job"].as_str().unwrap()).await;
    let made =
        std::fs::read(dir.join(core.get(&url).await.json()["path"].as_str().unwrap())).unwrap();
    let peak = made[made.len() - 2 * 48_000 * 8..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b).abs())
        .fold(0f32, f32::max);
    // A quarter of 0.4, and one channel spread over two, as every render does it.
    assert!(
        (peak - 0.1 * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.003,
        "{peak}"
    );

    // Trimmed inside it, and less of it: nothing is made again, and it is one step back.
    asked.lock().unwrap().clear();
    let mut half = want.clone();
    half["amount"] = json!(0.5);
    let r = core.post("/api/noise", half).await;
    assert_eq!(r.json(), json!({ "applied": ["c"] }), "{}", r.text());
    assert_eq!(clip(&core, &seq).await["sound"], json!({ "clean": 0.5 }));
    assert!(asked.lock().unwrap().is_empty());
    // The main voice alone is another sound.
    let mut one = want.clone();
    one["oneVoice"] = json!(true);
    let r = core.post("/api/noise", one).await;
    job_done(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(asked.lock().unwrap()[0].0, "main voice");
    assert_eq!(
        clip(&core, &seq).await["sound"],
        json!({ "clean": 1, "oneVoice": true })
    );
}

/// A model whose sound does not fit is not taken, and the agent is told what does not.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_breaks_the_contract_does_not_work() {
    let late: Makes = Arc::new(|x: Vec<f32>| {
        let mut v = vec![0.0; 1200 * 2];
        v.extend(&x[..x.len() - v.len()]);
        v
    });
    let short: Makes = Arc::new(|x: Vec<f32>| x[..x.len() - 512].to_vec());
    let engine = ScriptedEngine::new();
    let (core, _) = core_with(engine.clone(), Arc::new(Hub)).await;
    for (i, (makes, says)) in [
        (late, "1200 samples (25 ms) later"),
        (short, "256 samples shorter"),
    ]
    .into_iter()
    .enumerate()
    {
        plays(&engine, makes);
        let j = if i == 0 {
            install(&core).await
        } else {
            // A fix that downloads nothing new is tried at once.
            let r = core.post("/api/models/agent", body(recipe())).await;
            assert_eq!(r.status, 200, "{}", r.text());
            job_done(&core, r.json()["id"].as_str().unwrap()).await
        };
        assert_eq!(j["result"]["works"], false, "{j}");
        let e = j["result"]["error"].as_str().unwrap();
        assert!(e.contains(says) && e.contains("clean-sound"), "{e}");
    }
}

/// A run that fails (as one that is cancelled) leaves the clip as it was and keeps the pieces that are done.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_done_before_a_failure_is_not_done_again() {
    let engine = ScriptedEngine::new();
    let (runs, fails) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(4)));
    let (n, f) = (runs.clone(), fails.clone());
    // The two tries and the first piece work, the fourth run does not.
    let asked = plays(
        &engine,
        Arc::new(move |x: Vec<f32>| {
            match n.fetch_add(1, Ordering::SeqCst) + 1 == f.load(Ordering::SeqCst) {
                true => vec![],
                false => x.iter().map(|v| v * 0.25).collect(),
            }
        }),
    );
    let (core, _) = core_with(engine.clone(), Arc::new(Hub)).await;
    let (_, seq) = project(&core, 100).await;
    assert_eq!(install(&core).await["result"]["works"], true);
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [{ "op": "trimItem", "sequence": seq, "item": "c", "edge": "end", "to": 2970 }] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let want = json!({ "sequence": seq, "items": ["c"], "actor": human() });
    let r = core.post("/api/noise", want.clone()).await;
    let j = job_done(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    assert_eq!(clip(&core, &seq).await["sound"], Value::Null);
    asked.lock().unwrap().clear();
    let r = core.post("/api/noise", want).await;
    let j = job_done(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let lengths: Vec<usize> = asked.lock().unwrap().iter().map(|a| a.1).collect();
    assert_eq!(
        lengths,
        [10 * 48_000 + 2_400 + 48_000],
        "only the last piece"
    );
}

/// Asked in one project, done while a copy of it is open: the sound is made for its own project, and goes on its clip
/// there.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_cleaning_goes_on_the_clip_of_the_project_it_was_asked_in() {
    let engine = ScriptedEngine::new();
    plays(&engine, quarter());
    let (core, _) = core_with(engine.clone(), Arc::new(Hub)).await;
    let (dir, seq) = project(&core, 12).await;
    install(&core).await;
    let held = core.hold_the_queue().await;
    let ask = json!({ "sequence": seq, "items": ["c"], "amount": 0.5, "actor": human() });
    let r = core.post("/api/noise", ask).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let copy = core.open_a_copy(&dir).await;
    let before = core.contents().await;
    held.let_go();
    let j = job_done(&core, r.json()["id"].as_str().unwrap()).await;
    core.waits_for(&j, &dir, &copy, &before).await;
    let kept = |d: &PathBuf| d.join("media").join("clean").exists();
    assert!(kept(&dir) && !kept(&copy));
    core.lands_in(&dir, &before).await;
    assert_eq!(clip(&core, &seq).await["sound"]["clean"], json!(0.5));
}

/// An agent need not wait for the job before it ends its run: what was asked is done all the same, outside the run.
#[tokio::test(flavor = "multi_thread")]
async fn a_cleaning_goes_on_its_clip_after_the_run_it_was_asked_in() {
    let engine = ScriptedEngine::new();
    plays(&engine, quarter());
    let (core, _) = core_with(engine.clone(), Arc::new(Hub)).await;
    let (_, seq) = project(&core, 12).await;
    install(&core).await;
    let run = core.run_of(agent_actor()).await;
    let held = core.hold_the_queue().await;
    let ask = json!({ "sequence": seq, "items": ["c"], "amount": 0.5, "actor": agent_actor(), "runId": run });
    let r = core.post("/api/noise", ask).await;
    assert_eq!(r.status, 200, "{}", r.text());
    core.end_run(&run).await;
    held.let_go();
    let j = job_done(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(clip(&core, &seq).await["sound"]["clean"], json!(0.5));
}
