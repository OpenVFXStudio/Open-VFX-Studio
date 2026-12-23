//! The recording tools against a fake core whose answers the test scripts: what each call sends and says.
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use ovs_tools::{ClientError, Core, CoreError, ToolSession};
use serde_json::{Map, Value, json};

type Sent = (String, String, Option<Value>);
type Answers = HashMap<String, VecDeque<Result<Value, CoreError>>>;

/// Answers by `METHOD path`: each is a queue; the last answer repeats.
#[derive(Clone, Default)]
pub(crate) struct Script {
    sent: Arc<Mutex<Vec<Sent>>>,
    answers: Arc<Mutex<Answers>>,
}

impl Script {
    pub(crate) fn on(&self, key: &str, answers: Vec<Result<Value, CoreError>>) {
        self.answers
            .lock()
            .unwrap()
            .insert(key.to_string(), answers.into());
    }
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }
    fn count(&self, key: &str) -> usize {
        self.sent()
            .iter()
            .filter(|(m, p, _)| format!("{m} {p}") == key)
            .count()
    }
}

impl Core for Script {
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
        let key = format!("{method} {path}");
        let mut all = self.answers.lock().unwrap();
        let Some(q) = all.get_mut(&key) else {
            return Ok(json!({}));
        };
        let a = if q.len() > 1 {
            q.pop_front().unwrap()
        } else {
            q.front().cloned().unwrap()
        };
        a.map_err(ClientError::Core)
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
        Some("external".into())
    }
    fn set_control_owner(&self, _owner: Option<String>) {}
}

