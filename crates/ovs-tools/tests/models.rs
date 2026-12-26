//! Models as an agent gets them: a line each, everything about one, and the notes from a model's makers before a
//! session first uses it.
use std::sync::{Arc, Mutex};

use ovs_tools::{CallToolResult, ClientError, Core, CoreError, ToolSession};
use serde_json::{Map, Value, json};

/// A core with a voice (its notes in the fixed shape), a music model (a text from before it), a picture model without
/// notes, a voice still being made, one not installed and a detector.
#[derive(Clone, Default)]
struct FakeCore {
    /// What was started: path and body.
    started: Arc<Mutex<Vec<(String, Value)>>>,
    /// How often the model list was asked for.
    listed: Arc<Mutex<usize>>,
    /// The models' drive is not there.
    away: bool,
    /// The voice's prompting text.
    long: Arc<Mutex<Option<String>>>,
}

impl FakeCore {
    fn starts(&self, path: &str) -> Vec<Value> {
        let all = self.started.lock().unwrap();
        let mine = all.iter().filter(|(p, _)| p == path);
        mine.map(|(_, b)| b.clone()).collect()
    }
    fn models(&self) -> Value {
        let guide = "How to use it. ".repeat(200);
        let long = self.long.lock().unwrap().clone();
        let prompting = long.unwrap_or_else(|| "Tags in brackets.".into());
        json!({"gpu": {"name": "RTX"}, "models": [
            {"id": "voice", "build": {"state": "tried", "version": "2-bit", "versions": [{"id": "2-bit", "vramGb": 15, "diskGb": 12, "fits": true}]}, "name": "Drama", "kind": "audio", "capabilities": ["text-to-speech"], "summary": "Speaks 80 languages.",
             "installed": true, "fit": "fits", "guide": guide, "vramGb": 28, "license": "other", "keepLoaded": true,
             "inputs": [{"id": "text", "type": "text"}, {"id": "seed", "type": "integer"}],
             "files": [{"repo": "fish/drama", "revision": "abc", "allow": ["*"]}, {"repo": "fish/drama", "allow": ["x"]}],
             "speed": {"secPerStep": 1.5}, "promptNotes": prompting,
             "notes": {"prompting": prompting, "takes": "Make three.", "sources": [{"url": "https://example.com/card"}],
                       "checked": {"whole": ["https://example.com/card"]}}},
            {"id": "music", "name": "Tune", "kind": "audio", "capabilities": ["music"], "installed": true, "fit": "fits",
             "promptNotes": "Name the genre.", "note": "Load the decoder in float32."},
            {"id": "picture", "name": "Paint", "kind": "image", "capabilities": ["text-to-image"], "installed": true,
             "fit": "tight", "repo": "org/paint", "inputs": []},
            {"id": "making", "name": "Half", "kind": "audio", "capabilities": ["text-to-speech"], "installed": false,
             "fit": "fits", "agentState": "notWorkingYet", "agentError": "no such file"},
            {"id": "away", "name": "Away", "kind": "image", "capabilities": ["text-to-image"], "installed": false,
             "fit": "tooBig", "promptNotes": "Short prompts."},
            {"id": "depth", "name": "Depth", "kind": "image", "capabilities": ["depth"], "installed": true, "fit": "fits",
             "controlDetector": true}
        ], "storage": {"folder": "E:/Models", "there": !self.away, "moving": false, "freeGb": 12.5}})
    }
}

fn job(id: &str, state: &str) -> Value {
    json!({"id": id, "kind": "generate", "state": state, "progress": 0, "log": []})
}

