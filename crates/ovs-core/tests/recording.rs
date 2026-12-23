//! Recording through the core: the recorder hub (registration bound to a WS connection), the source list asked of the
//! recorder, consent for an agent's recording (the user answers in the recording bar; no answer in 2 minutes refuses),
//! the commands sent to the recorder, and the guards (one recording at a time, no project switch while recording).
//! Then saving (remux, import, the timeline, one run) and recovering interrupted recordings: those tests write the
//! files the way the shell does (streamed WebM from ffmpeg writing to a pipe) and need ffmpeg (P24: fail loudly).
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};

use common::*;
use futures::{SinkExt, StreamExt};
use ovs_core::recording::Clock;
use ovs_core::recording::manifest::{self, Manifest, ManifestSource};
use ovs_core::recording::state::{SourceKind, Voice};
use ovs_core::settings::{Settings, save_settings};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

// --- a clock the test moves -----------------------------------------------------------------------------------

struct ManualClock {
    now: AtomicI64,
    tick: watch::Sender<i64>,
}

impl ManualClock {
    fn new() -> Arc<ManualClock> {
        let now = ovs_core::jobs::now_ms();
        Arc::new(ManualClock {
            now: AtomicI64::new(now),
            tick: watch::channel(now).0,
        })
    }

    fn advance(&self, ms: i64) {
        let t = self.now.fetch_add(ms, Ordering::SeqCst) + ms;
        self.tick.send_replace(t);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }

    fn sleep_until(&self, ms: i64) -> ovs_core::process::BoxFuture<'static, ()> {
        let mut rx = self.tick.subscribe();
        Box::pin(async move {
            let _ = rx.wait_for(|t| *t >= ms).await;
        })
    }
}

fn manual_clock(core: &Core) -> Arc<ManualClock> {
    let c = ManualClock::new();
    core.handle().recording().set_clock(c.clone());
    c
}

// --- a fake recorder ------------------------------------------------------------------------------------------

fn sources() -> Value {
    json!({
        "screens": [{ "id": "screen:1:0", "name": "Screen 1" }, { "id": "screen:2:0", "name": "Screen 2" }],
        "windows": [{ "id": "window:42:0", "name": "Notepad" }],
        "cameras": [{ "id": "cam-1", "name": "HD Webcam" }],
        "mics": [{ "id": "default", "name": "Default - Microphone" }],
        "utcOffsetMin": 540
    })
}

type Sink =
    futures::stream::SplitSink<tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>, Message>;

/// Registers, says hello on its own WS connection, answers `listSources` and hands every other command to the test.
struct FakeRecorder {
    key: String,
    sink: Sink,
    commands: mpsc::UnboundedReceiver<Value>,
    task: tokio::task::JoinHandle<()>,
}

impl FakeRecorder {
    /// An idle recorder: its hello says it captures nothing.
    async fn start(core: &Core) -> FakeRecorder {
        Self::start_live(core, Value::Null).await
    }