pub(crate) fn args(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

pub(crate) fn session() -> ToolSession {
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    s
}

pub(crate) fn text_of(r: &ovs_tools::CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn view(phase: &str) -> Value {
    json!({"id": "r1", "phase": phase, "elapsedMs": 12_500, "sources": {}})
}

fn err(status: u16, code: &str, message: &str) -> CoreError {
    CoreError {
        status,
        code: code.into(),
        message: message.into(),
        item: None,
        link: None,
    }
}

#[tokio::test]
async fn listing_sources_asks_the_recorder_and_needs_no_control() {
    let core = Script::default();
    core.on(
        "GET /api/recorder/sources",
        vec![Ok(json!({"screens": [{"id": "screen:0", "name": "Main"}], "windows": [], "cameras": [], "mics": []}))],
    );
    let r = session()
        .call(&core, "list_recording_sources", Map::new())
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert!(text_of(&r).contains("screen:0"));
    // A read tool: no control claim.
    assert_eq!(core.count("POST /api/control/claim"), 0);
}

#[tokio::test]
async fn no_recorder_is_a_tool_error_with_its_message() {
    let core = Script::default();
    core.on(
        "GET /api/recorder/sources",
        vec![Err(err(
            409,
            "NoRecorder",
            "Recording needs the OVS desktop app.",
        ))],
    );
    let r = session()
        .call(&core, "list_recording_sources", Map::new())
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("Recording needs the OVS desktop app."));
}

#[tokio::test]
async fn start_sends_only_the_given_sources_with_the_agent_and_says_to_wait() {
    let core = Script::default();
    core.on(
        "POST /api/recordings",
        vec![Ok(
            json!({"recording": view("asking"), "waitingForUser": true}),
        )],
    );
    let r = session()
        .call(
            &core,
            "start_recording",
            args(json!({"screen": "primary", "systemSound": true, "mic": "default", "note": "Show the export"})),
        )
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let body = core
        .sent()
        .into_iter()
        .find(|(m, p, _)| m == "POST" && p == "/api/recordings")
        .and_then(|(_, _, b)| b)
        .unwrap();
    assert_eq!(
        body,
        json!({
            "sources": {"screen": "primary", "systemSound": true, "mic": "default"},
            "note": "Show the export",
            "actor": {"kind": "agent", "name": "Claude"}
        })
    );
    let out: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(
        out,
        json!({
            "waitingForUser": true,
            "recording": "r1",
            "message": "OVS asked the user to allow this recording. Tell them what you will record and why, then wait: get_recording says when they answered and when it runs. Never stop it before the user says they are done."
        })
    );
}

#[tokio::test]
async fn start_passes_timeline_and_sequence_and_a_countdown_is_not_waiting() {
    let core = Script::default();
    core.on(
        "POST /api/recordings",
        vec![Ok(
            json!({"recording": view("countdown"), "waitingForUser": false}),
        )],
    );
    let r = session()
        .call(
            &core,
            "start_recording",
            args(json!({"webcam": "cam:0", "timeline": false, "sequence": "s2"})),
        )
        .await;
    let body = core
        .sent()
        .into_iter()
        .find(|(_, p, _)| p == "/api/recordings")
        .and_then(|(_, _, b)| b)
        .unwrap();
    assert_eq!(body["sources"], json!({"webcam": "cam:0"}));
    assert_eq!(body["timeline"], json!(false));
    assert_eq!(body["sequence"], json!("s2"));
    let out: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(out["waitingForUser"], json!(false));
    assert_eq!(out["recording"], json!("r1"));
    assert_eq!(
        out["message"],
        json!(
            "Recording starts after a 3-second countdown. Tell the user, and never stop it before they say they are done."
        )
    );
}

#[tokio::test]
async fn a_voice_is_the_mic_alone_from_a_frame_of_the_timeline() {
    let core = Script::default();
    core.on(
        "POST /api/recordings",
        vec![Ok(
            json!({"recording": view("countdown"), "waitingForUser": false}),
        )],
    );
    core.on(
        "GET /api/project",
        vec![Ok(
            json!({"project": {"fps": 24, "mainSequence": "s1"}, "dir": "C:/p"}),
        )],
    );
    let r = session()
        .call(&core, "start_recording", args(json!({"voiceAtSec": 2.5})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let body = core
        .sent()
        .into_iter()
        .find(|(m, p, _)| m == "POST" && p == "/api/recordings")
        .and_then(|(_, _, b)| b)
        .unwrap();
    assert_eq!(body["sources"], json!({"screen": "none", "mic": "default"}));
    assert_eq!(body["voice"], json!({"at": 60}));
    assert!(text_of(&r).contains("speaks along"));
}

#[tokio::test]
async fn start_without_a_recorder_is_a_tool_error() {
    let core = Script::default();
    core.on(
        "POST /api/recordings",
        vec![Err(err(
            409,
            "NoRecorder",
            "Recording needs the OVS desktop app.",
        ))],
    );
    let r = session()
        .call(&core, "start_recording", args(json!({"screen": "primary"})))
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("Recording needs the OVS desktop app."));
}

#[tokio::test]
async fn get_recording_adds_elapsed_seconds_by_id_or_current() {
    let core = Script::default();
    core.on("GET /api/recordings/r1", vec![Ok(view("recording"))]);
    core.on(
        "GET /api/recordings/current",
        vec![Ok(
            json!({"recording": view("recording"), "recorder": true}),
        )],
    );
    let s = session();
    let r = s
        .call(&core, "get_recording", args(json!({"id": "r1"})))
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["phase"], "recording");
    assert_eq!(v["elapsedSec"], json!(12.5));
    let r = s.call(&core, "get_recording", Map::new()).await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["recorder"], json!(true));
    assert_eq!(v["recording"]["elapsedSec"], json!(12.5));
    assert_eq!(core.count("POST /api/control/claim"), 0);
}