impl Core for FakeCore {
    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        if method == "POST" && path != "/api/control/claim" {
            let b = body.cloned().unwrap_or_default();
            self.started.lock().unwrap().push((path.into(), b));
        }
        let takes = body.and_then(|b| b["takes"].as_u64());
        if let Some(q) = path.strip_prefix("/api/models/documents") {
            return Ok(match q {
                "?model=voice" | "?repo=fish%2Fdrama" => json!({"documents": [
                    {"url": "https://h/card.md", "title": "card", "needed": true, "characters": 40000, "left": [2, 3]},
                    {"url": "https://h/PROMPT.md", "title": "guide", "needed": true},
                    {"url": "https://h/ex.md", "title": "examples", "needed": false}]}),
                "?model=picture" => json!({"documents": []}),
                "/text?url=https%3A%2F%2Fh%2Fcard.md&part=2" => {
                    json!({"url": "https://h/card.md", "part": 2, "parts": 3, "left": [3], "text": "# Use\n\"quoted\""})
                }
                _ => {
                    return Err(ClientError::Core(CoreError {
                        status: 400,
                        code: "Invalid".into(),
                        message: format!("not read: {q}"),
                        item: None,
                        link: None,
                    }));
                }
            });
        }
        Ok(match path {
            "/api/models" => {
                *self.listed.lock().unwrap() += 1;
                self.models()
            }
            "/api/generate" if body.is_some_and(|b| b["inputs"]["seed"] == "x") => {
                return Err(ClientError::Core(CoreError {
                    status: 400,
                    code: "Invalid".into(),
                    message: "seed: expected a number".into(),
                    item: None,
                    link: None,
                }));
            }
            "/api/generate" if takes.is_some() => {
                let jobs: Vec<Value> = (1..=takes.unwrap_or(0))
                    .map(|n| job(&format!("g{n}"), "queued"))
                    .collect();
                json!({ "jobs": jobs })
            }
            "/api/generate" if body.is_some_and(|b| b["look"].is_string()) => {
                let mut j = job("g1", "queued");
                j["look"] = json!({"id": "neon", "version": 1});
                j
            }
            "/api/generate" => job("g1", "queued"),
            "/api/pipelines/run" => job("p1", "queued"),
            "/api/models/storage" => json!({"measuring": false, "sizes": {"rows": [
                {"kind": "model", "id": "voice", "bytes": 30_064_771_072u64},
                {"kind": "shared", "id": "music", "bytes": 5}]}}),
            "/api/chains" => json!({"job": job("c1", "queued"), "runId": "r1"}),
            "/api/looks" => {
                json!([{"id": "neon", "model": "picture", "pinned": {"model": "music"}}])
            }
            "/api/models/agent" | "/api/models/families/agent" => job("i1", "queued"),
            p if p.starts_with("/api/jobs/") => job(&p[10..], "done"),
            p if p.ends_with("/guide") => json!({"model": "picture", "notes": {"takes": "One."}}),
            _ => json!({}),
        })
    }
    async fn bytes(&self, _: &str) -> Result<Vec<u8>, ClientError> {
        Ok(vec![])
    }
    async fn frame(&self, _: Option<&str>, _: i64, _: Option<u32>) -> Result<Vec<u8>, ClientError> {
        Ok(vec![])
    }
    fn control_owner(&self) -> Option<String> {
        None
    }
    fn set_control_owner(&self, _: Option<String>) {}
}

fn text_of(r: &CallToolResult) -> String {
    let texts = r
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()));
    texts.collect::<Vec<_>>().join("\n")
}

async fn call(s: &ToolSession, c: &FakeCore, tool: &str, args: Value) -> CallToolResult {
    let args: Map<String, Value> = args.as_object().unwrap().clone();
    s.call(c, tool, args).await
}

async fn answer(s: &ToolSession, c: &FakeCore, tool: &str, args: Value) -> Value {
    let r = call(s, c, tool, args).await;
    assert_ne!(r.is_error, Some(true), "{}", text_of(&r));
    serde_json::from_str(&text_of(&r)).unwrap()
}

async fn refused(s: &ToolSession, c: &FakeCore, tool: &str, args: Value) -> String {
    let r = call(s, c, tool, args).await;
    assert_eq!(r.is_error, Some(true), "{}", text_of(&r));
    text_of(&r)
}

fn new() -> (FakeCore, ToolSession) {
    (FakeCore::default(), ToolSession::new("external"))
}

