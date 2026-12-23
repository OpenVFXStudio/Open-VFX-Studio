//! Which timeline a tool call works on, against a fake core with two of them.
use std::sync::{Arc, Mutex};

use ovs_tools::{ClientError, Core, ToolSession};
use serde_json::{Map, Value, json};

type Sent = (String, String, Option<Value>);

#[derive(Clone)]
struct Two {
    sent: Arc<Mutex<Vec<Sent>>>,
    open: Arc<Mutex<&'static str>>,
}

impl Two {
    fn new() -> Two {
        Two {
            sent: Default::default(),
            open: Arc::new(Mutex::new("q1")),
        }
    }
    fn show(&self, id: &'static str) {
        *self.open.lock().unwrap() = id;
    }
    /// The timeline of the last edit.
    fn edited(&self) -> Value {
        self.body("/api/ops")["ops"][0]["sequence"].clone()
    }
    fn body(&self, path: &str) -> Value {
        let sent = self.sent.lock().unwrap();
        let last = sent.iter().rev().find(|(m, p, _)| m == "POST" && p == path);
        last.unwrap().2.clone().unwrap()
    }
}

impl Core for Two {
    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        let runs = {
            let mut sent = self.sent.lock().unwrap();
            sent.push((method.into(), path.into(), body.cloned()));
            sent.iter().filter(|(_, p, _)| p == "/api/runs").count()
        };
        let open = *self.open.lock().unwrap();
        Ok(match (method, path) {
            (_, "/api/project") => {
                json!({"openSequence": open, "project": {"fps": 30, "mainSequence": "q1", "sequenceIds": ["q1", "q2"], "assets": {}}})
            }
            (_, "/api/runs") => json!({"id": format!("r{runs}"), "timeline": open}),
            ("POST", "/api/timelines") => json!({"timeline": "q2"}),
            (_, "/api/chains") => json!({"job": {"id": "j1"}, "runId": "r5"}),
            // Clip b1 lies in q2, every other in q1.
            (_, p) if p.starts_with("/api/item/b1") => {
                json!({"item": {"id": "b1", "version": 3}, "sequence": "q2"})
            }
            (_, p) if p.starts_with("/api/item/") => {
                json!({"item": {"version": 3}, "sequence": "q1"})
            }
            _ => json!({"rev": 1, "touched": {}}),
        })
    }
    async fn bytes(&self, _path: &str) -> Result<Vec<u8>, ClientError> {
        Ok(vec![])
    }
    async fn frame(
        &self,
        s: Option<&str>,
        _at: i64,
        _w: Option<u32>,
    ) -> Result<Vec<u8>, ClientError> {
        let s = s.unwrap_or_default().to_string();
        self.sent.lock().unwrap().push(("frame".into(), s, None));
        Ok(vec![])
    }
    fn control_owner(&self) -> Option<String> {
        Some("external".into())
    }
    fn set_control_owner(&self, _owner: Option<String>) {}
}

async fn call(s: &ToolSession, c: &Two, name: &str, args: Value) {
    let args: Map<String, Value> = args.as_object().unwrap().clone();
    let r = s.call(c, name, args).await;
    assert_ne!(r.is_error, Some(true), "{name}: {r:?}");
}

fn session() -> ToolSession {
    ToolSession::new("external")
}

fn marker() -> Value {
    json!({"atSec": 1, "label": "x"})
}

#[tokio::test]
async fn without_a_run_the_open_one_and_a_named_one_always() {
    let c = Two::new();
    c.show("q2");
    let s = session();
    call(&s, &c, "add_marker", marker()).await;
    assert_eq!(c.edited(), "q2");
    let named = json!({"atSec": 1, "label": "x", "sequence": "q1"});
    call(&s, &c, "add_marker", named).await;
    assert_eq!(c.edited(), "q1");
}

#[tokio::test]
async fn a_run_stays_on_the_one_that_was_open_when_it_began() {
    let c = Two::new();
    let s = session();
    call(&s, &c, "begin_run", json!({"description": "cut"})).await;
    c.show("q2");
    call(&s, &c, "add_marker", marker()).await;
    assert_eq!(c.edited(), "q1");
    call(&s, &c, "get_frame", json!({"atSec": 1})).await;
    assert!((c.sent.lock().unwrap().iter()).any(|(m, p, _)| m == "frame" && p == "q1"));
    // Until the agent opens another itself.
    let open = json!({"action": "open", "timeline": "q2"});
    call(&s, &c, "edit_timelines", open).await;
    call(&s, &c, "add_marker", marker()).await;
    assert_eq!(c.edited(), "q2");
}

#[tokio::test]
async fn each_of_two_runs_keeps_its_own() {
    let c = Two::new();
    // One session each: what a session saw of the project is kept for a moment.
    let s = session();
    call(&s, &c, "begin_run", json!({"description": "film"})).await;
    c.show("q2");
    call(&s, &c, "begin_run", json!({"description": "short"})).await;
    for (run, on) in [("r1", "q1"), ("r2", "q2"), ("r1", "q1")] {
        let a = json!({"atSec": 1, "label": "x", "runId": run});
        call(&s, &c, "add_marker", a).await;
        assert_eq!(c.edited(), on, "{run}");
    }
}