#[tokio::test]
async fn stop_polls_until_done_and_returns_the_result() {
    let core = Script::default();
    core.on("POST /api/recordings/r1/stop", vec![Ok(view("saving"))]);
    core.on(
        "GET /api/recordings/r1",
        vec![
            Ok(view("recording")),
            Ok(view("saving")),
            Ok(json!({"id": "r1", "phase": "done", "elapsedMs": 9000,
                "result": {"assets": ["a1"], "tracks": ["t1"], "clips": ["c1"], "micAsset": "a2"}})),
        ],
    );
    let r = session()
        .call(&core, "stop_recording", args(json!({"id": "r1"})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["phase"], "done");
    assert_eq!(v["result"]["micAsset"], "a2");
    assert_eq!(core.count("POST /api/recordings/r1/stop"), 1);
    assert_eq!(core.count("GET /api/recordings/r1"), 3);
}

#[tokio::test]
async fn stop_without_an_id_stops_the_current_one_and_failed_is_returned() {
    let core = Script::default();
    core.on(
        "GET /api/recordings/current",
        vec![Ok(
            json!({"recording": view("recording"), "recorder": true}),
        )],
    );
    core.on("POST /api/recordings/r1/stop", vec![Ok(view("saving"))]);
    core.on(
        "GET /api/recordings/r1",
        vec![
            Ok(view("recording")),
            Ok(json!({"id": "r1", "phase": "failed",
            "error": {"code": "SaveFailed", "message": "disk full"}})),
        ],
    );
    let r = session().call(&core, "stop_recording", Map::new()).await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["phase"], "failed");
    assert_eq!(v["error"]["message"], "disk full");
}

#[tokio::test]
async fn stop_with_nothing_recording_says_so() {
    let core = Script::default();
    core.on(
        "GET /api/recordings/current",
        vec![Ok(json!({"recording": null, "recorder": true}))],
    );
    let r = session().call(&core, "stop_recording", Map::new()).await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("No recording"));
    assert_eq!(core.count("POST /api/recordings/r1/stop"), 0);
}

#[tokio::test]
async fn a_chain_may_not_start_or_stop_a_recording() {
    assert!(ovs_tools::NOT_IN_A_CHAIN.contains(&"start_recording"));
    assert!(ovs_tools::NOT_IN_A_CHAIN.contains(&"stop_recording"));
    assert!(ovs_tools::READ_TOOLS.contains(&"list_recording_sources"));
    assert!(ovs_tools::READ_TOOLS.contains(&"get_recording"));
}

#[tokio::test]
async fn stop_after_the_user_stopped_it_only_waits_for_the_result() {
    let core = Script::default();
    core.on(
        "GET /api/recordings/r1",
        vec![
            Ok(view("saving")),
            Ok(json!({"id": "r1", "phase": "done", "elapsedMs": 9000, "result": {"micAsset": "a2"}})),
        ],
    );
    let r = session()
        .call(&core, "stop_recording", args(json!({"id": "r1"})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["result"]["micAsset"], "a2");
    assert_eq!(core.count("POST /api/recordings/r1/stop"), 0);
}

#[tokio::test]
async fn stop_on_a_finished_recording_answers_at_once() {
    let core = Script::default();
    core.on(
        "GET /api/recordings/r1",
        vec![Ok(
            json!({"id": "r1", "phase": "done", "elapsedMs": 1000, "result": {}}),
        )],
    );
    let r = session()
        .call(&core, "stop_recording", args(json!({"id": "r1"})))
        .await;
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["phase"], "done");
    assert_eq!(core.count("POST /api/recordings/r1/stop"), 0);
    assert_eq!(core.count("GET /api/recordings/r1"), 1);
}

#[tokio::test]
async fn a_409_on_stop_is_a_race_and_polling_goes_on() {
    let core = Script::default();
    core.on(
        "POST /api/recordings/r1/stop",
        vec![Err(err(
            409,
            "Invalid",
            "The recording is already stopping.",
        ))],
    );
    core.on(
        "GET /api/recordings/r1",
        vec![
            Ok(view("recording")),
            Ok(json!({"id": "r1", "phase": "done", "elapsedMs": 9000, "result": {}})),
        ],
    );
    let r = session()
        .call(&core, "stop_recording", args(json!({"id": "r1"})))
        .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["phase"], "done");
    assert_eq!(core.count("POST /api/recordings/r1/stop"), 1);
}