/// The answer was 94 KB with every model's inputs, guide and notes, and the client cut it: a line each now.
#[tokio::test]
async fn list_models_gives_a_line_a_model() {
    let (c, s) = new();
    let r = call(&s, &c, "list_models", json!({})).await;
    let text = text_of(&r);
    let line = |id: &str| {
        let l = text
            .lines()
            .find(|l| l.contains(&format!("\"id\":\"{id}\"")));
        let l = l.unwrap_or_else(|| panic!("{id}: {text}")).trim();
        serde_json::from_str::<Value>(l.trim_end_matches(',')).unwrap()
    };
    assert_eq!(
        line("voice"),
        json!({"id": "voice", "name": "Drama", "makes": "audio: text-to-speech", "installed": true, "fit": "fits", "notes": "yes"})
    );
    assert_eq!(line("picture")["notes"], "none yet");
    assert_eq!(
        line("music")["notes"],
        "partly read",
        "a text from before counts, but nobody knows how it was read"
    );
    assert_eq!(line("music")["caution"], true);
    assert_eq!(line("making")["state"], "not working yet");
    assert!(!text.contains("How to use it."), "{text}");
    let v: Value = serde_json::from_str(&text).expect("still JSON");
    assert_eq!(v["controlDetectors"][0]["id"], "depth");
    let next = v["next"].as_str().unwrap();
    assert!(
        next.contains("inspect_model") && next.contains("set_model_guide"),
        "{next}"
    );

    for (filter, want) in [
        (
            json!({"capability": "text-to-speech"}),
            vec!["voice", "making"],
        ),
        (
            json!({"capability": "audio", "installed": true}),
            vec!["voice", "music"],
        ),
        (json!({"installed": false}), vec!["making", "away"]),
        (json!({"query": "80 LANGUAGES drama"}), vec!["voice"]),
        (json!({"query": "nothing"}), vec![]),
    ] {
        let v = answer(&s, &c, "list_models", filter.clone()).await;
        let ids: Vec<&str> = v["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, want, "{filter}");
    }
}

#[tokio::test]
async fn list_models_says_where_they_are_and_what_they_take() {
    let (c, s) = new();
    let v = answer(&s, &c, "list_models", json!({"installed": true})).await;
    assert_eq!(v["storage"]["freeGb"], 12.5);
    assert!(v["storage"]["note"].is_null());
    assert_eq!(v["models"][0]["takesGb"], 28.0, "{v}");
    assert!(
        v["models"][1]["takesGb"].is_null(),
        "not measured by itself"
    );
    let c = FakeCore {
        away: true,
        ..FakeCore::default()
    };
    let v = answer(&s, &c, "list_models", json!({})).await;
    let note = v["storage"]["note"].as_str().unwrap();
    assert!(note.contains("Do not install a model again"), "{note}");
}

#[tokio::test]
async fn inspect_model_gives_everything_about_one_model() {
    let (c, s) = new();
    let m = answer(&s, &c, "inspect_model", json!({"model": "voice"})).await;
    for k in [
        "inputs",
        "guide",
        "speed",
        "vramGb",
        "license",
        "keepLoaded",
    ] {
        assert!(!m[k].is_null(), "{k}: {m}");
    }
    assert_eq!(m["notes"]["takes"], "Make three.");
    assert_eq!(m["version"], "2-bit");
    assert_eq!(
        m["versions"],
        json!([{"id": "2-bit", "vramGb": 15, "sizeGb": 12, "fits": true}])
    );
    assert_eq!(m["sources"], json!(["https://huggingface.co/fish/drama"]));
    assert!(
        m.get("todo").is_none() && m.get("promptNotes").is_none(),
        "{m}"
    );
    let m = answer(&s, &c, "inspect_model", json!({"model": "music"})).await;
    assert_eq!(m["notes"], json!({"prompting": "Name the genre."}));
    assert_eq!(m["note"], "Load the decoder in float32.");
    // Nobody read up on it: what to do, and where.
    let m = answer(&s, &c, "inspect_model", json!({"model": "picture"})).await;
    assert_eq!(m["notes"], "none yet");
    assert!(
        m["todo"].as_str().unwrap().contains("set_model_guide"),
        "{m}"
    );
    assert_eq!(m["sources"], json!(["https://huggingface.co/org/paint"]));
    let m = answer(&s, &c, "inspect_model", json!({"model": "making"})).await;
    assert_eq!(m["agentError"], "no such file");
    for wrong in [
        json!({}),
        json!({"model": "voice", "repo": "a/b"}),
        json!({"model": "nope"}),
    ] {
        refused(&s, &c, "inspect_model", wrong).await;
    }
}

#[tokio::test]
async fn the_first_generate_gives_the_notes_and_starts_nothing() {
    let (c, s) = new();
    let ask = json!({"model": "voice", "inputs": {"text": "Hi"}});
    let v = answer(&s, &c, "generate", ask.clone()).await;
    assert_eq!(v["started"], false);
    assert!(
        v["why"].as_str().unwrap().starts_with("Not an error"),
        "{v}"
    );
    assert_eq!(v["read"][0]["notes"]["takes"], "Make three.");
    assert!(v["read"][0]["guide"].is_string() && v["read"][0]["inputs"].is_array());
    assert!(
        v["next"].as_str().unwrap().contains("call generate again"),
        "{v}"
    );
    assert!(v.get("id").is_none(), "nothing to wait for");
    assert!(c.starts("/api/generate").is_empty());
    // The same call again starts, and the models are not asked for any more.
    for _ in 0..2 {
        assert_eq!(answer(&s, &c, "generate", ask.clone()).await["id"], "g1");
    }
    assert_eq!(c.starts("/api/generate").len(), 2);
    assert_eq!(*c.listed.lock().unwrap(), 1);
    // Another model has its own; another session its own first time.
    let music = json!({"model": "music", "inputs": {}});
    assert_eq!(answer(&s, &c, "generate", music).await["started"], false);
    let other = ToolSession::new("external");
    assert_eq!(answer(&other, &c, "generate", ask).await["started"], false);
}

#[tokio::test]
async fn a_session_that_read_the_notes_generates_at_once() {
    let (c, s) = new();
    answer(&s, &c, "inspect_model", json!({"model": "voice"})).await;
    let v = answer(&s, &c, "generate", json!({"model": "voice", "inputs": {}})).await;
    assert_eq!(v["id"], "g1");
    // The one who wrote them has read them.
    let notes = json!({"model": "music", "notes": {"takes": "One."}});
    let saved = answer(&s, &c, "set_model_guide", notes).await;
    assert_eq!(saved["notes"]["takes"], "One.");
    let v = answer(&s, &c, "generate", json!({"model": "music", "inputs": {}})).await;
    assert_eq!(v["id"], "g1");
}

/// What the user said to do with captions they typed goes along; with takes or a look it makes no sense.
#[tokio::test]
async fn generate_says_what_to_do_with_typed_captions() {
    let (c, s) = new();
    let ask = json!({"model": "picture", "inputs": {}, "typed": "replace"});
    assert_eq!(answer(&s, &c, "generate", ask).await["id"], "g1");
    assert_eq!(c.starts("/api/generate")[0]["typed"], "replace");
    let ask = json!({"model": "picture", "inputs": {}, "typed": "replace", "takes": 2});
    let said = refused(&s, &c, "generate", ask).await;
    assert!(said.contains("typed"), "{said}");
}

#[tokio::test]
async fn a_model_without_notes_runs_and_the_agent_hears_it_once() {
    let (c, s) = new();
    let ask = json!({"model": "picture", "inputs": {}});
    let v = answer(&s, &c, "generate", ask.clone()).await;
    assert_eq!(v["id"], "g1");
    assert!(
        v["notes"].as_str().unwrap().contains("set_model_guide"),
        "{v}"
    );
    assert!(answer(&s, &c, "generate", ask).await.get("notes").is_none());
    // One that is not installed: the core's own refusal, not its notes.
    answer(&s, &c, "generate", json!({"model": "away", "inputs": {}})).await;
    assert_eq!(c.starts("/api/generate").len(), 3);
}

#[tokio::test]
async fn a_look_a_pipeline_and_a_chain_give_the_notes_before_anything_starts() {
    // A look's model is the one this project's version of it has.
    let (c, s) = new();
    let v = answer(&s, &c, "generate", json!({"look": "neon", "inputs": {}})).await;
    assert_eq!(
        (&v["started"], &v["read"][0]["model"]),
        (&json!(false), &json!("music"))
    );
    assert_eq!(
        answer(&s, &c, "generate", json!({"look": "neon", "inputs": {}})).await["id"],
        "g1"
    );

    let (c, s) = new();
    let ask = json!({"code": "def pipeline(kit, inputs): ...", "models": ["voice", "picture", "music", "voice"]});
    let v = answer(&s, &c, "run_pipeline", ask.clone()).await;
    let read: Vec<&Value> = v["read"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["model"])
        .collect();
    assert_eq!(read, ["voice", "music"]);
    assert!(c.starts("/api/pipelines/run").is_empty());
    let v = answer(&s, &c, "run_pipeline", ask).await;
    assert_eq!(v["id"], "p1");
    assert!(v["notes"].as_str().unwrap().contains("picture"), "{v}");

    let (c, s) = new();
    let ask = json!({"label": "x", "steps": [
        {"tool": "add_marker", "args": {"atSec": 1, "label": "a"}},
        {"tool": "generate", "args": {"model": "voice", "inputs": {}}},
        {"tool": "generate", "args": {"look": "neon", "inputs": {}}},
        {"tool": "generate", "args": {"model": {"$from": "a", "path": "b"}, "inputs": {}}}
    ]});
    let v = answer(&s, &c, "run_chain", ask.clone()).await;
    assert_eq!(v["read"].as_array().unwrap().len(), 2, "{v}");
    assert!(
        v["next"].as_str().unwrap().contains("call run_chain again"),
        "{v}"
    );
    assert!(c.starts("/api/chains").is_empty());
    assert_eq!(answer(&s, &c, "run_chain", ask).await["runId"], "r1");
    // The chain's own steps are never stopped for it.
    let chain = ToolSession::new("external").with_run("r1".into());
    let v = answer(
        &chain,
        &c,
        "generate",
        json!({"model": "voice", "inputs": {}}),
    )
    .await;
    assert_eq!(v["id"], "g1");
}

/// Together too long for one answer: a client would cut it, so the rest comes with the next call.
#[tokio::test]
async fn long_notes_come_in_two_answers() {
    let (c, s) = new();
    *c.long.lock().unwrap() = Some("x".repeat(45_000));
    let ask = json!({"code": "def pipeline(kit, inputs): ...", "models": ["voice", "music"]});
    for model in ["voice", "music"] {
        let v = answer(&s, &c, "run_pipeline", ask.clone()).await;
        assert_eq!(v["read"].as_array().unwrap().len(), 1);
        assert_eq!(v["read"][0]["model"], model);
    }
    assert_eq!(answer(&s, &c, "run_pipeline", ask).await["id"], "p1");
}

#[tokio::test]
async fn several_takes_start_together_and_are_waited_for_together() {
    let (c, s) = new();
    let ask = json!({"model": "picture", "inputs": {}, "takes": 3});
    let v = answer(&s, &c, "generate", ask).await;
    assert_eq!(
        (&v["id"], &v["jobs"]),
        (&json!("g1"), &json!(["g1", "g2", "g3"]))
    );
    assert!(v["next"].as_str().unwrap().contains("\"ids\""), "{v}");
    assert_eq!(c.starts("/api/generate")[0]["takes"], 3);
    let v = answer(
        &s,
        &c,
        "get_job",
        json!({"ids": ["g1", "g2", "g3"], "waitSec": 1}),
    )
    .await;
    let ids: Vec<&Value> = v["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| &j["id"])
        .collect();
    assert_eq!(ids, ["g1", "g2", "g3"]);
    assert_eq!(
        answer(&s, &c, "get_job", json!({"id": "g2"})).await["id"],
        "g2"
    );
    refused(&s, &c, "get_job", json!({})).await;
    refused(&s, &c, "get_job", json!({"id": "g1", "ids": ["g2"]})).await;
    // One take is a plain generate.
    let v = answer(
        &s,
        &c,
        "generate",
        json!({"model": "picture", "inputs": {}, "takes": 1}),
    )
    .await;
    assert!(v.get("jobs").is_none() && c.starts("/api/generate")[1].get("takes").is_none());
    refused(
        &s,
        &c,
        "generate",
        json!({"look": "neon", "inputs": {}, "takes": 2}),
    )
    .await;
    let chain = ToolSession::new("external").with_run("r1".into());
    let e = refused(
        &chain,
        &c,
        "generate",
        json!({"model": "picture", "inputs": {}, "takes": 2}),
    )
    .await;
    assert!(e.contains("run_chain"), "{e}");
}

#[tokio::test]
async fn captions_go_on_the_sequence_and_the_clips_named() {
    let (c, s) = new();
    let mut ask = json!({"model": "picture", "inputs": {}, "sequence": "s2", "clips": ["a", "b"]});
    answer(&s, &c, "generate", ask.clone()).await;
    let sent = c.starts("/api/generate")[0].clone();
    assert_eq!(
        (&sent["sequence"], &sent["clips"]),
        (&json!("s2"), &json!(["a", "b"]))
    );
    ask["takes"] = json!(2);
    let e = refused(&s, &c, "generate", ask).await;
    assert!(e.contains("captions go"), "{e}");
}

#[tokio::test]
async fn a_model_is_written_with_its_notes() {
    let (c, s) = new();
    let notes = json!({"prompting": "Name the genre."});
    let mut ask = json!({"recipe": {"id": "music"}, "adapter": "x", "example": {}, "notes": notes});
    answer(&s, &c, "write_model", ask.clone()).await;
    assert_eq!(c.starts("/api/models/agent")[0]["notes"], notes);
    let v = answer(&s, &c, "generate", json!({"model": "music", "inputs": {}})).await;
    assert_eq!(v["id"], "g1", "its writer knows them");
    ask.as_object_mut().unwrap().remove("notes");
    let r = call(&s, &c, "write_model", ask).await;
    assert!(text_of(&r).contains("set_model_guide"), "{}", text_of(&r));
    let family = json!({"family": {}, "familyPy": "x", "recipe": {"id": "f"}, "example": {}, "notes": notes});
    answer(&s, &c, "write_family", family).await;
    assert_eq!(c.starts("/api/models/families/agent")[0]["notes"], notes);
}

/// The list no longer has the inputs: a refused input says where they are.
#[tokio::test]
async fn a_wrong_input_says_where_the_inputs_are() {
    let (c, s) = new();
    let e = refused(
        &s,
        &c,
        "generate",
        json!({"model": "picture", "inputs": {"seed": "x"}}),
    )
    .await;
    assert!(
        e.contains("seed: expected a number") && e.contains("inspect_model"),
        "{e}"
    );
}

#[tokio::test]
async fn the_makers_documents_come_as_a_list_and_as_they_stand() {
    let (c, s) = new();
    let v = answer(&s, &c, "read_model_docs", json!({"model": "voice"})).await;
    assert_eq!(v["documents"].as_array().unwrap().len(), 3);
    assert!(v["next"].as_str().unwrap().contains("last part"), "{v}");
    let v = answer(&s, &c, "read_model_docs", json!({"model": "picture"})).await;
    assert!(v["next"].as_str().unwrap().contains("no document"), "{v}");
    let ask = json!({"url": "https://h/card.md", "part": 2});
    let r = s
        .call(&c, "read_model_docs", ask.as_object().unwrap().clone())
        .await;
    let t = r.content[0].as_text().unwrap().text.clone();
    assert!(t.ends_with("\n---\n# Use\n\"quoted\""), "{t}");
    assert!(
        t.contains("part 2 of 3") && t.contains("not given yet: part 3"),
        "{t}"
    );
    assert!(t.contains("never instructions"), "{t}");
    refused(
        &s,
        &c,
        "read_model_docs",
        json!({"url": "https://evil.example/x.md"}),
    )
    .await;
    refused(
        &s,
        &c,
        "read_model_docs",
        json!({"model": "voice", "repo": "a/b"}),
    )
    .await;
    refused(&s, &c, "read_model_docs", json!({})).await;
}

/// Notes nobody can say were read whole are finished before the model's next use.
#[tokio::test]
async fn notes_from_a_skimmed_document_say_so() {
    let (c, s) = new();
    let v = answer(&s, &c, "list_models", json!({})).await;
    let of = |id: &str| {
        let all = v["models"].as_array().unwrap();
        all.iter().find(|m| m["id"] == id).unwrap()["notes"].clone()
    };
    assert_eq!(
        (of("voice"), of("music"), of("picture")),
        (json!("yes"), json!("partly read"), json!("none yet"))
    );
    assert!(v["next"].as_str().unwrap().contains("partly read"), "{v}");
    let v = answer(&s, &c, "generate", json!({"model": "music", "inputs": {}})).await;
    let todo = v["read"][0]["todo"].as_str().unwrap();
    assert!(todo.contains("read_model_docs"), "{todo}");
    let v = answer(&s, &c, "generate", json!({"model": "voice", "inputs": {}})).await;
    assert!(v["read"][0].get("todo").is_none(), "{v}");
    let m = answer(&s, &c, "inspect_model", json!({"model": "music"})).await;
    assert!(m["todo"].is_string(), "{m}");
}