    /// A recorder whose hello says what it is capturing (`{id, dir}`, or null).
    async fn start_live(core: &Core, live: Value) -> FakeRecorder {
        let r = core.post("/api/recorder/register", json!({})).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let key = r.json()["key"].as_str().unwrap().to_string();
        let ws = core.events().await;
        let (mut sink, mut stream) = ws.ws.split();
        sink.send(Message::Text(
            json!({ "type": "hello", "role": "recorder", "key": key, "live": live })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let (tx, commands) = mpsc::unbounded_channel();
        let (port, token, k) = (core.port, core.token.clone(), key.clone());
        let task = tokio::spawn(async move {
            while let Some(Ok(m)) = stream.next().await {
                let Message::Text(t) = m else { continue };
                let v: Value = serde_json::from_str(t.as_str()).unwrap();
                if v["type"] != "recorder_command" {
                    continue;
                }
                let c = v["command"].clone();
                if c["do"] == "listSources" {
                    let body = json!({ "requestId": c["requestId"], "result": sources() });
                    let bearer = format!("Bearer {token}");
                    let b = serde_json::to_vec(&body).unwrap();
                    let r = http(
                        port,
                        "POST",
                        "/api/recorder/reply",
                        &[("authorization", &bearer), ("x-ovs-recorder", &k)],
                        Some(&b),
                    )
                    .await;
                    assert_eq!(r.status, 200, "{}", r.text());
                } else {
                    let _ = tx.send(c);
                }
            }
        });
        wait_available(core, true).await;
        FakeRecorder {
            key,
            sink,
            commands,
            task,
        }
    }

    /// The next command (10 s timeout).
    async fn command(&mut self) -> Value {
        tokio::time::timeout(std::time::Duration::from_secs(10), self.commands.recv())
            .await
            .expect("timed out waiting for a recorder command")
            .expect("recorder gone")
    }

    /// No command arrives within `ms`.
    async fn quiet(&mut self, ms: u64) {
        if let Ok(Some(c)) =
            tokio::time::timeout(std::time::Duration::from_millis(ms), self.commands.recv()).await
        {
            panic!("unexpected command {c}");
        }
    }

    /// Says what it is capturing now (`{id, dir}`, or null).
    async fn live(&mut self, live: Value) {
        self.sink
            .send(Message::Text(
                json!({ "type": "recorder_live", "live": live })
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
    }

    async fn close(mut self) {
        let _ = self.sink.send(Message::Close(None)).await;
        let _ = self.sink.close().await;
        self.task.abort();
    }
}

async fn wait_available(core: &Core, want: bool) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if core.get("/api/recorder").await.json()["available"] == want {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "recorder available never became {want}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

/// A request from the recorder (with its key).
async fn as_recorder(core: &Core, key: &str, path: &str, body: Value) -> Resp {
    let bearer = format!("Bearer {}", core.token);
    core.raw(
        "POST",
        path,
        &[("authorization", &bearer), ("x-ovs-recorder", key)],
        Some(&body),
    )
    .await
}

fn start_body(actor: Value) -> Value {
    json!({
        "sources": { "screen": "screen:2:0", "systemSound": true, "webcam": "cam-1", "mic": "default" },
        "note": "a demo of the export dialog",
        "actor": actor
    })
}

async fn agent_start(core: &Core) -> Value {
    let r = core.post("/api/recordings", start_body(agent())).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

async fn view(core: &Core, id: &str) -> Value {
    let r = core.get(&format!("/api/recordings/{id}")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

fn id_of(started: &Value) -> String {
    started["recording"]["id"].as_str().unwrap().to_string()
}

fn code(r: &Resp) -> String {
    r.json()["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

// --- tests ----------------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn without_a_recorder_recording_says_it_needs_the_desktop_app() {
    let core = Core::boot().await;
    core.with_project().await;
    assert_eq!(
        core.get("/api/recorder").await.json(),
        json!({ "available": false })
    );
    let r = core.post("/api/recordings", start_body(agent())).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(code(&r), "NoRecorder");
    assert_eq!(
        r.json()["error"]["message"],
        "Recording needs the OVS desktop app."
    );
    let s = core.get("/api/recorder/sources").await;
    assert_eq!(s.status, 409, "{}", s.text());
    assert_eq!(code(&s), "NoRecorder");
    // Registered but never connected: still no recorder.
    let reg = core.post("/api/recorder/register", json!({})).await;
    assert_eq!(reg.status, 200);
    assert_eq!(core.get("/api/recorder").await.json()["available"], false);
    let c = core.get("/api/recordings/current").await.json();
    assert_eq!(c, json!({ "recording": null, "recorder": false }));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_source_list_comes_from_the_recorder() {
    let core = Core::boot().await;
    let _rec = FakeRecorder::start(&core).await;
    let s = core.get("/api/recorder/sources").await;
    assert_eq!(s.status, 200, "{}", s.text());
    assert_eq!(s.json(), sources());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorder_is_not_an_agent() {
    let core = Core::boot().await;
    let mut events = core.events().await;
    let _rec = FakeRecorder::start(&core).await;
    let e = events
        .wait_for(|e| e["type"] == "recording" && e["recorder"] == true)
        .await;
    assert_eq!(e["recording"], Value::Null);
    // Even a recorder hello that names a client is not an agent.
    let mut other = core.events().await;
    other
        .ws
        .send(Message::Text(
            json!({ "type": "hello", "role": "recorder", "key": "x", "client": "ovs-recorder" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(core.handle().agents().list().is_empty());
    assert_eq!(core.get("/api/agents").await.json()["agents"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_start_asks_and_only_the_recorder_answers() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    let mut rec = FakeRecorder::start(&core).await;
    let started = agent_start(&core).await;
    assert_eq!(started["waitingForUser"], true);
    let v = &started["recording"];
    assert_eq!(v["phase"], "asking");
    assert_eq!(v["by"], agent());
    assert_eq!(v["note"], "a demo of the export dialog");
    assert_eq!(v["timeline"], true);
    assert_eq!(v["sequence"], seq.as_str());
    assert_eq!(v["utcOffsetMin"], 540);
    assert_eq!(
        v["sources"],
        json!({
            "screen": { "id": "screen:2:0", "name": "Screen 2" }, "systemSound": true,
            "webcam": { "id": "cam-1", "name": "HD Webcam" }, "mic": { "id": "default", "name": "Default - Microphone" }
        })
    );
    let rel = v["dir"].as_str().unwrap();
    assert!(rel.starts_with("media/recordings/"), "{rel}");
    assert!(dir.join(rel).is_dir(), "the folder is made");
    let ask = rec.command().await;
    assert_eq!(ask["do"], "ask");
    assert_eq!(ask["recording"]["sources"]["screen"]["name"], "Screen 2");
    assert_eq!(ask["recording"]["id"], v["id"]);
    let id = id_of(&started);
    // The agent (or anyone without the recorder's key) cannot answer for the user.
    let no = core
        .post(
            &format!("/api/recordings/{id}/answer"),
            json!({ "allow": true }),
        )
        .await;
    assert_eq!(no.status, 403, "{}", no.text());
    assert_eq!(code(&no), "Forbidden");
    assert_eq!(
        no.json()["error"]["message"],
        "Only the user answers, in the recording bar."
    );
    let wrong_key = as_recorder(
        &core,
        "not-the-key",
        &format!("/api/recordings/{id}/answer"),
        json!({ "allow": true }),
    )
    .await;
    assert_eq!(wrong_key.status, 403);
    assert_eq!(view(&core, &id).await["phase"], "asking");
    let yes = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/answer"),
        json!({ "allow": true }),
    )
    .await;
    assert_eq!(yes.status, 200, "{}", yes.text());
    assert_eq!(yes.json()["phase"], "countdown");
    let start = rec.command().await;
    assert_eq!(start["do"], "start");
    assert_eq!(start["recording"]["id"], id.as_str());
    assert_eq!(view(&core, &id).await["phase"], "countdown");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_with_the_key_counts_down_at_once() {
    let core = Core::boot().await;
    core.with_project().await;
    let mut rec = FakeRecorder::start(&core).await;
    let mut events = core.events().await;
    let r = as_recorder(
        &core,
        &rec.key,
        "/api/recordings",
        json!({ "sources": { "mic": "default" }, "timeline": false, "actor": human() }),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let started = r.json();
    assert_eq!(started["waitingForUser"], false);
    assert_eq!(started["recording"]["phase"], "countdown");
    assert_eq!(started["recording"]["timeline"], false);
    // No screen named: the primary screen (the first in the recorder's list).
    assert_eq!(
        started["recording"]["sources"]["screen"],
        json!({ "id": "screen:1:0", "name": "Screen 1" })
    );
    assert_eq!(started["recording"]["sources"]["webcam"], Value::Null);
    let c = rec.command().await;
    assert_eq!(c["do"], "start");
    let id = id_of(&started);
    events
        .wait_for(|e| e["type"] == "recording" && e["recording"]["phase"] == "countdown")
        .await;
    let s = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/started"),
        json!({}),
    )
    .await;
    assert_eq!(s.status, 200, "{}", s.text());
    assert_eq!(s.json()["phase"], "recording");
    let e = events
        .wait_for(|e| e["type"] == "recording" && e["recording"]["phase"] == "recording")
        .await;
    assert_eq!(e["recorder"], true);
    // Only the recorder says it started or failed.
    let no = core
        .post(
            &format!("/api/recordings/{id}/failed"),
            json!({ "code": "x", "message": "y" }),
        )
        .await;
    assert_eq!(no.status, 403);
    let cur = core.get("/api/recordings/current").await.json();
    assert_eq!(cur["recording"]["id"], id.as_str());
    assert_eq!(cur["recorder"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn with_record_without_asking_an_agent_start_counts_down() {
    let core = Core::boot().await;
    core.with_project().await;
    save_settings(
        core.home.path(),
        &Settings {
            record_without_asking: true,
            ..Settings::default()
        },
    )
    .unwrap();
    assert_eq!(
        core.get("/api/settings").await.json()["recordWithoutAsking"],
        true
    );
    let mut rec = FakeRecorder::start(&core).await;
    let started = agent_start(&core).await;
    assert_eq!(started["waitingForUser"], false);
    assert_eq!(started["recording"]["phase"], "countdown");
    assert_eq!(rec.command().await["do"], "start");
    // Only the user changes it: an agent's request is refused (to turn it on or off), the studio's (no actor) is saved.
    let on = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "recordWithoutAsking": true, "actor": agent() })),
        )
        .await;
    assert_eq!(on.status, 403, "{}", on.text());
    assert_eq!(code(&on), "Forbidden");
    let no = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "recordWithoutAsking": false, "actor": agent() })),
        )
        .await;
    assert_eq!(no.status, 403, "{}", no.text());
    assert_eq!(code(&no), "Forbidden");
    assert_eq!(
        core.get("/api/settings").await.json()["recordWithoutAsking"],
        true
    );
    let yes = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "recordWithoutAsking": false })),
        )
        .await;
    assert_eq!(yes.status, 200, "{}", yes.text());
    assert_eq!(yes.json()["recordWithoutAsking"], false);
    assert_eq!(
        core.get("/api/settings").await.json()["recordWithoutAsking"],
        false
    );
    let bad = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "recordWithoutAsking": "yes" })),
        )
        .await;
    assert_eq!(bad.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn deny_refuses_and_no_answer_refuses_after_two_minutes() {
    let core = Core::boot().await;
    let (project, _, _) = core.with_project().await;
    let clock = manual_clock(&core);
    let mut rec = FakeRecorder::start(&core).await;
    let mut events = core.events().await;
    let first = agent_start(&core).await;
    assert_eq!(rec.command().await["do"], "ask");
    let id = id_of(&first);
    let folder = project.join(first["recording"]["dir"].as_str().unwrap());
    assert!(folder.is_dir());
    let no = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/answer"),
        json!({ "allow": false }),
    )
    .await;
    assert_eq!(no.status, 200, "{}", no.text());
    assert_eq!(no.json()["phase"], "refused");
    assert_eq!(no.json()["reason"], "denied");
    // Nothing was recorded: no empty folder is left behind.
    gone(&folder).await;
    // A refused request sends the recorder nothing more.
    rec.quiet(200).await;

    let second = agent_start(&core).await;
    assert_eq!(rec.command().await["do"], "ask");
    let id2 = id_of(&second);
    let folder2 = project.join(second["recording"]["dir"].as_str().unwrap());
    // Even with the shell's initial manifest (nothing in it) the folder goes.
    write_recording(
        &folder2,
        &id2,
        clock.now_ms(),
        "recording",
        &[(SourceKind::Screen, 0.0, &[][..])],
    );
    clock.advance(119_999);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(view(&core, &id2).await["phase"], "asking");
    clock.advance(1);
    let e = events
        .wait_for(|e| {
            e["type"] == "recording"
                && e["recording"]["id"] == id2.as_str()
                && e["recording"]["phase"] == "refused"
        })
        .await;
    assert_eq!(e["recording"]["reason"], "noAnswer");
    gone(&folder2).await;
    assert_eq!(view(&core, &id2).await["reason"], "noAnswer");
    // The past one is still there.
    assert_eq!(view(&core, &id).await["reason"], "denied");
    // Answering after the timeout is a wrong transition.
    let late = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id2}/answer"),
        json!({ "allow": true }),
    )
    .await;
    assert_eq!(late.status, 409, "{}", late.text());
    assert_eq!(code(&late), "Invalid");
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_resume_stop_send_commands_and_track_elapsed() {
    let core = Core::boot().await;
    core.with_project().await;
    let clock = manual_clock(&core);
    let mut rec = FakeRecorder::start(&core).await;
    let r = as_recorder(&core, &rec.key, "/api/recordings", start_body(human())).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = id_of(&r.json());
    assert_eq!(rec.command().await["do"], "start");
    let s = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/started"),
        json!({}),
    )
    .await;
    assert_eq!(s.status, 200, "{}", s.text());
    clock.advance(3000);
    let p = core
        .post(&format!("/api/recordings/{id}/pause"), json!({}))
        .await;
    assert_eq!(p.status, 200, "{}", p.text());
    assert_eq!(p.json()["phase"], "paused");
    let c = rec.command().await;
    assert_eq!(c["do"], "pause");
    assert_eq!(c["recording"]["id"], id.as_str());
    clock.advance(5000);
    assert_eq!(view(&core, &id).await["elapsedMs"], 3000);
    let again = core
        .post(&format!("/api/recordings/{id}/pause"), json!({}))
        .await;
    assert_eq!(again.status, 409, "{}", again.text());
    assert_eq!(code(&again), "Invalid");
    assert!(again.text().contains("paused"), "{}", again.text());
    // Resume only from the recording bar (the recorder's key): the user resumes what they or an agent paused.
    let re = core
        .post(&format!("/api/recordings/{id}/resume"), json!({}))
        .await;
    assert_eq!(re.status, 403, "{}", re.text());
    assert_eq!(view(&core, &id).await["phase"], "paused");
    let re = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/resume"),
        json!({}),
    )
    .await;
    assert_eq!(re.status, 200, "{}", re.text());
    assert_eq!(rec.command().await["do"], "resume");
    clock.advance(2000);
    assert_eq!(view(&core, &id).await["elapsedMs"], 5000);
    let st = core
        .post(&format!("/api/recordings/{id}/stop"), json!({}))
        .await;
    assert_eq!(st.status, 200, "{}", st.text());
    assert_eq!(st.json()["phase"], "saving");
    assert_eq!(rec.command().await["do"], "stop");
    clock.advance(9000);
    assert_eq!(view(&core, &id).await["elapsedMs"], 5000);
    let late = core
        .post(&format!("/api/recordings/{id}/pause"), json!({}))
        .await;
    assert_eq!(late.status, 409);
    assert!(late.text().contains("saving"), "{}", late.text());
    let missing = core.get("/api/recordings/nope").await;
    assert_eq!(missing.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_at_a_time() {
    let core = Core::boot().await;
    core.with_project().await;
    let mut rec = FakeRecorder::start(&core).await;
    agent_start(&core).await;
    assert_eq!(rec.command().await["do"], "ask");
    let busy = core.post("/api/recordings", start_body(agent())).await;
    assert_eq!(busy.status, 409, "{}", busy.text());
    assert_eq!(code(&busy), "RecordingBusy");
    assert_eq!(
        busy.json()["error"]["message"],
        "A recording is already running."
    );
    let busy2 = as_recorder(&core, &rec.key, "/api/recordings", start_body(human())).await;
    assert_eq!(busy2.status, 409);
    assert_eq!(code(&busy2), "RecordingBusy");
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_while_asking_is_cancelled() {
    let core = Core::boot().await;
    let (project, _, _) = core.with_project().await;
    let mut rec = FakeRecorder::start(&core).await;
    let started = agent_start(&core).await;
    let id = id_of(&started);
    let folder = project.join(started["recording"]["dir"].as_str().unwrap());
    assert_eq!(rec.command().await["do"], "ask");
    let st = core
        .post(&format!("/api/recordings/{id}/stop"), json!({}))
        .await;
    assert_eq!(st.status, 200, "{}", st.text());
    assert_eq!(st.json()["phase"], "refused");
    assert_eq!(st.json()["reason"], "cancelled");
    gone(&folder).await;
    // Nothing was captured, so nothing to stop.
    rec.quiet(200).await;
    // Not live any more: a new one may start.
    agent_start(&core).await;
    assert_eq!(rec.command().await["do"], "ask");
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_source_ids_are_invalid() {
    let core = Core::boot().await;
    core.with_project().await;
    let _rec = FakeRecorder::start(&core).await;
    for sources in [
        json!({ "screen": "screen:9:0" }),
        json!({ "webcam": "no-such-camera" }),
        json!({ "mic": "no-such-mic" }),
    ] {
        let r = core
            .post(
                "/api/recordings",
                json!({ "sources": sources, "actor": agent() }),
            )
            .await;
        assert_eq!(r.status, 400, "{sources}: {}", r.text());
        assert_eq!(code(&r), "Invalid");
        assert!(r.text().contains("list_recording_sources"), "{}", r.text());
    }
    let none = core
        .post(
            "/api/recordings",
            json!({ "sources": { "screen": "none" }, "actor": agent() }),
        )
        .await;
    assert_eq!(none.status, 400, "{}", none.text());
    // A window is a screen source too.
    let w = core
        .post(
            "/api/recordings",
            json!({ "sources": { "screen": "window:42:0" }, "actor": agent() }),
        )
        .await;
    assert_eq!(w.status, 200, "{}", w.text());
    assert_eq!(
        w.json()["recording"]["sources"]["screen"]["name"],
        "Notepad"
    );
    // No recording is left behind by the refused ones.
    assert_eq!(
        core.get("/api/recordings/current").await.json()["recording"]["id"],
        w.json()["recording"]["id"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_project_there_is_nothing_to_record_into() {
    let core = Core::boot().await;
    let _rec = FakeRecorder::start(&core).await;
    let r = core.post("/api/recordings", start_body(agent())).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(code(&r), "NoProject");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_project_switch_while_a_recording_starts_or_saves() {
    let core = Core::boot().await;
    let (first, _, _) = core.with_project().await;
    let other = core.tmp.path().join("다른 프로젝트");
    let mut rec = FakeRecorder::start(&core).await;
    let r = as_recorder(&core, &rec.key, "/api/recordings", start_body(human())).await;
    let id = id_of(&r.json());
    assert_eq!(rec.command().await["do"], "start");
    // Counting down: the recorder opens its files in the open project when the countdown ends.
    let c = core
        .post(
            "/api/project/create",
            json!({ "dir": other, "name": "Other" }),
        )
        .await;
    assert_eq!(c.status, 409, "{}", c.text());
    assert_eq!(code(&c), "RecordingRunning");
    assert_eq!(
        c.json()["error"]["message"],
        "A recording is starting. Wait until it records, or stop it."
    );
    let o = core
        .post("/api/project/open", json!({ "dir": first }))
        .await;
    assert_eq!(o.status, 409);
    assert_eq!(code(&o), "RecordingRunning");
    let x = core.post("/api/project/close", json!({})).await;
    assert_eq!(x.status, 409, "{}", x.text());
    assert_eq!(code(&x), "RecordingRunning");
    // Saving still writes into this project.
    core.post(&format!("/api/recordings/{id}/stop"), json!({}))
        .await;
    let o = core
        .post("/api/project/open", json!({ "dir": first }))
        .await;
    assert_eq!(code(&o), "RecordingRunning");
    let x = core.post("/api/project/close", json!({})).await;
    assert_eq!(code(&x), "RecordingRunning");
    assert_eq!(
        x.json()["error"]["message"],
        "A recording is being saved. Wait for it to finish."
    );
    let f = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/failed"),
        json!({ "code": "DiskFull", "message": "The disk is full." }),
    )
    .await;
    assert_eq!(f.status, 200, "{}", f.text());
    assert_eq!(f.json()["phase"], "failed");
    assert_eq!(f.json()["error"]["code"], "DiskFull");
    let c = core
        .post(
            "/api/project/create",
            json!({ "dir": other, "name": "Other" }),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_recorder_unregisters_and_a_new_one_can_register() {
    let core = Core::boot().await;
    let mut events = core.events().await;
    let rec = FakeRecorder::start(&core).await;
    events
        .wait_for(|e| e["type"] == "recording" && e["recorder"] == true)
        .await;
    rec.close().await;
    events
        .wait_for(|e| e["type"] == "recording" && e["recorder"] == false)
        .await;
    wait_available(&core, false).await;
    let next = FakeRecorder::start(&core).await;
    assert!(!next.key.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_live_registration_is_refused() {
    let core = Core::boot().await;
    let clock = manual_clock(&core);
    let rec = FakeRecorder::start(&core).await;
    let r = core.post("/api/recorder/register", json!({})).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(code(&r), "RecorderTaken");
    rec.close().await;
    wait_available(&core, false).await;
    // A registration that never says hello does not hold the recorder: the next one replaces it.
    let a = core.post("/api/recorder/register", json!({})).await;
    assert_eq!(a.status, 200);
    let b = core.post("/api/recorder/register", json!({})).await;
    assert_eq!(b.status, 200, "{}", b.text());
    // ...and its key lapses after 10 s without a hello.
    clock.advance(10_001);
    let mut late = core.events().await;
    late.ws
        .send(Message::Text(
            json!({ "type": "hello", "role": "recorder", "key": b.json()["key"] })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(core.get("/api/recorder").await.json()["available"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn adopt_takes_over_a_running_recording() {
    let core = Core::boot().await;
    core.with_project().await;
    let clock = manual_clock(&core);
    let mut rec = FakeRecorder::start(&core).await;
    let now = clock.now_ms();
    let running = json!({
        "id": "rec-from-the-old-core", "phase": "recording", "by": human(), "note": null,
        "sources": { "screen": { "id": "screen:1:0", "name": "Screen 1" }, "systemSound": true, "webcam": null, "mic": null },
        "timeline": true, "sequence": "seq-1", "dir": "media/recordings/2026-12-09_10-00-00",
        "askedAt": now - 20_000, "startedAt": now - 17_000, "reason": null, "error": null, "utcOffsetMin": 540,
        "result": null, "elapsedMs": 7000, "at": now
    });
    let no = core
        .post("/api/recorder/adopt", json!({ "recording": running }))
        .await;
    assert_eq!(no.status, 403, "{}", no.text());
    let asking = {
        let mut v = running.clone();
        v["phase"] = json!("asking");
        v
    };
    let bad = as_recorder(
        &core,
        &rec.key,
        "/api/recorder/adopt",
        json!({ "recording": asking }),
    )
    .await;
    assert_eq!(bad.status, 400, "{}", bad.text());
    let ok = as_recorder(
        &core,
        &rec.key,
        "/api/recorder/adopt",
        json!({ "recording": running }),
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(ok.json()["id"], "rec-from-the-old-core");
    assert_eq!(ok.json()["phase"], "recording");
    assert_eq!(ok.json()["dir"], "media/recordings/2026-12-09_10-00-00");
    assert_eq!(ok.json()["startedAt"], now - 17_000);
    assert_eq!(ok.json()["elapsedMs"], 7000);
    clock.advance(1000);
    let cur = core.get("/api/recordings/current").await.json();
    assert_eq!(cur["recording"]["id"], "rec-from-the-old-core");
    assert_eq!(cur["recording"]["elapsedMs"], 8000);
    // One live already: a second adopt (another id) or a start is busy.
    let mut other = running.clone();
    other["id"] = json!("another");
    let busy = as_recorder(
        &core,
        &rec.key,
        "/api/recorder/adopt",
        json!({ "recording": other }),
    )
    .await;
    assert_eq!(busy.status, 409);
    assert_eq!(code(&busy), "RecordingBusy");
    // Stop still works on the adopted recording.
    let st = core
        .post("/api/recordings/rec-from-the-old-core/stop", json!({}))
        .await;
    assert_eq!(st.status, 200, "{}", st.text());
    assert_eq!(st.json()["phase"], "saving");
    assert_eq!(st.json()["elapsedMs"], 8000);
    assert_eq!(rec.command().await["do"], "stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_recording_is_adopted_paused() {
    let core = Core::boot().await;
    let clock = manual_clock(&core);
    let rec = FakeRecorder::start(&core).await;
    let now = clock.now_ms();
    let paused = json!({
        "id": "r2", "phase": "paused", "by": agent(), "note": "demo",
        "sources": { "screen": null, "systemSound": false, "webcam": null, "mic": { "id": "default", "name": "Mic" } },
        "timeline": false, "sequence": "seq-1", "dir": "media/recordings/2026-12-09_11-00-00",
        "askedAt": now - 60_000, "startedAt": now - 50_000, "utcOffsetMin": 0, "elapsedMs": 4000, "at": now - 1000
    });
    let ok = as_recorder(
        &core,
        &rec.key,
        "/api/recorder/adopt",
        json!({ "recording": paused }),
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(ok.json()["phase"], "paused");
    clock.advance(5000);
    assert_eq!(view(&core, "r2").await["elapsedMs"], 4000);
    rec.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn adopt_refuses_a_folder_outside_the_recordings() {
    let core = Core::boot().await;
    let rec = FakeRecorder::start(&core).await;
    let now = ovs_core::jobs::now_ms();
    for dir in [
        "media/recordings/../../x",
        "C:/elsewhere",
        "media/other/x",
        "media/recordings/a/b",
    ] {
        let v = json!({
            "id": "r3", "phase": "recording", "by": human(),
            "sources": { "screen": null, "systemSound": true, "webcam": null, "mic": null },
            "timeline": true, "sequence": "s", "dir": dir, "askedAt": now, "startedAt": now, "utcOffsetMin": 0,
            "elapsedMs": 0, "at": now
        });
        let r = as_recorder(
            &core,
            &rec.key,
            "/api/recorder/adopt",
            json!({ "recording": v }),
        )
        .await;
        assert_eq!(r.status, 400, "{dir}: {}", r.text());
    }
}

// --- recorded files, written the way the shell writes them --------------------------------------------------

/// What ffmpeg writes to a pipe (like MediaRecorder: streamed WebM, no duration, no cues).
fn ffmpeg_to_pipe(args: &[&str]) -> Vec<u8> {
    let ff = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let out = std::process::Command::new(ff)
        .args(["-y", "-hide_banner", "-loglevel", "error"])
        .args(args)
        .args(["-f", "webm", "pipe:1"])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// One second of VP8 picture.
fn video() -> &'static [u8] {
    static V: OnceLock<Vec<u8>> = OnceLock::new();
    V.get_or_init(|| {
        ffmpeg_to_pipe(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=30:duration=1",
            "-c:v",
            "libvpx",
        ])
    })
}

/// One second of Opus sound.
fn audio() -> &'static [u8] {
    static A: OnceLock<Vec<u8>> = OnceLock::new();
    A.get_or_init(|| {
        ffmpeg_to_pipe(&[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-c:a",
            "opus",
            "-strict",
            "experimental",
        ])
    })
}

/// The shell's file base for a kind (`systemSound` → `sound`).
fn base(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Screen => "screen",
        SourceKind::SystemSound => "sound",
        SourceKind::Webcam => "webcam",
        SourceKind::Mic => "mic",
    }
}

/// Each source's raw file (`<base>.rec.webm`) and `recording.json` in `state`, as the shell leaves them.
fn write_recording(
    folder: &Path,
    id: &str,
    started_at: i64,
    state: &str,
    sources: &[(SourceKind, f64, &[u8])],
) {
    std::fs::create_dir_all(folder).unwrap();
    let sources = sources
        .iter()
        .map(|(kind, start_ms, data)| {
            let file = format!("{}.rec.webm", base(*kind));
            std::fs::write(folder.join(&file), data).unwrap();
            ManifestSource {
                kind: *kind,
                file,
                mime: if matches!(kind, SourceKind::Screen | SourceKind::Webcam) {
                    "video/webm".into()
                } else {
                    "audio/webm".into()
                },
                start_ms: Some(*start_ms),
                captured_at: None,
                bytes: data.len() as u64,
                ended_early: false,
            }
        })
        .collect();
    manifest::write(
        folder,
        &Manifest {
            version: 1,
            id: id.into(),
            state: state.into(),
            started_at,
            utc_offset_min: 540,
            sources,
            sequence: None,
            timeline: None,
            voice: None,
        },
    )
    .unwrap();
}

/// Screen, computer sound, webcam and mic, starting 0, 40, 100 and 0 ms after the first.
fn four() -> Vec<(SourceKind, f64, &'static [u8])> {
    vec![
        (SourceKind::Screen, 1000.0, video()),
        (SourceKind::SystemSound, 1040.0, audio()),
        (SourceKind::Webcam, 1100.0, video()),
        (SourceKind::Mic, 1000.0, audio()),
    ]
}

/// A new empty project in `<tmp>/<random>/녹화 테스트 프로젝트`; (dir, main sequence, fps).
async fn rec_project(core: &Core) -> (PathBuf, String, f64) {
    let dir = core
        .tmp
        .path()
        .join(format!("{:06x}", fastrand::u32(..0xffffff)))
        .join("녹화 테스트 프로젝트");
    let c = core
        .post("/api/project/create", json!({ "dir": dir, "name": "녹화" }))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let p = &c.json()["project"];
    (
        dir,
        p["mainSequence"].as_str().unwrap().to_string(),
        p["fps"].as_f64().unwrap(),
    )
}

/// The recording's view once it is no longer saving (60 s: ffmpeg may be slow under a full test run).
async fn settled(core: &Core, id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let v = view(core, id).await;
        if v["phase"] != "saving" {
            return v;
        }
        assert!(tokio::time::Instant::now() < deadline, "still saving: {v}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// A user's recording (the recorder's own start) that has begun: (id, project-relative folder, startedAt).
async fn recording_now(core: &Core, rec: &mut FakeRecorder, body: Value) -> (String, String, i64) {
    let r = as_recorder(core, &rec.key, "/api/recordings", body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = id_of(&r.json());
    assert_eq!(rec.command().await["do"], "start");
    let s = as_recorder(
        core,
        &rec.key,
        &format!("/api/recordings/{id}/started"),
        json!({}),
    )
    .await;
    assert_eq!(s.status, 200, "{}", s.text());
    let v = s.json();
    (
        id,
        v["dir"].as_str().unwrap().to_string(),
        v["startedAt"].as_i64().unwrap(),
    )
}

/// Stop, then the recorder says its files are written; returns the answer to `saved`.
async fn stop_and_save(core: &Core, rec: &mut FakeRecorder, id: &str) -> Value {
    let st = core
        .post(&format!("/api/recordings/{id}/stop"), json!({}))
        .await;
    assert_eq!(st.status, 200, "{}", st.text());
    assert_eq!(st.json()["phase"], "saving");
    assert_eq!(rec.command().await["do"], "stop");
    let s = as_recorder(
        core,
        &rec.key,
        &format!("/api/recordings/{id}/saved"),
        json!({}),
    )
    .await;
    assert_eq!(s.status, 200, "{}", s.text());
    s.json()
}

/// `result.<list>` as source → value of `field`.
fn by_source(result: &Value, list: &str, field: &str) -> Vec<(String, String)> {
    result[list]
        .as_array()
        .unwrap_or_else(|| panic!("{list} in {result}"))
        .iter()
        .map(|x| {
            (
                x["source"].as_str().unwrap().to_string(),
                x[field].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn find<'a>(pairs: &'a [(String, String)], source: &str) -> &'a str {
    &pairs.iter().find(|(s, _)| s == source).unwrap().1
}

/// Every item of the sequence by id: (track name, start).
async fn items(core: &Core, seq: &str) -> Vec<(String, String, i64)> {
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| {
            let name = t["name"].as_str().unwrap().to_string();
            t["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |i| {
                    (
                        i["id"].as_str().unwrap().to_string(),
                        name.clone(),
                        i["start"].as_i64().unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

async fn track_names(core: &Core, seq: &str) -> Vec<String> {
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

async fn asset_ids(core: &Core) -> Vec<String> {
    let p = core.get("/api/project").await.json();
    p["project"]["assets"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

fn manifest_state(folder: &Path) -> String {
    manifest::read(folder).unwrap().state
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

async fn recovery_recordings(core: &Core) -> Vec<Value> {
    let r = core.get("/api/recovery").await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()["recordings"]
        .as_array()
        .unwrap_or_else(|| panic!("recordings in {}", r.text()))
        .clone()
}

// --- a voice while the timeline plays -----------------------------------------------------------------------------

fn voice_body(at: i64) -> Value {
    json!({
        "sources": { "screen": "none", "mic": "default" },
        "voice": { "at": at },
        "actor": { "kind": "human", "name": "user" }
    })
}

/// The mic's file and a manifest that says when it began and when the timeline did, as the shell leaves them.
fn write_voice(folder: &Path, id: &str, at: i64, before_ms: f64) {
    write_recording(
        folder,
        id,
        1_796_778_000_000,
        "stopped",
        &[(SourceKind::Mic, 1.0, audio())],
    );
    let mut m = manifest::read(folder).unwrap();
    m.sources[0].captured_at = Some(1_796_778_000_000.0);
    m.voice = Some(Voice {
        at,
        played_at: Some(1_796_778_000_000.0 + before_ms),
    });
    manifest::write(folder, &m).unwrap();
}

/// (track, start, in, heard) of every clip of the sequence.
async fn clips_of(core: &Core, seq: &str) -> Vec<(String, i64, i64, bool)> {
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let mut out = vec![];
    for t in s["tracks"].as_array().unwrap() {
        for i in t["items"].as_array().unwrap() {
            out.push((
                t["name"].as_str().unwrap().to_string(),
                i["start"].as_i64().unwrap(),
                i["in"].as_i64().unwrap(),
                i["audio"] != json!(false),
            ));
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn a_voice_is_the_mic_alone_and_has_no_pause() {
    let core = Core::boot().await;
    let _ = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    for bad in [
        json!({ "sources": { "mic": "default" }, "voice": { "at": 0 } }),
        json!({ "sources": { "screen": "none" }, "voice": { "at": 0 } }),
        json!({ "sources": { "screen": "none", "mic": "default", "webcam": "cam-1" }, "voice": { "at": 0 } }),
        json!({ "sources": { "screen": "none", "mic": "default" }, "voice": { "at": -1 } }),
        json!({ "sources": { "screen": "none", "mic": "default" }, "voice": { "at": 0 }, "timeline": false }),
    ] {
        let mut b = bad.clone();
        b["actor"] = json!({ "kind": "human", "name": "user" });
        let r = as_recorder(&core, &rec.key, "/api/recordings", b).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
    let (id, _, _) = recording_now(&core, &mut rec, voice_body(45)).await;
    let v = view(&core, &id).await;
    assert_eq!(v["voice"], json!({ "at": 45 }));
    let p = core
        .post(&format!("/api/recordings/{id}/pause"), json!({}))
        .await;
    assert_eq!(p.status, 409, "{}", p.text());
    // The studio says when it began to play; its first word counts.
    for at in [5000.5, 9000.0] {
        let r = core
            .post(&format!("/api/recordings/{id}/played"), json!({ "at": at }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(r.json()["voice"], json!({ "at": 45, "playedAt": 5000.5 }));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_voice_lands_where_it_began_and_the_next_one_silences_it() {
    let core = Core::boot().await;
    let (project, seq, fps) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let mut takes = vec![];
    for early in [false, true] {
        let (id, dir, _) = recording_now(&core, &mut rec, voice_body(60)).await;
        let folder = project.join(&dir);
        write_voice(&folder, &id, 60, 500.0);
        // The second time the microphone is pulled out: what was said is there all the same.
        let mut m = manifest::read(&folder).unwrap();
        m.sources[0].ended_early = early;
        manifest::write(&folder, &m).unwrap();
        stop_and_save(&core, &mut rec, &id).await;
        let v = settled(&core, &id).await;
        assert_eq!(v["phase"], "done", "{v}");
        takes.push(v["result"].clone());
    }
    let from = (fps / 2.0) as i64;
    assert_eq!(
        clips_of(&core, &seq).await,
        [
            ("A1".into(), 60, from, false),
            ("Voice".into(), 60, from, true)
        ]
    );
    // Each is known by its time, in Media and on its clip.
    let media = core.get("/api/project").await.json()["project"]["assets"].clone();
    for a in media.as_object().unwrap().values() {
        let name = a["path"].as_str().unwrap().rsplit('/').next().unwrap();
        assert!(name.starts_with("Voice ") && name.ends_with(".webm"), "{a}");
    }
    assert_eq!(takes[0]["endedEarly"], Value::Null);
    assert_eq!(takes[1]["endedEarly"], json!(["mic"]));
    assert_eq!(takes[0]["muted"], Value::Null);
    assert_eq!(takes[1]["muted"], json!([takes[0]["clips"][0]["clip"]]));
    // One step: the older take is heard again (the new one's file stays in the media library).
    let h = core.get("/api/history").await.json();
    // (OVS may have written "Media ready" after it, once the sound's picture was drawn.)
    let last = h["entries"]
        .as_array()
        .unwrap()
        .iter()
        .rfind(|e| e["actor"]["kind"] == "human")
        .unwrap()["id"]
        .clone();
    let u = core
        .post(
            "/api/undo",
            json!({ "entryId": last, "actor": { "kind": "human", "name": "user" } }),
        )
        .await;
    assert_eq!(u.status, 200, "{}", u.text());
    assert_eq!(clips_of(&core, &seq).await, [("A1".into(), 60, from, true)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_voice_cut_off_by_a_crash_is_placed_where_it_began() {
    let core = Core::boot().await;
    let (project, seq, fps) = rec_project(&core).await;
    let leaf = "2026-12-23_10-00-00";
    write_voice(
        &project.join("media/recordings").join(leaf),
        "v-1",
        75,
        200.0,
    );
    let p = core
        .post(&format!("/api/recovery/recordings/{leaf}/place"), json!({}))
        .await;
    assert_eq!(p.status, 200, "{}", p.text());
    assert_eq!(
        clips_of(&core, &seq).await,
        [("A1".into(), 75, (fps / 5.0).round() as i64, true)]
    );
}

// --- saving -------------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn stop_then_saved_imports_places_in_one_run_and_finishes() {
    let core = Core::boot().await;
    let (project, seq, fps) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let mut events = core.events().await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    write_recording(&folder, &id, started_at, "stopped", &four());
    // Only the recorder says its files are written, and only while saving.
    let early = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/saved"),
        json!({}),
    )
    .await;
    assert_eq!(early.status, 409, "{}", early.text());
    let no = core
        .post(&format!("/api/recordings/{id}/saved"), json!({}))
        .await;
    assert_eq!(no.status, 403, "{}", no.text());
    let answer = stop_and_save(&core, &mut rec, &id).await;
    // It answers at once; the work goes on in the background.
    assert_eq!(answer["phase"], "saving");
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "done", "{v}");
    let e = events
        .wait_for(|e| {
            e["type"] == "recording"
                && e["recording"]["id"] == id.as_str()
                && e["recording"]["phase"] == "done"
        })
        .await;
    let result = &e["recording"]["result"];
    assert_eq!(&v["result"], result);
    let leaf = dir.rsplit('/').next().unwrap();

    // Four assets, the remuxed files in the recording's folder.
    let assets = by_source(result, "assets", "asset");
    let files = by_source(result, "assets", "file");
    assert_eq!(assets.len(), 4, "{result}");
    for (kind, file) in [
        ("screen", "screen.webm"),
        ("systemSound", "sound.webm"),
        ("webcam", "webcam.webm"),
        ("mic", "mic.webm"),
    ] {
        assert_eq!(
            find(&files, kind),
            format!("media/recordings/{leaf}/{file}")
        );
    }
    assert_eq!(result["micAsset"], find(&assets, "mic"));
    assert_eq!(result["skipped"], json!([]));
    let have = asset_ids(&core).await;
    for (_, a) in &assets {
        assert!(have.contains(a), "{a} in {have:?}");
    }
    // The raw files are gone once their seekable copy exists; the manifest says done.
    assert_eq!(
        names_in(&folder),
        [
            "mic.webm",
            "recording.json",
            "screen.webm",
            "sound.webm",
            "webcam.webm"
        ]
    );
    assert_eq!(manifest_state(&folder), "done");

    // Four new tracks, four clips lined up by their start times (Task 3's offsets).
    let tracks = by_source(result, "tracks", "track");
    let clips = by_source(result, "clips", "clip");
    assert_eq!((tracks.len(), clips.len()), (4, 4), "{result}");
    assert_eq!(
        track_names(&core, &seq).await,
        ["V1", "Screen", "Webcam", "A1", "CC", "Screen sound", "Mic"]
    );
    let all = items(&core, &seq).await;
    let start_of = |kind: &str| {
        let clip = find(&clips, kind);
        all.iter().find(|(i, _, _)| i == clip).unwrap().clone()
    };
    let frames = |ms: f64| (ms * fps / 1000.0).round() as i64;
    assert_eq!(start_of("screen").1, "Screen");
    assert_eq!(start_of("screen").2, 0);
    assert_eq!(start_of("systemSound").2, frames(40.0));
    assert_eq!(start_of("webcam").2, frames(100.0));
    assert_eq!(start_of("mic").2, 0);
    assert_eq!(start_of("webcam").1, "Webcam");

    // One run, named for the local time the recording started, holding the import and the placing.
    let hm = manifest::local_hm(started_at, 540);
    let h = core.get("/api/history?summary=1").await.json();
    let runs: Vec<&Value> = h["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["description"].as_str().unwrap().starts_with("Recording"))
        .collect();
    assert_eq!(runs.len(), 1, "{h}");
    assert_eq!(runs[0]["description"], format!("Recording {hm}"));
    assert!(!runs[0]["endedAt"].is_null());
    let run = runs[0]["id"].as_str().unwrap().to_string();
    let in_run: Vec<&Value> = h["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["runId"] == run.as_str())
        .collect();
    assert_eq!(in_run.len(), 2, "{h}");
    assert!(
        in_run
            .iter()
            .any(|x| x["description"] == format!("Recording {hm}"))
    );

    // Undoing the run takes all of it back.
    let u = core
        .post("/api/undo", json!({ "runId": run, "actor": human() }))
        .await;
    assert_eq!(u.status, 200, "{}", u.text());
    assert_eq!(track_names(&core, &seq).await, ["V1", "A1", "CC"]);
    let have = asset_ids(&core).await;
    for (_, a) in &assets {
        assert!(!have.contains(a), "{a} still in {have:?}");
    }
    // A second `saved` is a wrong transition.
    let again = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/saved"),
        json!({}),
    )
    .await;
    assert_eq!(again.status, 409, "{}", again.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn timeline_off_only_imports() {
    let core = Core::boot().await;
    let (project, seq, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let mut body = start_body(human());
    body["timeline"] = json!(false);
    let (id, dir, started_at) = recording_now(&core, &mut rec, body).await;
    write_recording(&project.join(&dir), &id, started_at, "stopped", &four());
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "done", "{v}");
    let r = &v["result"];
    assert_eq!(r["assets"].as_array().unwrap().len(), 4, "{r}");
    assert_eq!(r["tracks"], json!([]));
    assert_eq!(r["clips"], json!([]));
    assert_eq!(track_names(&core, &seq).await, ["V1", "A1", "CC"]);
    assert_eq!(asset_ids(&core).await.len(), 4);
    assert_eq!(manifest_state(&project.join(&dir)), "done");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_source_is_skipped_not_fatal() {
    let core = Core::boot().await;
    let (project, seq, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let mut sources = four();
    sources[3].2 = &[];
    write_recording(&project.join(&dir), &id, started_at, "stopped", &sources);
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "done", "{v}");
    let r = &v["result"];
    assert_eq!(r["skipped"], json!(["mic"]));
    assert_eq!(r["assets"].as_array().unwrap().len(), 3, "{r}");
    assert_eq!(r["clips"].as_array().unwrap().len(), 3, "{r}");
    assert!(r.get("micAsset").is_none_or(Value::is_null), "{r}");
    assert_eq!(
        track_names(&core, &seq).await,
        ["V1", "Screen", "Webcam", "A1", "CC", "Screen sound"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_will_not_remux_is_skipped_and_its_raw_file_kept() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let mut sources = four();
    sources[2].2 = b"not a recording at all";
    let folder = project.join(&dir);
    write_recording(&folder, &id, started_at, "stopped", &sources);
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "done", "{v}");
    assert_eq!(v["result"]["skipped"], json!(["webcam"]));
    assert_eq!(v["result"]["clips"].as_array().unwrap().len(), 3);
    assert_eq!(
        std::fs::read(folder.join("webcam.rec.webm")).unwrap(),
        b"not a recording at all"
    );
    assert!(!folder.join("webcam.webm").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_playable_raw_file_whose_remux_fails_is_imported_as_it_is() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    write_recording(&folder, &id, started_at, "stopped", &four());
    // A raw webcam file that has a duration (the fixtures' piped WebM has none), so it plays as it is.
    let ff = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let made = std::process::Command::new(ff)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg("testsrc2=size=320x240:rate=30:duration=1")
        .args(["-c:v", "libvpx"])
        .arg(folder.join("webcam.rec.webm"))
        .status()
        .unwrap();
    assert!(made.success());
    // A directory where the remuxed webcam file goes: the rename over it fails, the raw file plays.
    std::fs::create_dir_all(folder.join("webcam.webm")).unwrap();
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "done", "{v}");
    assert_eq!(v["result"]["keptRaw"], json!(["webcam"]), "{v}");
    assert_eq!(v["result"]["skipped"], json!([]), "{v}");
    assert_eq!(v["result"]["clips"].as_array().unwrap().len(), 4);
    let file = by_source(&v["result"], "assets", "file");
    assert!(
        find(&file, "webcam").ends_with("webcam.rec.webm"),
        "{file:?}"
    );
    assert!(folder.join("webcam.rec.webm").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_recorded_fails_and_leaves_nothing_for_recovery() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    write_recording(
        &folder,
        &id,
        started_at,
        "stopped",
        &[
            (SourceKind::Screen, 0.0, &[][..]),
            (SourceKind::Mic, 0.0, &[][..]),
        ],
    );
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "failed", "{v}");
    assert_eq!(v["error"]["code"], "NothingRecorded");
    // Only empty files and the manifest: the folder goes, so recovery never offers it.
    assert!(!folder.exists(), "{}", folder.display());
    assert!(recovery_recordings(&core).await.is_empty());
    // No run was begun for it.
    let h = core.get("/api/history?summary=1").await.json();
    assert_eq!(h["runs"], json!([]), "{h}");
}

/// Live check 2026-12-09: a camera in use by another app failed the start (`DeviceBusy`) and left an empty
/// `media/recordings/<date-time>/` folder behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_fails_before_any_file_leaves_no_folder() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let r = as_recorder(&core, &rec.key, "/api/recordings", start_body(human())).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = id_of(&r.json());
    let folder = project.join(r.json()["recording"]["dir"].as_str().unwrap());
    assert_eq!(rec.command().await["do"], "start");
    assert!(folder.is_dir());
    let f = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/failed"),
        json!({ "code": "DeviceBusy", "message": "The camera is in use by another app." }),
    )
    .await;
    assert_eq!(f.status, 200, "{}", f.text());
    assert_eq!(f.json()["phase"], "failed");
    gone(&folder).await;
    assert!(recovery_recordings(&core).await.is_empty());
}

/// A recording that fails after writing keeps its files for recovery.
#[tokio::test(flavor = "multi_thread")]
async fn a_recording_that_fails_with_files_keeps_them() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    write_recording(
        &folder,
        &id,
        started_at,
        "stopped",
        &[(SourceKind::Screen, 0.0, &b"data"[..])],
    );
    let f = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/failed"),
        json!({ "code": "RecorderCrashed", "message": "The recording window stopped." }),
    )
    .await;
    assert_eq!(f.status, 200, "{}", f.text());
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        folder.join("screen.rec.webm").exists(),
        "{}",
        folder.display()
    );
    assert_eq!(recovery_recordings(&core).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_place_of_a_folder_with_nothing_in_it_removes_it() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let folder = project.join("media/recordings/empty");
    write_recording(
        &folder,
        "empty",
        100,
        "recording",
        &[(SourceKind::Webcam, 0.0, &[][..])],
    );
    assert_eq!(recovery_recordings(&core).await.len(), 1);
    let p = core
        .post("/api/recovery/recordings/empty/place", json!({}))
        .await;
    assert_eq!(p.status, 409, "{}", p.text());
    assert_eq!(code(&p), "NothingRecorded");
    assert!(!folder.exists());
    assert!(recovery_recordings(&core).await.is_empty());
    // A raw file that has bytes but will not remux is kept (the user may still get something out of it).
    let bad = project.join("media/recordings/bad");
    write_recording(
        &bad,
        "bad",
        200,
        "stopped",
        &[(SourceKind::Mic, 0.0, &b"not a recording"[..])],
    );
    let p = core
        .post("/api/recovery/recordings/bad/place", json!({}))
        .await;
    // Not "nothing was recorded": something was, and it is kept.
    assert_eq!(code(&p), "CannotSave", "{}", p.text());
    assert!(p.text().contains("is kept"), "{}", p.text());
    assert!(bad.join("mic.rec.webm").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_none_of_whose_files_will_remux_says_so_and_stays_for_recovery() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    write_recording(
        &folder,
        &id,
        started_at,
        "stopped",
        &[
            (SourceKind::Screen, 0.0, &b"not a recording"[..]),
            (SourceKind::Mic, 0.0, &[][..]),
        ],
    );
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "failed", "{v}");
    assert_eq!(v["error"]["code"], "CannotSave", "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("What was recorded is kept"),
        "{v}"
    );
    assert!(folder.join("screen.rec.webm").is_file());
    assert_eq!(recovery_recordings(&core).await.len(), 1);
}

// --- saved as the user when the recording's actor may not edit now -----------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_users_recording_saved_while_an_agent_works_is_placed() {
    let core = Core::boot().await;
    let (project, seq, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    write_recording(&project.join(&dir), &id, started_at, "stopped", &four());
    let r = core
        .post(
            "/api/runs",
            json!({ "actor": agent(), "description": "Cut the intro" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "done", "{v}");
    assert_eq!(v["result"]["clips"].as_array().unwrap().len(), 4);
    assert_eq!(track_names(&core, &seq).await.len(), 7);
    let h = core.get("/api/history?summary=1").await.json();
    let run = h["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["description"].as_str().unwrap().starts_with("Recording "))
        .unwrap_or_else(|| panic!("{h}"))
        .clone();
    assert_eq!(run["actor"], human());
    assert!(!run["endedAt"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_recording_saved_after_stop_is_placed_as_the_user() {
    let core = Core::boot().await;
    let (project, seq, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let started = agent_start(&core).await;
    let id = id_of(&started);
    assert_eq!(rec.command().await["do"], "ask");
    let path = |what: &str| format!("/api/recordings/{id}/{what}");
    let a = as_recorder(&core, &rec.key, &path("answer"), json!({ "allow": true })).await;
    assert_eq!(a.status, 200, "{}", a.text());
    assert_eq!(rec.command().await["do"], "start");
    let s = as_recorder(&core, &rec.key, &path("started"), json!({})).await;
    assert_eq!(s.status, 200, "{}", s.text());
    let dir = s.json()["dir"].as_str().unwrap().to_string();
    let started_at = s.json()["startedAt"].as_i64().unwrap();
    write_recording(&project.join(&dir), &id, started_at, "stopped", &four());
    let stop = core.post("/api/agent-work/stop", json!({})).await;
    assert_eq!(stop.status, 200, "{}", stop.text());
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "done", "{v}");
    assert_eq!(v["result"]["clips"].as_array().unwrap().len(), 4);
    assert_eq!(track_names(&core, &seq).await.len(), 7);
    let h = core.get("/api/history?summary=1").await.json();
    let run = h["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["description"].as_str().unwrap().starts_with("Recording "))
        .unwrap_or_else(|| panic!("{h}"))
        .clone();
    assert_eq!(run["actor"], json!({ "kind": "human", "name": "user" }));
}

/// The open project's assets, once there are `n` (60 s: placing remuxes first).
async fn assets_become(core: &Core, n: usize) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let have = asset_ids(core).await;
        if have.len() == n {
            return have;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "assets {have:?}, waiting for {n}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// No folder of the project is being saved or placed any more.
async fn placing_ends(core: &Core, folder: &Path) {
    let hub = core.handle().recording();
    until("placing ended", || !hub.claimed(folder)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_keeps_going_when_its_project_closes_and_lands_in_it_when_it_opens_again() {
    let core = Core::boot().await;
    let (project, seq, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    // Recording (its files are open in the project's folder): the project may close.
    let x = core.post("/api/project/close", json!({})).await;
    assert_eq!(x.status, 200, "{}", x.text());
    assert_eq!(core.get("/api/project").await.status, 400);
    assert_eq!(view(&core, &id).await["phase"], "recording");
    // The recorder writes on; it stops with no project open.
    write_recording(&folder, &id, started_at, "stopped", &four());
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    // Saved in its own project's folder, waiting to be added to that project.
    assert_eq!(v["phase"], "done", "{v}");
    assert_eq!(
        v["result"]["waitingFor"],
        project.to_string_lossy().as_ref()
    );
    assert_eq!(v["result"]["waitingForName"], "녹화");
    assert_eq!(manifest_state(&folder), "stopped");
    // When that project opens, the recording is added to it (one run, on the timeline it was recorded for), and
    // recovery does not offer it as well.
    let mut events = core.events().await;
    let o = core
        .post("/api/project/open", json!({ "dir": project }))
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    assert!(recovery_recordings(&core).await.is_empty());
    assert_eq!(assets_become(&core, 4).await.len(), 4);
    // Every window hears that it was added, and to which project.
    let added = events.wait_for(|e| e["type"] == "recording_added").await;
    assert_eq!(added["id"], id.as_str());
    assert_eq!(added["project"], project.to_string_lossy().as_ref());
    assert_eq!(added["projectName"], "녹화");
    placing_ends(&core, &folder).await;
    assert_eq!(manifest_state(&folder), "done");
    assert_eq!(
        track_names(&core, &seq).await,
        ["V1", "Screen", "Webcam", "A1", "CC", "Screen sound", "Mic"]
    );
    assert!(recovery_recordings(&core).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_stopped_while_another_project_is_open_lands_in_its_own_when_that_opens() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    write_recording(&folder, &id, started_at, "stopped", &four());
    // While it records, another project may open.
    let other = core.tmp.path().join("다른 프로젝트");
    let c = core
        .post("/api/project/create", json!({ "dir": other, "name": "x" }))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "done", "{v}");
    // Nothing went into the other project, and the recording's files are as the shell left them.
    assert!(asset_ids(&core).await.is_empty());
    assert_eq!(
        names_in(&folder),
        [
            "mic.rec.webm",
            "recording.json",
            "screen.rec.webm",
            "sound.rec.webm",
            "webcam.rec.webm"
        ]
    );
    // Back in its own project, it is added.
    let o = core
        .post("/api/project/open", json!({ "dir": project }))
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    assert_eq!(assets_become(&core, 4).await.len(), 4);
    placing_ends(&core, &folder).await;
    assert_eq!(manifest_state(&folder), "done");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_under_a_saving_recording_makes_it_wait_for_its_project() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    write_recording(&folder, &id, started_at, "stopped", &four());
    let (reached, go) = pause_after_remux(&core);
    stop_and_save(&core, &mut rec, &id).await;
    tokio::time::timeout(std::time::Duration::from_secs(30), reached)
        .await
        .expect("saving never reached the step after the remux")
        .unwrap();
    // The routes refuse a switch now; the service does not.
    let other = core.tmp.path().join("다른 프로젝트");
    core.handle()
        .service()
        .create(&other, "Other", Default::default())
        .await
        .unwrap();
    go.lock().unwrap().take().unwrap().send(()).unwrap();
    let v = settled(&core, &id).await;
    // Not a failure: it waits for its own project, as one stopped while that project was closed.
    assert_eq!(v["phase"], "done", "{v}");
    assert_eq!(
        v["result"]["waitingFor"],
        project.to_string_lossy().as_ref()
    );
    assert!(asset_ids(&core).await.is_empty());
    core.handle().recording().set_after_remux(None);
    placing_ends(&core, &folder).await;
    let o = core
        .post("/api/project/open", json!({ "dir": project }))
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    assert_eq!(assets_become(&core, 4).await.len(), 4);
    placing_ends(&core, &folder).await;
    assert_eq!(manifest_state(&folder), "done");
    assert!(recovery_recordings(&core).await.is_empty());
    let _ = dir;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_recording_goes_on_when_its_project_closes() {
    let core = Core::boot().await;
    rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, _, _) = recording_now(&core, &mut rec, start_body(human())).await;
    let p = core
        .post(&format!("/api/recordings/{id}/pause"), json!({}))
        .await;
    assert_eq!(p.json()["phase"], "paused", "{}", p.text());
    let x = core.post("/api/project/close", json!({})).await;
    assert_eq!(x.status, 200, "{}", x.text());
    assert_eq!(view(&core, &id).await["phase"], "paused");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_recording_is_offered_by_recovery_after_a_restart() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let folder = project.join(&dir);
    assert_eq!(core.post("/api/project/close", json!({})).await.status, 200);
    write_recording(&folder, &id, started_at, "stopped", &four());
    stop_and_save(&core, &mut rec, &id).await;
    assert_eq!(settled(&core, &id).await["phase"], "done");
    // A new core (the app restarted) never heard of the wait: recovery offers it in its project.
    let next = Core::boot().await;
    let o = next
        .post("/api/project/open", json!({ "dir": project }))
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    let list = recovery_recordings(&next).await;
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["dir"], dir.as_str());
    assert!(asset_ids(&next).await.is_empty());
}

/// A running recording's view as the old core gave it, for `adopt`: `project` its project folder.
fn old_view(id: &str, dir: &str, project: &Path, now: i64) -> Value {
    json!({
        "id": id, "phase": "recording", "by": human(), "note": null,
        "sources": { "screen": { "id": "screen:1:0", "name": "Screen 1" }, "systemSound": true, "webcam": null, "mic": null },
        "timeline": true, "sequence": "seq-1", "dir": dir, "project": project,
        "askedAt": now - 20_000, "startedAt": now - 17_000, "reason": null, "error": null, "utcOffsetMin": 540,
        "result": null, "elapsedMs": 7000, "at": now
    })
}

/// Adopts `view` with a new recorder; the project the core keeps for it.
async fn adopted_project(core: &Core, view: Value) -> Value {
    let rec = FakeRecorder::start(core).await;
    let r = as_recorder(
        core,
        &rec.key,
        "/api/recorder/adopt",
        json!({ "recording": view }),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    // Ended again, so the next one may be adopted.
    let f = as_recorder(
        core,
        &rec.key,
        &format!("/api/recordings/{id}/failed"),
        json!({ "code": "Gone", "message": "gone" }),
    )
    .await;
    assert_eq!(f.status, 200, "{}", f.text());
    rec.close().await;
    wait_available(core, false).await;
    r.json()["project"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn adopt_keeps_a_named_project_only_when_it_is_a_real_project_folder_holding_the_recording() {
    let core = Core::boot().await;
    let (a, _, _) = rec_project(&core).await;
    let (b, _, _) = rec_project(&core).await;
    let open = json!(b.to_string_lossy());
    let leaf = "media/recordings/2026-12-11_10-00-00";
    let now = core.handle().recording().now();
    // A folder holding the recording but no project.json: not a project.
    let bare = core.tmp.path().join("no project");
    write_recording(
        &bare.join(leaf),
        "rec-bare",
        now - 17_000,
        "recording",
        &four(),
    );
    assert_eq!(
        adopted_project(&core, old_view("rec-bare", leaf, &bare, now)).await,
        open
    );
    // A real project holding it: kept.
    write_recording(&a.join(leaf), "rec-a", now - 17_000, "recording", &four());
    assert_eq!(
        adopted_project(&core, old_view("rec-a", leaf, &a, now)).await,
        json!(a.to_string_lossy())
    );
    // The same folder by a UNC or `\\?\` path: refused (the open project, as for any other doubt).
    if cfg!(windows) {
        write_recording(&a.join(leaf), "rec-unc", now - 17_000, "recording", &four());
        let verbatim = PathBuf::from(format!(r"\\?\{}", a.display()));
        assert_eq!(
            adopted_project(&core, old_view("rec-unc", leaf, &verbatim, now)).await,
            open
        );
    }
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_project_named_in_another_case_is_the_same_folder_on_windows() {
    let core = Core::boot().await;
    let (a, _, _) = rec_project(&core).await;
    let leaf = "media/recordings/2026-12-11_10-00-00";
    let folder = a.join(leaf);
    let now = core.handle().recording().now();
    write_recording(&folder, "rec-case", now - 17_000, "recording", &four());
    let shouted = PathBuf::from(a.to_string_lossy().to_uppercase());
    let mut rec = FakeRecorder::start(&core).await;
    let r = as_recorder(
        &core,
        &rec.key,
        "/api/recorder/adopt",
        json!({ "recording": old_view("rec-case", leaf, &shouted, now) }),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // A is open: saved straight into it, not waiting for "another" project.
    write_recording(&folder, "rec-case", now - 17_000, "stopped", &four());
    stop_and_save(&core, &mut rec, "rec-case").await;
    let v = settled(&core, "rec-case").await;
    assert_eq!(v["phase"], "done", "{v}");
    assert!(v["result"]["waitingFor"].is_null(), "{v}");
    assert_eq!(asset_ids(&core).await.len(), 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recordings_view_names_its_project_and_adopt_keeps_it() {
    let core = Core::boot().await;
    let (a, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, _, _) = recording_now(&core, &mut rec, start_body(human())).await;
    // The recorder writes into the folder the core names (not whatever is open when the countdown ends).
    assert_eq!(
        view(&core, &id).await["project"],
        a.to_string_lossy().as_ref()
    );
    let f = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/failed"),
        json!({ "code": "DiskFull", "message": "The disk is full." }),
    )
    .await;
    assert_eq!(f.status, 200, "{}", f.text());
    rec.close().await;
    wait_available(&core, false).await;

    // After a restart the shell reopened another project (B); the recording still belongs to A.
    let leaf = "media/recordings/2026-12-11_10-00-00";
    let folder = a.join(leaf);
    let now = core.handle().recording().now();
    write_recording(&folder, "rec-a", now - 17_000, "recording", &four());
    let (b, _, _) = rec_project(&core).await;
    let mut next = FakeRecorder::start(&core).await;
    // A view whose project has no such recording: the open project, as before.
    let wrong = as_recorder(
        &core,
        &next.key,
        "/api/recorder/adopt",
        json!({ "recording": old_view("rec-elsewhere", leaf, &a, now) }),
    )
    .await;
    assert_eq!(wrong.status, 200, "{}", wrong.text());
    assert_eq!(wrong.json()["project"], b.to_string_lossy().as_ref());
    core.post("/api/recordings/rec-elsewhere/stop", json!({}))
        .await;
    assert_eq!(next.command().await["do"], "stop");
    as_recorder(
        &core,
        &next.key,
        "/api/recordings/rec-elsewhere/failed",
        json!({ "code": "Gone", "message": "gone" }),
    )
    .await;
    let ok = as_recorder(
        &core,
        &next.key,
        "/api/recorder/adopt",
        json!({ "recording": old_view("rec-a", leaf, &a, now) }),
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(ok.json()["project"], a.to_string_lossy().as_ref());
    // Stopped while B is open: it waits for A, and lands there when A opens.
    write_recording(&folder, "rec-a", now - 17_000, "stopped", &four());
    let v = stop_and_save(&core, &mut next, "rec-a").await;
    assert_eq!(v["phase"], "done", "{v}");
    assert_eq!(v["result"]["waitingFor"], a.to_string_lossy().as_ref());
    assert!(asset_ids(&core).await.is_empty());
    let o = core.post("/api/project/open", json!({ "dir": a })).await;
    assert_eq!(o.status, 200, "{}", o.text());
    assert_eq!(assets_become(&core, 4).await.len(), 4);
}

// --- the recorder going away --------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_recorder_cancels_a_request_that_is_still_asking() {
    let core = Core::boot().await;
    let (project, _, _) = core.with_project().await;
    let mut rec = FakeRecorder::start(&core).await;
    let started = agent_start(&core).await;
    let id = id_of(&started);
    let folder = project.join(started["recording"]["dir"].as_str().unwrap());
    assert_eq!(rec.command().await["do"], "ask");
    rec.close().await;
    wait_available(&core, false).await;
    let v = view(&core, &id).await;
    assert_eq!(v["phase"], "refused", "{v}");
    assert_eq!(v["reason"], "cancelled");
    gone(&folder).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorder_that_comes_back_within_30_s_keeps_the_recording() {
    let core = Core::boot().await;
    core.with_project().await;
    let clock = manual_clock(&core);
    let mut rec = FakeRecorder::start(&core).await;
    let (id, _, _) = recording_now(&core, &mut rec, start_body(human())).await;
    rec.close().await;
    wait_available(&core, false).await;
    clock.advance(29_999);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let v = view(&core, &id).await;
    assert_eq!(v["phase"], "recording", "{v}");
    // A new recorder (the shell restarted its window) adopts the running recording.
    let next = FakeRecorder::start(&core).await;
    let a = as_recorder(
        &core,
        &next.key,
        "/api/recorder/adopt",
        json!({ "recording": v }),
    )
    .await;
    assert_eq!(a.status, 200, "{}", a.text());
    clock.advance(60_000);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(view(&core, &id).await["phase"], "recording");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorder_gone_for_30_s_fails_the_recording_and_recovery_offers_it() {
    let core = Core::boot().await;
    let (project, _, _) = core.with_project().await;
    let clock = manual_clock(&core);
    let mut rec = FakeRecorder::start(&core).await;
    let mut events = core.events().await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    write_recording(
        &project.join(&dir),
        &id,
        started_at,
        "recording",
        &[(SourceKind::Mic, 5.0, b"some bytes")],
    );
    rec.close().await;
    wait_available(&core, false).await;
    // Still live while it may come back: no new recording.
    let c = core.post("/api/recordings", start_body(human())).await;
    assert_eq!(code(&c), "RecordingBusy", "{}", c.text());
    clock.advance(30_000);
    let e = events
        .wait_for(|e| e["type"] == "recording" && e["recording"]["phase"] == "failed")
        .await;
    assert_eq!(e["recording"]["error"]["code"], "RecorderGone");
    assert_eq!(
        e["recording"]["error"]["message"],
        "The recording window closed. What was recorded is kept; OVS offers it when the project opens."
    );
    let list = recovery_recordings(&core).await;
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["dir"], dir.as_str());
    assert_eq!(list[0]["sources"], json!(["mic"]));
    assert_eq!(list[0]["bytes"], 10);
    assert_eq!(list[0]["startedAt"], started_at);
    // An ended recording is not adopted again.
    let next = FakeRecorder::start(&core).await;
    let again = as_recorder(
        &core,
        &next.key,
        "/api/recorder/adopt",
        json!({ "recording": e["recording"].clone() }),
    )
    .await;
    // (A failed view is not `recording|paused`: give it the running phase it had.)
    assert_eq!(again.status, 400, "{}", again.text());
    let mut running = e["recording"].clone();
    running["phase"] = json!("recording");
    let again = as_recorder(
        &core,
        &next.key,
        "/api/recorder/adopt",
        json!({ "recording": running }),
    )
    .await;
    assert_eq!(again.status, 409, "{}", again.text());
    assert_eq!(view(&core, &id).await["phase"], "failed");
    next.close().await;
    wait_available(&core, false).await;
    // Not live: another project may open.
    let other = core.tmp.path().join("다른 프로젝트");
    let c = core
        .post("/api/project/create", json!({ "dir": other, "name": "x" }))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
}

// --- recovery -----------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn recovery_lists_and_places_an_interrupted_recording() {
    let core = Core::boot().await;
    let (project, seq, _) = rec_project(&core).await;
    let leaf = "2026-12-09_10-00-00";
    let folder = project.join("media/recordings").join(leaf);
    let started_at = 1_796_778_000_000; // 10:00 at +09:00
    write_recording(&folder, "rec-crashed", started_at, "recording", &four());
    let list = recovery_recordings(&core).await;
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["id"], leaf);
    assert_eq!(list[0]["dir"], format!("media/recordings/{leaf}"));
    assert_eq!(list[0]["startedAt"], started_at);
    assert_eq!(
        list[0]["sources"],
        json!(["screen", "systemSound", "webcam", "mic"])
    );
    let p = core
        .post(&format!("/api/recovery/recordings/{leaf}/place"), json!({}))
        .await;
    assert_eq!(p.status, 200, "{}", p.text());
    let r = p.json();
    assert_eq!(r["clips"].as_array().unwrap().len(), 4, "{r}");
    assert_eq!(r["skipped"], json!([]));
    assert_eq!(
        track_names(&core, &seq).await,
        ["V1", "Screen", "Webcam", "A1", "CC", "Screen sound", "Mic"]
    );
    assert_eq!(manifest_state(&folder), "done");
    let h = core.get("/api/history?summary=1").await.json();
    let run = h["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["description"] == "Recording 10:00")
        .unwrap_or_else(|| panic!("{h}"))
        .clone();
    assert_eq!(run["actor"]["kind"], "human");
    assert!(!run["endedAt"].is_null());
    // Placed: no longer offered, and placing it again is not found.
    assert!(recovery_recordings(&core).await.is_empty());
    let again = core
        .post(&format!("/api/recovery/recordings/{leaf}/place"), json!({}))
        .await;
    assert_eq!(again.status, 404, "{}", again.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_delete_removes_only_that_folder() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let recs = project.join("media/recordings");
    let mic = [(SourceKind::Mic, 0.0, &b"abc"[..])];
    write_recording(&recs.join("a"), "a", 100, "stopped", &mic);
    write_recording(&recs.join("b"), "b", 200, "recording", &mic);
    write_recording(&recs.join("c"), "c", 300, "done", &mic);
    std::fs::create_dir_all(recs.join("d")).unwrap();
    std::fs::write(project.join("media/keep.txt"), "x").unwrap();
    let ids: Vec<Value> = recovery_recordings(&core)
        .await
        .iter()
        .map(|r| r["id"].clone())
        .collect();
    assert_eq!(ids, [json!("b"), json!("a")]);
    let d = core
        .post("/api/recovery/recordings/a/delete", json!({}))
        .await;
    assert_eq!(d.status, 200, "{}", d.text());
    assert!(!recs.join("a").exists());
    for keep in ["b", "c", "d"] {
        assert!(recs.join(keep).is_dir(), "{keep}");
    }
    assert!(project.join("media/keep.txt").is_file());
    // Finished, without a manifest, unknown or not a single folder name: not found.
    for id in ["c", "d", "a", "nope", "%2E%2E", "a%5Cb"] {
        let r = core
            .post(&format!("/api/recovery/recordings/{id}/delete"), json!({}))
            .await;
        assert_eq!(r.status, 404, "{id}: {}", r.text());
    }
    assert!(recs.join("c").is_dir() && recs.join("d").is_dir());
    let ids: Vec<Value> = recovery_recordings(&core)
        .await
        .iter()
        .map(|r| r["id"].clone())
        .collect();
    assert_eq!(ids, [json!("b")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_live_recording_is_not_offered_for_recovery() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    write_recording(
        &project.join(&dir),
        &id,
        started_at,
        "recording",
        &[(SourceKind::Mic, 0.0, b"abc")],
    );
    assert!(recovery_recordings(&core).await.is_empty());
    let leaf = dir.rsplit('/').next().unwrap();
    for act in ["place", "delete"] {
        let r = core
            .post(&format!("/api/recovery/recordings/{leaf}/{act}"), json!({}))
            .await;
        assert_eq!(r.status, 404, "{act}: {}", r.text());
    }
    assert!(project.join(&dir).join("mic.rec.webm").is_file());
}

// --- review round 1 -----------------------------------------------------------------------------------------

/// The folder is removed (off the hub's lock, so a moment after the change).
async fn gone(folder: &Path) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while folder.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "still there: {}",
            folder.display()
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

type Gate = Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>>;

/// A hook that says when saving has remuxed (`reached`) and waits for `go`.
fn pause_after_remux(core: &Core) -> (tokio::sync::oneshot::Receiver<()>, Gate) {
    let (reached_tx, reached) = tokio::sync::oneshot::channel();
    let (go_tx, go_rx) = tokio::sync::oneshot::channel::<()>();
    let reached_tx = Arc::new(std::sync::Mutex::new(Some(reached_tx)));
    let go_rx = Arc::new(std::sync::Mutex::new(Some(go_rx)));
    core.handle()
        .recording()
        .set_after_remux(Some(Arc::new(move || {
            let r = reached_tx.lock().unwrap().take();
            let g = go_rx.lock().unwrap().take();
            Box::pin(async move {
                if let Some(r) = r {
                    let _ = r.send(());
                }
                if let Some(g) = g {
                    let _ = g.await;
                }
            })
        })));
    let go: Gate = Arc::new(std::sync::Mutex::new(Some(go_tx)));
    (reached, go)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_switched_during_the_remux_fails_and_imports_nothing() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let leaf = "2026-12-09_11-00-00";
    let folder = project.join("media/recordings").join(leaf);
    write_recording(
        &folder,
        "rec-crashed",
        1_796_781_600_000,
        "stopped",
        &four(),
    );
    let (reached, go) = pause_after_remux(&core);
    let (port, bearer) = (core.port, format!("Bearer {}", core.token));
    let path = format!("/api/recovery/recordings/{leaf}/place");
    let placing = tokio::spawn(async move {
        http(
            port,
            "POST",
            &path,
            &[("authorization", &bearer)],
            Some(b"{}"),
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(30), reached)
        .await
        .expect("saving never reached the step after the remux")
        .unwrap();
    // While it is being placed the routes refuse another project...
    let other = core.tmp.path().join("다른 프로젝트");
    let c = core
        .post("/api/project/create", json!({ "dir": other, "name": "x" }))
        .await;
    assert_eq!(c.status, 409, "{}", c.text());
    assert_eq!(code(&c), "RecordingRunning");
    assert_eq!(
        c.json()["error"]["message"],
        "A recording is being saved. Wait for it to finish."
    );
    // ...but if one became open anyway (the service does not refuse), nothing goes into it.
    core.handle()
        .service()
        .create(&other, "Other", Default::default())
        .await
        .unwrap();
    go.lock().unwrap().take().unwrap().send(()).unwrap();
    let r = placing.await.unwrap();
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(code(&r), "ProjectChanged");
    assert!(asset_ids(&core).await.is_empty());
    let h = core.get("/api/history?summary=1").await.json();
    assert_eq!(h["runs"], json!([]), "{h}");
    // The remuxed files stay in their project; recovery there places them.
    core.handle().recording().set_after_remux(None);
    assert_eq!(manifest_state(&folder), "stopped");
    assert!(folder.join("screen.webm").is_file());
    let o = core
        .post("/api/project/open", json!({ "dir": project }))
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    assert_eq!(recovery_recordings(&core).await.len(), 1);
    let p = core
        .post(&format!("/api/recovery/recordings/{leaf}/place"), json!({}))
        .await;
    assert_eq!(p.status, 200, "{}", p.text());
    assert_eq!(p.json()["clips"].as_array().unwrap().len(), 4);
    assert_eq!(manifest_state(&folder), "done");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_project_switch_while_a_recording_folder_is_claimed() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let claim = core
        .handle()
        .recording()
        .claim(project.join("media/recordings/x"))
        .unwrap();
    let other = core.tmp.path().join("다른 프로젝트");
    let c = core
        .post("/api/project/create", json!({ "dir": other, "name": "x" }))
        .await;
    assert_eq!(c.status, 409, "{}", c.text());
    assert_eq!(code(&c), "RecordingRunning");
    let o = core
        .post("/api/project/open", json!({ "dir": project }))
        .await;
    assert_eq!(code(&o), "RecordingRunning");
    let x = core.post("/api/project/close", json!({})).await;
    assert_eq!(code(&x), "RecordingRunning");
    drop(claim);
    let c = core
        .post("/api/project/create", json!({ "dir": other, "name": "x" }))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panic_while_saving_fails_the_recording() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    write_recording(&project.join(&dir), &id, started_at, "stopped", &four());
    core.handle().recording().set_after_remux(Some(Arc::new(
        || -> ovs_core::process::BoxFuture<'static, ()> { panic!("a bug while saving") },
    )));
    stop_and_save(&core, &mut rec, &id).await;
    let v = settled(&core, &id).await;
    assert_eq!(v["phase"], "failed", "{v}");
    assert_eq!(v["error"]["code"], "Internal", "{v}");
    // Not stuck: no longer live, and its folder is offered for recovery (the claim is gone).
    core.handle().recording().set_after_remux(None);
    assert!(core.handle().recording().active().is_none());
    let list = recovery_recordings(&core).await;
    assert_eq!(list.len(), 1, "{list:?}");
}

/// `{id, dir}` of a folder a recorder says it is capturing.
fn claim(id: &str, leaf: &str) -> Value {
    json!({ "id": id, "dir": format!("media/recordings/{leaf}") })
}

async fn recovery_ids(core: &Core) -> Vec<Value> {
    recovery_recordings(core)
        .await
        .iter()
        .map(|r| r["id"].clone())
        .collect()
}

/// Final review 2026-12-09: the desktop app's recorder registers at boot and stays connected, so hiding every
/// `recording` folder while a recorder was there hid a recording cut off by an app or PC crash for good.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_connected_recorder_does_not_hide_an_interrupted_recording() {
    let core = Core::boot().await;
    let (project, seq, _) = rec_project(&core).await;
    let recs = project.join("media/recordings");
    write_recording(&recs.join("capturing"), "c", 200, "recording", &four());
    write_recording(
        &recs.join("stopped"),
        "s",
        100,
        "stopped",
        &[(SourceKind::Mic, 0.0, audio())],
    );
    let rec = FakeRecorder::start(&core).await;
    assert_eq!(
        recovery_ids(&core).await,
        [json!("capturing"), json!("stopped")]
    );
    let p = core
        .post("/api/recovery/recordings/capturing/place", json!({}))
        .await;
    assert_eq!(p.status, 200, "{}", p.text());
    assert_eq!(p.json()["clips"].as_array().unwrap().len(), 4);
    assert_eq!(items(&core, &seq).await.len(), 4);
    let d = core
        .post("/api/recovery/recordings/stopped/delete", json!({}))
        .await;
    assert_eq!(d.status, 200, "{}", d.text());
    assert!(recovery_recordings(&core).await.is_empty());
    rec.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorder_claiming_a_folder_hides_only_that_one() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let recs = project.join("media/recordings");
    let mic = [(SourceKind::Mic, 0.0, &b"abc"[..])];
    write_recording(&recs.join("capturing"), "c", 300, "recording", &mic);
    write_recording(&recs.join("other"), "o", 200, "recording", &mic);
    write_recording(&recs.join("stopped"), "s", 100, "stopped", &mic);
    let mut rec = FakeRecorder::start_live(&core, claim("c", "capturing")).await;
    assert_eq!(
        recovery_ids(&core).await,
        [json!("other"), json!("stopped")]
    );
    for act in ["place", "delete"] {
        let r = core
            .post(
                &format!("/api/recovery/recordings/capturing/{act}"),
                json!({}),
            )
            .await;
        assert_eq!(r.status, 409, "{act}: {}", r.text());
        assert_eq!(code(&r), "RecordingBusy");
    }
    assert!(recs.join("capturing").is_dir());
    // The id and the folder must both match: a claim of another id for that folder hides nothing.
    rec.live(claim("not-c", "capturing")).await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while recovery_ids(&core).await.len() != 3 {
        assert!(tokio::time::Instant::now() < deadline, "never offered");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // Claimed again, then it says it captures nothing: offered.
    rec.live(claim("c", "capturing")).await;
    while recovery_ids(&core).await.len() != 2 {
        assert!(tokio::time::Instant::now() < deadline, "never hidden");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    rec.live(Value::Null).await;
    while recovery_ids(&core).await.len() != 3 {
        assert!(tokio::time::Instant::now() < deadline, "never offered");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    rec.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorder_that_has_not_said_hello_yet_hides_capturing_folders_for_the_lapse() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let clock = manual_clock(&core);
    let recs = project.join("media/recordings");
    let mic = [(SourceKind::Mic, 0.0, &b"abc"[..])];
    write_recording(&recs.join("capturing"), "c", 200, "recording", &mic);
    write_recording(&recs.join("stopped"), "s", 100, "stopped", &mic);
    // Registered (a restarted core: the shell registers, says hello, then adopts): it may be this one's recorder.
    let r = core.post("/api/recorder/register", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(recovery_ids(&core).await, [json!("stopped")]);
    let p = core
        .post("/api/recovery/recordings/capturing/place", json!({}))
        .await;
    assert_eq!(p.status, 409, "{}", p.text());
    assert_eq!(code(&p), "RecordingBusy");
    // No hello within the lapse: the registration is stale.
    clock.advance(ovs_core::recording::LAPSE_MS + 1);
    assert_eq!(
        recovery_ids(&core).await,
        [json!("capturing"), json!("stopped")]
    );
}

/// A recording this core ended is offered even while its recorder still names it (its word comes a moment later).
#[tokio::test(flavor = "multi_thread")]
async fn an_ended_recording_is_offered_even_while_its_recorder_names_it() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let leaf = dir.rsplit('/').next().unwrap().to_string();
    rec.live(claim(&id, &leaf)).await;
    let folder = project.join(&dir);
    write_recording(
        &folder,
        &id,
        started_at,
        "recording",
        &[(SourceKind::Mic, 0.0, audio())],
    );
    let f = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/failed"),
        json!({ "code": "RecorderCrashed", "message": "The recording window stopped." }),
    )
    .await;
    assert_eq!(f.status, 200, "{}", f.text());
    assert_eq!(recovery_ids(&core).await, [json!(leaf.clone())]);
    let p = core
        .post(&format!("/api/recovery/recordings/{leaf}/place"), json!({}))
        .await;
    assert_eq!(p.status, 200, "{}", p.text());
    rec.close().await;
}

/// The shell (and its core) died mid-recording — an app crash, a PC crash, power loss: the manifest still says
/// `recording` and the raw files hold what was captured. The next launch's recorder is idle: OVS offers it.
#[tokio::test(flavor = "multi_thread")]
async fn after_the_app_died_mid_recording_the_next_launch_offers_and_places_it() {
    let mut first = Core::boot().await;
    let (project, seq, _) = rec_project(&first).await;
    let mut rec = FakeRecorder::start(&first).await;
    let (id, dir, started_at) = recording_now(&first, &mut rec, start_body(human())).await;
    rec.live(claim(&id, dir.rsplit('/').next().unwrap())).await;
    write_recording(&project.join(&dir), &id, started_at, "recording", &four());
    drop(rec);
    first.close().await;
    // Rewritten as the shell left it (a crash writes nothing more).
    write_recording(&project.join(&dir), &id, started_at, "recording", &four());
    let next = Core::boot_with(Boot {
        project_dir: Some(project.clone()),
        ..Default::default()
    })
    .await;
    let rec = FakeRecorder::start(&next).await;
    let list = recovery_recordings(&next).await;
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["dir"], dir.as_str());
    let leaf = dir.rsplit('/').next().unwrap();
    let p = next
        .post(&format!("/api/recovery/recordings/{leaf}/place"), json!({}))
        .await;
    assert_eq!(p.status, 200, "{}", p.text());
    assert_eq!(p.json()["clips"].as_array().unwrap().len(), 4);
    assert_eq!(items(&next, &seq).await.len(), 4);
    assert_eq!(manifest_state(&project.join(&dir)), "done");
    rec.close().await;
}

/// Task 12 review: a failure drops an empty folder, but not one a recorder says it is capturing into while its
/// manifest says `recording` (the shell may be about to write its first chunk).
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_keeps_an_empty_folder_the_recorder_is_capturing_into() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    let leaf = dir.rsplit('/').next().unwrap().to_string();
    rec.live(claim(&id, &leaf)).await;
    let folder = project.join(&dir);
    write_recording(
        &folder,
        &id,
        started_at,
        "recording",
        &[(SourceKind::Mic, 0.0, &b""[..])],
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let f = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id}/failed"),
        json!({ "code": "DeviceBusy", "message": "The camera is in use by another app." }),
    )
    .await;
    assert_eq!(f.status, 200, "{}", f.text());
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        folder.join("recording.json").is_file(),
        "{}",
        folder.display()
    );
    // The same with the manifest finished (`stopped`): nothing was recorded, so it goes.
    let (id2, dir2, started_at2) = recording_now(&core, &mut rec, start_body(human())).await;
    let leaf2 = dir2.rsplit('/').next().unwrap().to_string();
    rec.live(claim(&id2, &leaf2)).await;
    let folder2 = project.join(&dir2);
    write_recording(
        &folder2,
        &id2,
        started_at2,
        "stopped",
        &[(SourceKind::Mic, 0.0, &b""[..])],
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let f = as_recorder(
        &core,
        &rec.key,
        &format!("/api/recordings/{id2}/failed"),
        json!({ "code": "RecorderCrashed", "message": "The recording window stopped." }),
    )
    .await;
    assert_eq!(f.status, 200, "{}", f.text());
    gone(&folder2).await;
    rec.close().await;
}

// --- a recorder that never answers ----------------------------------------------------------------------------

/// Final review 2026-12-09: commands to the recorder are fire-and-forget; a lost `start` left the recording counting
/// down for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_countdown_without_started_fails_after_30_s() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let clock = manual_clock(&core);
    let mut rec = FakeRecorder::start(&core).await;
    let r = as_recorder(&core, &rec.key, "/api/recordings", start_body(human())).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = id_of(&r.json());
    let folder = project.join(r.json()["recording"]["dir"].as_str().unwrap());
    assert_eq!(rec.command().await["do"], "start");
    clock.advance(29_999);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(view(&core, &id).await["phase"], "countdown");
    let mut events = core.events().await;
    clock.advance(1);
    let e = events
        .wait_for(|e| e["type"] == "recording" && e["recording"]["phase"] == "failed")
        .await;
    assert_eq!(e["recording"]["error"]["code"], "RecorderLost");
    gone(&folder).await;
    // A countdown that started is not failed.
    let (id2, _, _) = recording_now(&core, &mut rec, start_body(human())).await;
    clock.advance(60_000);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(view(&core, &id2).await["phase"], "recording");
    rec.close().await;
}

/// A lost `stop` (or a page that never finished) left the recording saving for good.
#[tokio::test(flavor = "multi_thread")]
async fn saving_without_saved_fails_after_5_min_and_recovery_offers_it() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let clock = manual_clock(&core);
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    write_recording(
        &project.join(&dir),
        &id,
        started_at,
        "recording",
        &[(SourceKind::Mic, 0.0, audio())],
    );
    let st = core
        .post(&format!("/api/recordings/{id}/stop"), json!({}))
        .await;
    assert_eq!(st.json()["phase"], "saving");
    assert_eq!(rec.command().await["do"], "stop");
    clock.advance(5 * 60_000 - 1);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(view(&core, &id).await["phase"], "saving");
    let mut events = core.events().await;
    clock.advance(1);
    let e = events
        .wait_for(|e| e["type"] == "recording" && e["recording"]["phase"] == "failed")
        .await;
    assert_eq!(e["recording"]["error"]["code"], "RecorderLost");
    assert!(core.handle().recording().active().is_none());
    let list = recovery_recordings(&core).await;
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["dir"], dir.as_str());
    rec.close().await;
}

/// The 5 minutes are for the recorder's `saved`; the core's own saving after it is not cut off.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_save_after_saved_is_not_failed() {
    let core = Core::boot().await;
    let (project, _, _) = rec_project(&core).await;
    let clock = manual_clock(&core);
    let mut rec = FakeRecorder::start(&core).await;
    let (id, dir, started_at) = recording_now(&core, &mut rec, start_body(human())).await;
    write_recording(
        &project.join(&dir),
        &id,
        started_at,
        "stopped",
        &[(SourceKind::Mic, 0.0, audio())],
    );
    let (reached, go) = pause_after_remux(&core);
    stop_and_save(&core, &mut rec, &id).await;
    tokio::time::timeout(std::time::Duration::from_secs(30), reached)
        .await
        .expect("saving never reached the step after the remux")
        .unwrap();
    clock.advance(10 * 60_000);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(view(&core, &id).await["phase"], "saving");
    go.lock().unwrap().take().unwrap().send(()).unwrap();
    assert_eq!(settled(&core, &id).await["phase"], "done");
    core.handle().recording().set_after_remux(None);
    rec.close().await;
}

// --- the sequence a recovered recording goes on ---------------------------------------------------------------

/// The manifest names the sequence the recording was started for (the shell writes it from the view).
fn set_manifest_sequence(folder: &Path, sequence: &str) {
    let mut m = manifest::read(folder).unwrap();
    m.sequence = Some(sequence.into());
    m.timeline = Some(true);
    manifest::write(folder, &m).unwrap();
}

/// Final review 2026-12-09: recovery always placed on the main sequence.
#[tokio::test(flavor = "multi_thread")]
async fn recovery_places_on_the_sequence_asked_else_the_one_recorded_for_else_main() {
    let core = Core::boot().await;
    let (project, main, _) = rec_project(&core).await;
    let a = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "addSequence", "sequence": {
                "id": "q2", "name": "Sub", "tracks": [{ "id": "tq", "kind": "video", "name": "V", "muted": false, "items": [] }],
                "markers": [], "comments": []
            } }] }),
        )
        .await;
    assert_eq!(a.status, 200, "{}", a.text());
    let recs = project.join("media/recordings");
    let mic = [(SourceKind::Mic, 0.0, audio())];
    for (leaf, seq) in [
        ("a", Some("q2")),
        ("b", Some("q2")),
        ("c", Some("gone")),
        ("d", None),
    ] {
        write_recording(&recs.join(leaf), leaf, 100, "stopped", &mic);
        if let Some(seq) = seq {
            set_manifest_sequence(&recs.join(leaf), seq);
        }
    }
    let place = |leaf: &str, body: Value| {
        let path = format!("/api/recovery/recordings/{leaf}/place");
        let core = &core;
        async move { core.post(&path, body).await }
    };
    // Asked for a sequence that is not there: nothing placed.
    let r = place("a", json!({ "sequence": "nope" })).await;
    assert_eq!(r.status, 400, "{}", r.text());
    // The one it was recorded for.
    let r = place("a", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(items(&core, "q2").await.len(), 1);
    assert_eq!(items(&core, &main).await.len(), 0);
    // The request wins.
    let r = place("b", json!({ "sequence": main })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(items(&core, &main).await.len(), 1);
    // Recorded for a sequence since deleted, or an older manifest without one: main.
    for leaf in ["c", "d"] {
        let r = place(leaf, json!({})).await;
        assert_eq!(r.status, 200, "{leaf}: {}", r.text());
    }
    assert_eq!(items(&core, &main).await.len(), 3);
    assert_eq!(items(&core, "q2").await.len(), 1);
}