#[tokio::test]
async fn an_item_is_edited_where_it_lies() {
    let c = Two::new();
    let s = session();
    call(&s, &c, "delete_item", json!({"item": "b1"})).await;
    assert_eq!(c.edited(), "q2");
    call(&s, &c, "delete_item", json!({"item": "a1"})).await;
    assert_eq!(c.edited(), "q1");
}

/// Clips named say which timeline is meant, as an item does; without any it is the one worked on.
#[tokio::test]
async fn pauses_are_looked_for_where_the_clips_lie() {
    let c = Two::new();
    let s = session();
    let asked = || {
        let sent = c.sent.lock().unwrap();
        let last = (sent.iter().rev()).find(|(_, p, _)| p.starts_with("/api/audio/pauses"));
        last.unwrap().1.clone()
    };
    call(&s, &c, "find_pauses", json!({"clips": ["b1"]})).await;
    assert!(asked().contains("sequence=q2"), "{}", asked());
    call(&s, &c, "find_pauses", json!({})).await;
    assert!(asked().contains("sequence=q1"), "{}", asked());
}

/// Captions of a speech model go on the timeline of the run; the caption track named says where it is.
#[tokio::test]
async fn a_speech_model_is_asked_for_the_timeline_of_the_run() {
    let c = Two::new();
    let s = session();
    call(&s, &c, "begin_run", json!({"description": "short"})).await;
    let more = json!({"action": "duplicate", "name": "Short"});
    call(&s, &c, "edit_timelines", more).await;
    let ask = json!({"model": "whisper", "inputs": {"audio": "a1"}});
    call(&s, &c, "generate", ask).await;
    assert_eq!(c.body("/api/generate")["sequence"], "q2");
    let times = json!({"model": "whisper", "inputs": {"audio": "a1"}, "wordsOf": "c1"});
    call(&s, &c, "generate", times).await;
    assert!(c.body("/api/generate")["sequence"].is_null());
}

#[tokio::test]
async fn edit_timelines_says_whose_run_and_which_one() {
    let c = Two::new();
    let s = session();
    call(&s, &c, "begin_run", json!({"description": "short"})).await;
    let copy = json!({"action": "duplicate", "name": "Short"});
    call(&s, &c, "edit_timelines", copy).await;
    let sent = c.body("/api/timelines");
    assert_eq!(sent["do"], "duplicate");
    assert_eq!(sent["name"], "Short");
    assert_eq!(sent["timeline"], "q1");
    assert_eq!(sent["runId"], "r1");
    assert_eq!(sent["actor"]["kind"], "agent");
    // The copy is what the run works on, and a chain it hands over.
    let steps = json!([{"tool": "add_marker", "args": marker()}]);
    call(&s, &c, "run_chain", json!({"label": "x", "steps": steps})).await;
    assert_eq!(c.body("/api/chains")["timeline"], "q2");
    let chain = session()
        .with_run("r5".into())
        .with_timeline("r5", "q2".into());
    call(&chain, &c, "add_marker", marker()).await;
    assert_eq!(c.edited(), "q2");
}

#[tokio::test]
async fn a_version_in_another_shape_and_a_copy_of_the_project() {
    let c = Two::new();
    let s = session();
    call(&s, &c, "begin_run", json!({"description": "short"})).await;
    let tall = json!({"action": "duplicate", "width": 1080, "height": 1920});
    call(&s, &c, "edit_timelines", tall).await;
    let sent = c.body("/api/timelines");
    assert_eq!(
        (
            &sent["do"],
            &sent["timeline"],
            &sent["width"],
            &sent["height"]
        ),
        (
            &json!("duplicate"),
            &json!("q1"),
            &json!(1080),
            &json!(1920)
        )
    );
    let copy = json!({"dir": "C:/v/Film 2", "name": "Film 2", "copyOf": "open"});
    call(&s, &c, "new_project", copy).await;
    let sent = c.body("/api/project/copy");
    assert_eq!(
        (&sent["to"], sent.get("dir")),
        (&json!("C:/v/Film 2"), None)
    );
    // The project that is open is still the one the run works in.
    call(&s, &c, "add_marker", marker()).await;
    assert_eq!(c.edited(), "q2");
    let other = json!({"dir": "C:/v/B", "copyOf": "C:/v/A", "media": true});
    call(&s, &c, "new_project", other).await;
    let sent = c.body("/api/project/copy");
    assert_eq!(
        (&sent["dir"], &sent["media"]),
        (&json!("C:/v/A"), &json!(true))
    );
    // A copy keeps the frame rate and size: what was asked for them is not done, and said.
    let shaped =
        json!({"dir": "C:/v/C", "copyOf": "open", "fps": 60, "width": 1080, "height": 1920});
    let shaped = shaped.as_object().unwrap().clone();
    let r = s.call(&c, "new_project", shaped).await;
    let said: Value = serde_json::from_str(&r.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(said["ignored"], json!(["fps", "width", "height"]));
    assert!(
        said["next"].as_str().unwrap().contains("edit_timelines"),
        "{said}"
    );
}
