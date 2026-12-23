//! The track and timeline tools against a core that holds a real sequence: the project engine applies what they send.
mod copying;
mod cuts;
mod place;
mod replacing;

use std::sync::{Arc, Mutex};

use ovs_project::{Actor, ApplyOpts, FrameSize, Project, Sequence, State, apply_json, parse_json};
use ovs_tools::{CallToolResult, ClientError, Core, CoreError, STALE_TEXT, ToolSession};
use serde_json::{Map, Value, json};

type Hook = Box<dyn FnOnce(&mut State) + Send>;
/// A request: its path and body.
type Sent = (String, Option<Value>);

#[derive(Clone)]
pub(crate) struct World {
    state: Arc<Mutex<State>>,
    /// The ops of each edit an agent made.
    edits: Arc<Mutex<Vec<Value>>>,
    pub(crate) sent: Arc<Mutex<Vec<Sent>>>,
    /// What the user does right before the next edit arrives.
    race: Arc<Mutex<Option<Hook>>>,
}

fn user(state: &mut State, ops: Value) {
    let who: Actor = serde_json::from_value(json!({"kind": "human", "name": "josh"})).unwrap();
    apply_json(state, &who, ops.as_array().unwrap(), ApplyOpts::default())
        .expect("the user's edit");
}

impl World {
    pub(crate) fn new(tracks: Value) -> World {
        let asset = |id: &str, kind: &str, sound: bool| {
            json!({"id": id, "path": format!("media/{id}.mp4"), "kind": kind, "durationFrames": 3000, "srcFps": 30,
                "width": 1920, "height": 1080, "hasAudio": sound, "vfr": false, "proxy": null, "meta": {}})
        };
        let project: Project = parse_json(json!({"schema": 1, "id": "p1", "name": "T", "fps": 30, "width": 1920,
            "height": 1080, "sampleRate": 48000, "mainSequence": "s1", "sequenceIds": ["s1"], "assets": {
                "v": asset("v", "video", true), "mute": asset("mute", "video", false), "snd": asset("snd", "audio", true)},
            "settings": {"loudnessLufs": -14}}))
        .expect("project");
        let marker = |id: &str, at: i64| json!({"id": id, "at": at, "label": id, "kind": "marker"});
        let note = json!({"id": "n1", "at": 100, "region": null, "drawing": null, "itemIds": [], "text": "here",
            "screenshot": null, "author": "josh", "status": "pending", "resolution": null, "createdAt": "2026-12-22T00:00:00.000Z"});
        let seq: Sequence = parse_json(json!({"id": "s1", "name": "Main", "tracks": tracks,
            "markers": [marker("m1", 10), marker("m2", 95)], "comments": [note]}))
        .expect("sequence");
        World {
            state: Arc::new(Mutex::new(State::new(project, vec![seq]))),
            edits: Arc::default(),
            sent: Arc::default(),
            race: Arc::default(),
        }
    }

    pub(crate) fn user(&self, ops: Value) {
        user(&mut self.state.lock().unwrap(), ops);
    }

    pub(crate) fn edits(&self) -> Vec<Value> {
        self.edits.lock().unwrap().clone()
    }

    pub(crate) fn seq(&self) -> Value {
        serde_json::to_value(&self.state.lock().unwrap().sequences["s1"]).unwrap()
    }

    pub(crate) fn settings(&self) -> Value {
        json!(self.state.lock().unwrap().project.settings)
    }

    /// `track: item@start+len …` of every track, in the file's order.
    fn picture(&self) -> Vec<String> {
        let st = self.state.lock().unwrap();
        let tracks = st.sequences["s1"].tracks.iter();
        tracks
            .map(|t| {
                let items = t.items.iter();
                let items: Vec<String> = items
                    .map(|i| format!("{}@{}+{}", i.id(), i.start(), i.end() - i.start()))
                    .collect();
                format!("{}: {}", t.name, items.join(" "))
                    .trim()
                    .to_string()
            })
            .collect()
    }
}

impl Core for World {
    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        self.sent
            .lock()
            .unwrap()
            .push((path.to_string(), body.cloned()));
        let not_found = || {
            ClientError::Core(CoreError {
                status: 404,
                code: "NotFound".into(),
                message: format!("nothing at {path}"),
                item: None,
                link: None,
            })
        };
        let mut st = self.state.lock().unwrap();
        match (method, path.split('?').next().unwrap()) {
            ("GET", "/api/project") => Ok(json!({"project": st.project})),
            ("GET", "/api/sequence/s1") => Ok(json!(st.sequences["s1"])),
            ("GET", p) if p.starts_with("/api/item/") => {
                let id = &p["/api/item/".len()..];
                let tracks = st.sequences["s1"].tracks.iter();
                let item = tracks.flat_map(|t| &t.items).find(|i| i.id() == id);
                item.map(|i| json!({"item": i})).ok_or_else(not_found)
            }
            ("GET", "/api/audio/beats") => Ok(if path.ends_with("item=s") {
                json!({"bpm": 120, "frames": [15, 30]})
            } else {
                json!({"bpm": 0, "frames": []})
            }),
            ("POST", "/api/audio/mix") => {
                Ok(json!({"state": "making", "job": "j1", "target": -14}))
            }
            ("GET", "/api/audio/mix") => {
                Ok(json!({"state": "ready", "lufs": -20.5, "truePeak": -3, "target": -14}))
            }
            ("POST", "/api/noise") if body.unwrap()["oneVoice"] == true => {
                Err(ClientError::Core(CoreError {
                    status: 409,
                    code: "NeedsModel".into(),
                    message: "No installed model can do this job (clean-sound).".into(),
                    item: None,
                    link: None,
                }))
            }
            ("POST", "/api/noise") => {
                Ok(json!({"id": "j1", "kind": "clean-sound", "state": "queued", "log": []}))
            }
            ("POST", "/api/audio/loudness") => {
                Ok(json!({"sequence": "s1", "items": [], "skipped": []}))
            }
            ("POST", "/api/subtitles/import") => Ok(
                json!({"tracks": ["t9"], "lines": 2, "start": 45, "end": 100,
                "encoding": "korean", "sure": false, "first": ["안녕"]}),
            ),
            ("POST", "/api/subtitles/export") => Ok(json!({"path": "C:/x/a.srt", "lines": 3})),
            ("POST", "/api/frames/save") => Ok(
                json!({"asset": "a9", "name": "Film 0m01s15.png", "path": "media/frames/Film 0m01s15.png"}),
            ),
            ("POST", "/api/frames/hold") => Ok(
                json!({"asset": "a9", "item": "i9", "right": "i8", "touched": {"i9": 1}, "rev": 4, "entryId": "e4"}),
            ),
            ("POST", "/api/render") => {
                Ok(json!({"id": "j1", "kind": "render", "state": "queued", "log": []}))
            }
            ("POST", "/api/control/claim") => Ok(json!({})),
            ("POST", "/api/runs") => Ok(json!({"id": "r1"})),
            ("POST", "/api/runs/r1/end") => Ok(json!({"id": "r1", "endedAt": "now"})),
            ("GET", "/api/audio/pauses") => Ok(json!({"tracks": ["tp"], "speaks": true,
                "pauses": if path.contains("min=9&") { json!([]) } else { json!([{"start": 15, "end": 45, "before": "so", "after": "we go"}, {"start": 60, "end": 90}]) },
                "fillers": [{"start": 50, "end": 60, "text": "um", "before": "we go"}], "language": "en", "words": ["um"],
                "sounds": [{"start": 100, "end": 109}], "noUms": if path.contains("clips=") { json!(["aw"]) } else { json!([]) },
                "unheard": if path.contains("clips=") { json!(["av"]) } else { json!([]) }})),
            // Every edge two frames on.
            ("POST", "/api/audio/cut-edges") => {
                let list = body.unwrap()["ranges"].as_array().unwrap();
                let on = |r: &Value, k: &str| r[k].as_i64().unwrap() + 2;
                let list = list
                    .iter()
                    .map(|r| json!({"start": on(r, "start"), "end": on(r, "end")}));
                Ok(json!({"ranges": list.collect::<Vec<_>>()}))
            }
            // Two kept pages: a transition (`kept:ink`) and an effect.
            ("GET", "/api/effects/source") => {
                Ok(json!({"source": if path.contains("ink") { cuts::INK } else { cuts::GLOW }}))
            }
            ("POST", "/api/effects/use") => Ok(json!({"path": "effects/ink.html"})),
            ("POST", "/api/ops") => {
                if let Some(f) = self.race.lock().unwrap().take() {
                    f(&mut st);
                }
                let b = body.unwrap();
                let who: Actor = serde_json::from_value(b["actor"].clone()).unwrap();
                let ops = ovs_project::with_ids(b["ops"].as_array().unwrap());
                // As the core does: only undo gives a new track a place.
                assert!(
                    !ops.iter()
                        .any(|o| o["op"] == "addTrack" && o.get("index").is_some()),
                    "the index field is internal"
                );
                match apply_json(&mut st, &who, &ops, ApplyOpts::default()) {
                    Ok(r) => {
                        self.edits.lock().unwrap().push(b["ops"].clone());
                        Ok(json!({"touched": r.touched, "rev": 7, "entryId": "e1", "ops": ops}))
                    }
                    Err(e) => Err(ClientError::Core(CoreError {
                        status: 409,
                        code: e.code.clone(),
                        message: e.message.clone(),
                        item: e.item.clone(),
                        link: None,
                    })),
                }
            }
            _ => Err(not_found()),
        }
    }

    /// The path asked for, as the bytes.
    async fn bytes(&self, path: &str) -> Result<Vec<u8>, ClientError> {
        Ok(path.as_bytes().to_vec())
    }

    async fn frame(&self, _: Option<&str>, _: i64, _: Option<u32>) -> Result<Vec<u8>, ClientError> {
        Ok(vec![])
    }

    fn control_owner(&self) -> Option<String> {
        Some("external".into())
    }

    fn set_control_owner(&self, _: Option<String>) {}
}

pub(crate) fn clip(id: &str, start: i64, end: i64, more: Value) -> Value {
    let mut c = json!({"id": id, "type": "clip", "version": 1, "asset": "v", "start": start, "in": 0, "out": end - start,
        "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}});
    for (k, v) in more.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

fn cap(id: &str, start: i64, end: i64) -> Value {
    json!({"id": id, "type": "caption", "version": 1, "start": start, "duration": end - start, "text": format!("line {id}"),
        "style": "default"})
}

pub(crate) fn track(id: &str, kind: &str, name: &str, items: Value, more: Value) -> Value {
    let mut t = json!({"id": id, "kind": kind, "name": name, "muted": false, "items": items});
    for (k, v) in more.as_object().unwrap() {
        t[k] = v.clone();
    }
    t
}

/// 30 fps. Picture (V1): a 0-30, b 30-60, c 60-90, b's sound s on Voice (A1); Titles (V2): t 60-75; Music (A2), locked:
/// x 0-120; Captions (C1): k 60-90.
pub(crate) fn cut() -> World {
    let none = || json!({});
    World::new(json!([
        track(
            "tp",
            "video",
            "Picture",
            json!([
                clip("a", 0, 30, none()),
                clip("b", 30, 60, json!({"link": "l1", "audio": false})),
                clip("c", 60, 90, none())
            ]),
            none()
        ),
        track(
            "tv",
            "audio",
            "Voice",
            json!([clip("s", 30, 60, json!({"link": "l1"}))]),
            none()
        ),
        track(
            "tc",
            "caption",
            "Captions",
            json!([cap("k", 60, 90)]),
            none()
        ),
        track(
            "tt",
            "video",
            "Titles",
            json!([clip("t", 60, 75, none())]),
            none()
        ),
        track(
            "tm",
            "audio",
            "Music",
            json!([
                clip("x", 0, 50, json!({"asset": "snd"})),
                clip("y", 50, 120, json!({"asset": "snd"}))
            ]),
            json!({"locked": true})
        ),
    ]))
}

fn args(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn text_of(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) async fn ok(s: &ToolSession, w: &World, tool: &str, a: Value) -> Value {
    let r = s.call(w, tool, args(a)).await;
    let text = text_of(&r);
    assert_ne!(r.is_error, Some(true), "{tool}: {text}");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{tool}: {e}: {text}"))
}

pub(crate) async fn refused(s: &ToolSession, w: &World, tool: &str, a: Value) -> String {
    let before = w.edits().len();
    let r = s.call(w, tool, args(a)).await;
    assert_eq!(r.is_error, Some(true), "{tool}: {}", text_of(&r));
    assert_eq!(w.edits().len(), before, "{tool} changed nothing");
    text_of(&r)
}

pub(crate) fn agent() -> ToolSession {
    ToolSession::new("external")
}

fn has(text: &Value, parts: &[&str]) {
    let text = text.as_str().unwrap_or_else(|| panic!("words, not {text}"));
    for p in parts {
        assert!(text.contains(p), "{p:?} in {text:?}");
    }
}

// Tracks ---------------------------------------------------------------------------------------------------------

/// A misspelt argument is left out, and the answer says so with the names there are.
#[tokio::test]
async fn an_argument_the_tool_does_not_know_is_named() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "delete_item", json!({"item": "a", "ripple": true})).await;
    assert_eq!(r["ignored"], json!(["ripple"]));
    let takes = r["takes"].as_array().unwrap();
    assert!(
        takes.contains(&json!("item")) && !takes.contains(&json!("ripple")),
        "{takes:?}"
    );
    assert!(
        r.get("touched").is_some() || r.get("rev").is_some(),
        "the answer is there too: {r}"
    );
    let r = ok(&s, &w, "delete_item", json!({"item": "b"})).await;
    assert_eq!(r.get("ignored"), None);
    // Beside a picture, and under an error.
    let r = s
        .call(&w, "get_frame", args(json!({"atSec": 1, "width": 640})))
        .await;
    assert!(r.content[0].as_image().is_some());
    has(&json!(text_of(&r)), &["\"ignored\":[\"width\"]", "atSecs"]);
    let said = refused(&s, &w, "get_frame", json!({"at": 1})).await;
    has(
        &json!(said),
        &["atSec (one moment)", "\"ignored\":[\"at\"]"],
    );
}

/// Where nobody speaks, in seconds, with the word that the user decides which go.
#[tokio::test]
async fn find_pauses_lists_them_and_changes_nothing() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "find_pauses", json!({"tracks": ["V1"]})).await;
    assert_eq!(
        r["pauses"][0],
        json!({"startSec": 0.5, "endSec": 1.5, "sec": 1.0, "before": "so", "after": "we go"})
    );
    assert_eq!(
        (&r["totalSec"], &r["tracks"][0]["tag"]),
        (&json!(2.0), &json!("V1"))
    );
    has(
        &r["note"],
        &["on purpose", "user", "cut_range", "words: true"],
    );
    assert!(
        r.get("fillers").is_none() && r.get("unheard").is_none(),
        "{r}"
    );
    let r = ok(&s, &w, "find_pauses", json!({"minSec": 0.3, "startSec": 1})).await;
    has(&r["note"], &["No pause that long"]);
    assert!(w.edits().is_empty());
    let said = refused(&s, &w, "find_pauses", json!({"tracks": ["A9"]})).await;
    assert!(said.contains("A9 not found"), "{said}");
}

/// The ums: the user's list or the caller's words, only while some clips play, and which files nobody listened to.
#[tokio::test]
async fn find_pauses_lists_the_ums_too() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "find_pauses", json!({"fillers": true})).await;
    assert_eq!(
        r["fillers"],
        json!([{"startSec": 1.667, "endSec": 2.0, "sec": 0.333, "text": "um", "before": "we go"}])
    );
    assert_eq!(
        (&r["language"], &r["lookedFor"]),
        (&json!("en"), &json!(["um"]))
    );
    has(&r["fillersNote"], &["user decides", "missed"]);
    assert_eq!(
        r["sounds"],
        json!([{"startSec": 3.333, "endSec": 3.633, "sec": 0.3}])
    );
    let ask = json!({"clips": ["a", "b"], "fillerWords": ["you know", "like"], "language": "en"});
    let r = ok(&s, &w, "find_pauses", ask).await;
    assert_eq!(r["unheard"], json!(["av", "aw"]));
    has(&r["fillersNote"], &["generate", "wordsOf: \"ums\""]);
    let sent = w.sent.lock().unwrap().clone();
    let asked = sent
        .iter()
        .rev()
        .find(|(p, _)| p.starts_with("/api/audio/pauses"));
    has(
        &json!(asked.unwrap().0),
        &[
            "clips=a,b",
            "words=you%20know,like",
            "fillers=1",
            "language=en",
        ],
    );
    assert!(w.edits().is_empty());
}

/// Several moments come on one picture, with their times in words too.
#[tokio::test]
async fn get_frame_puts_several_moments_on_one_sheet() {
    use base64::Engine;
    let (w, s) = (cut(), agent());
    let sheet = async |a: Value| {
        let r = s.call(&w, "get_frame", args(a)).await;
        let img = r.content[0].as_image().expect("a picture");
        assert_eq!(img.mime_type, "image/jpeg");
        let path = base64::engine::general_purpose::STANDARD
            .decode(&img.data)
            .unwrap();
        let said: Value = serde_json::from_str(&text_of(&r)).unwrap();
        (String::from_utf8(path).unwrap(), said["atSecs"].clone())
    };
    let at = |list: &str| format!("/api/frame/sheet?sequence=s1&at={list}");
    assert_eq!(
        sheet(json!({"atSecs": [2, 0.5]})).await,
        (at("60,15"), json!([2.0, 0.5]))
    );
    // Evenly over a part, from its first frame to its last.
    assert_eq!(
        sheet(json!({"startSec": 1, "endSec": 2, "count": 3}))
            .await
            .0,
        at("30,45,59")
    );
    // The whole sequence (120 frames), nine of them.
    assert_eq!(sheet(json!({"count": 2})).await.0, at("0,119"));
    let (path, _) = sheet(json!({"startSec": 0})).await;
    assert_eq!(path.matches(',').count(), 8, "{path}");
    // A part shorter than its count has each frame once.
    let short = json!({"startSec": 0, "endSec": 0.1, "count": 16});
    assert_eq!(sheet(short).await.0, at("0,1,2"));
    for (a, says) in [
        (json!({}), "atSecs (several)"),
        (json!({"atSecs": [1], "count": 3}), "not both"),
        (json!({"atSec": 1, "count": 3}), "one moment"),
        (json!({"atSecs": vec![1; 17]}), "at most 16"),
        (json!({"startSec": 2, "endSec": 1}), "nothing between"),
        (json!({"atSecs": [1], "picked": "a"}), "one moment"),
    ] {
        let said = refused(&s, &w, "get_frame", a).await;
        assert!(said.contains(says), "{said}");
    }
}

/// The end of a run and a render say where the video is black, as a note: nothing fails or waits for it.
#[tokio::test]
async fn the_end_of_a_run_and_a_render_name_the_black_gaps() {
    let (w, s) = (cut(), agent());
    let end = async |w: &World| {
        ok(&s, w, "begin_run", json!({"description": "x"})).await;
        ok(&s, w, "end_run", json!({})).await
    };
    let render = async |w: &World, more: Value| {
        let mut a = json!({"preset": "youtube", "outFile": "C:/x.mp4"});
        a.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        ok(&s, w, "render", a).await
    };
    // The sound goes on for a second after the last picture.
    let tail = json!({"startSec": 3.0, "endSec": 4.0});
    assert_eq!(end(&w).await["black"]["gaps"], json!([tail]));
    ok(&s, &w, "delete_item", json!({"item": "a"})).await;
    let r = end(&w).await;
    assert_eq!(r["id"], "r1");
    let head = json!({"startSec": 0.0, "endSec": 1.0});
    assert_eq!(r["black"]["gaps"], json!([head, tail]));
    has(&r["black"]["note"], &["black", "close_gap"]);
    let r = render(&w, json!({"endSec": 0.5})).await;
    assert_eq!(r["state"], "queued");
    assert_eq!(
        r["black"]["gaps"],
        json!([{"startSec": 0.0, "endSec": 0.5}])
    );
    for quiet in [
        json!({"startSec": 1, "endSec": 2}),
        json!({"format": "wav"}),
        json!({"format": "prores", "alpha": true}),
    ] {
        assert_eq!(render(&w, quiet).await.get("black"), None);
    }
}

/// The tools take seconds, so the timeline says them: of a slowed clip where it really ends, of markers and comments, with
/// the fps for what stays in frames. And without indents, which cost the agent more than the content.
#[tokio::test]
async fn get_timeline_says_seconds_beside_the_frames() {
    let w = cut();
    let s = agent();
    ok(&s, &w, "set_speed", json!({"item": "c", "speed": 2})).await;
    let t = ok(&s, &w, "get_timeline", json!({})).await;
    assert_eq!(t["fps"], json!(30));
    for track in t["tracks"].as_array().unwrap() {
        for it in track["items"].as_array().unwrap() {
            let real: ovs_project::Item = parse_json(it.clone()).unwrap();
            assert_eq!(it["start"], real.start());
            let sec = |f: i64| json!((f as f64 / 30.0 * 1000.0).round() / 1000.0);
            assert_eq!(
                (&it["startSec"], &it["endSec"]),
                (&sec(real.start()), &sec(real.end()))
            );
        }
    }
    assert_eq!(
        (&t["markers"][0]["at"], &t["markers"][0]["atSec"]),
        (&json!(10), &json!(0.333))
    );
    assert_eq!(t["comments"][0]["atSec"], json!(3.333));
    let r = s.call(&w, "get_timeline", Map::new()).await;
    assert!(!format!("{r:?}").contains("\\n"), "{r:?}");
}

#[tokio::test]
async fn get_timeline_gives_the_chapters_for_youtube() {
    let w = cut();
    let t = ok(&agent(), &w, "get_timeline", json!({})).await;
    assert!(t.get("chapters").is_none(), "no chapters, no word of them");
    w.user(json!([{"op": "setMarker", "sequence": "s1", "marker": "m2", "patch": {"kind": "chapter", "label": "Two"}},
        {"op": "setMarker", "sequence": "s1", "marker": "m1", "patch": {"kind": "chapter", "label": "One"}}]));
    // A part was asked for: the chapters are the whole video's all the same.
    for part in [json!({}), json!({"startSec": 0, "endSec": 1})] {
        let t = ok(&agent(), &w, "get_timeline", part).await;
        assert_eq!(
            t["chapters"],
            json!({"text": "00:00 One\n00:03 Two", "problem": "YouTube needs three chapters or more."})
        );
    }
}

#[tokio::test]
async fn get_timeline_gives_each_track_its_tag() {
    let w = cut();
    w.user(json!([{"op": "setTrack", "sequence": "s1", "track": "tt", "patch": {"solo": true, "color": "#ff0000", "group": "Text"}},
        {"op": "setMarker", "sequence": "s1", "marker": "m1", "patch": {"color": "#00ff00"}}]));
    let t = ok(&agent(), &w, "get_timeline", json!({})).await;
    let tags: Vec<(&str, &str)> = t["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["tag"].as_str().unwrap(), t["name"].as_str().unwrap()))
        .collect();
    assert_eq!(
        tags,
        [
            ("V1", "Picture"),
            ("A1", "Voice"),
            ("C1", "Captions"),
            ("V2", "Titles"),
            ("A2", "Music")
        ]
    );
    let titles = &t["tracks"][3];
    let keys: Vec<&str> = titles
        .as_object()
        .unwrap()
        .keys()
        .take(3)
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["id", "tag", "kind"],
        "the tag is read before the items"
    );
    assert_eq!(
        (&titles["solo"], &titles["color"], &titles["group"]),
        (&json!(true), &json!("#ff0000"), &json!("Text"))
    );
    assert_eq!(t["tracks"][4]["locked"], true);
    assert_eq!(t["tracks"][1]["items"][0]["link"], "l1");
    assert_eq!(t["markers"][0]["color"], "#00ff00");
}

#[tokio::test]
async fn a_track_goes_by_its_tag_its_name_or_its_id_and_the_answer_says_which() {
    let (w, s) = (cut(), agent());
    for want in ["V2", "v2", "Titles", "titles", "tt"] {
        let r = ok(&s, &w, "set_track", json!({"track": want, "hidden": true})).await;
        assert_eq!(
            r["track"],
            json!({"id": "tt", "tag": "V2", "name": "Titles"}),
            "{want}"
        );
        assert_eq!(r["rev"], 7);
    }
    let r = ok(
        &s,
        &w,
        "add_clip",
        json!({"asset": "v", "track": "v1", "startSec": 10, "outSec": 1}),
    )
    .await;
    assert_eq!(r["track"]["name"], "Picture");
    let r = ok(
        &s,
        &w,
        "add_scene",
        json!({"src": "a", "track": "V2", "startSec": 10, "durationSec": 1}),
    )
    .await;
    assert_eq!(r["track"]["id"], "tt");
    let r = ok(
        &s,
        &w,
        "move_item",
        json!({"item": "a", "startSec": 20, "track": "V2"}),
    )
    .await;
    assert_eq!(r["track"]["tag"], "V2");
    let r = ok(&s, &w, "level_audio", json!({"track": "A1"})).await;
    assert_eq!(r["track"]["name"], "Voice");
    let sent = w.sent.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        sent,
        ("/api/audio/loudness".into(), Some(json!({"track": "tv"})))
    );
    let t = refused(&s, &w, "set_track", json!({"track": "V9", "hidden": true})).await;
    for part in [
        "V9 not found",
        "V2 Titles (video, id tt)",
        "A2 Music (audio, locked, id tm)",
        "add_track",
    ] {
        assert!(t.contains(part), "{part} in {t}");
    }
}

#[tokio::test]
async fn a_tag_wins_over_a_name() {
    let w = World::new(json!([
        track("t1", "video", "V2", json!([]), json!({})),
        track("t2", "video", "V1", json!([]), json!({})),
        track("t3", "audio", "Take", json!([]), json!({})),
        track("t4", "audio", "Take", json!([]), json!({})),
    ]));
    let r = ok(
        &agent(),
        &w,
        "set_track",
        json!({"track": "V1", "hidden": true}),
    )
    .await;
    assert_eq!(r["track"], json!({"id": "t1", "tag": "V1", "name": "V2"}));
    // Two tracks of one name: neither is meant.
    refused(
        &agent(),
        &w,
        "set_track",
        json!({"track": "Take", "muted": true}),
    )
    .await;
}

#[tokio::test]
async fn set_track_sets_names_locks_solo_colour_and_group() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "set_track", json!({"track": "A1", "name": "Narration", "solo": true, "color": "#ff8800", "group": "Sound"})).await;
    assert_eq!(
        r["track"],
        json!({"id": "tv", "tag": "A1", "name": "Narration"})
    );
    let t = &w.seq()["tracks"][1];
    assert_eq!(
        (&t["name"], &t["solo"], &t["color"], &t["group"]),
        (
            &json!("Narration"),
            &json!(true),
            &json!("#ff8800"),
            &json!("Sound")
        )
    );
    ok(
        &s,
        &w,
        "set_track",
        json!({"track": "A1", "solo": false, "color": null, "group": null, "locked": true}),
    )
    .await;
    let t = &w.seq()["tracks"][1];
    assert_eq!(
        (t.get("solo"), t.get("color"), t.get("group"), &t["locked"]),
        (None, None, None, &json!(true))
    );
    let t = refused(&s, &w, "set_track", json!({"track": "A1"})).await;
    assert!(t.contains("name") && t.contains("locked"), "{t}");
    refused(
        &s,
        &w,
        "set_track",
        json!({"track": "A1", "hidden": true, "muted": false}),
    )
    .await;
    refused(
        &s,
        &w,
        "set_track",
        json!({"track": "A1", "colour": "#ffffff"}),
    )
    .await;
    let t = refused(&s, &w, "set_track", json!({"track": "A1", "color": "red"})).await;
    assert!(t.contains("#rrggbb"), "{t}");
}

#[tokio::test]
async fn move_track_counts_among_the_tracks_of_its_kind() {
    let (w, s) = (cut(), agent());
    let names = |w: &World| -> Vec<String> {
        let p = w.picture();
        p.iter()
            .map(|l| l.split(':').next().unwrap().to_string())
            .collect()
    };
    let r = ok(
        &s,
        &w,
        "move_track",
        json!({"track": "Titles", "position": 1}),
    )
    .await;
    assert_eq!(
        r["track"],
        json!({"id": "tt", "tag": "V1", "name": "Titles"})
    );
    assert_eq!(
        names(&w),
        ["Titles", "Picture", "Voice", "Captions", "Music"]
    );
    // Past the last: right in front of it, still behind the captions.
    let r = ok(
        &s,
        &w,
        "move_track",
        json!({"track": "Titles", "position": 9}),
    )
    .await;
    assert_eq!(r["track"]["tag"], "V2");
    assert_eq!(
        names(&w),
        ["Picture", "Titles", "Voice", "Captions", "Music"]
    );
    let r = ok(&s, &w, "move_track", json!({"track": "A2", "position": 1})).await;
    assert_eq!(
        r["track"],
        json!({"id": "tm", "tag": "A1", "name": "Music"})
    );
    assert_eq!(
        names(&w),
        ["Picture", "Titles", "Music", "Voice", "Captions"]
    );
    let r = ok(&s, &w, "move_track", json!({"track": "C1", "position": 1})).await;
    assert_eq!(r["track"]["tag"], "C1");
    assert_eq!(names(&w)[4], "Captions");
}

#[tokio::test]
async fn delete_track_asks_before_it_takes_items_along() {
    let (w, s) = (cut(), agent());
    let t = refused(&s, &w, "delete_track", json!({"track": "V2"})).await;
    assert!(
        t.contains("Titles (V2) has 1 item") && t.contains("withItems"),
        "{t}"
    );
    let r = ok(
        &s,
        &w,
        "delete_track",
        json!({"track": "V2", "withItems": true}),
    )
    .await;
    assert_eq!(r["track"]["name"], "Titles");
    let made = ok(&s, &w, "add_track", json!({"kind": "caption"})).await;
    assert_eq!(
        (&made["tag"], &made["name"]),
        (&json!("C2"), &json!("Captions 2"))
    );
    ok(&s, &w, "delete_track", json!({"track": "C2"})).await;
    assert_eq!(w.picture().len(), 4);
    refused(
        &s,
        &w,
        "delete_track",
        json!({"track": "Music", "withItems": true}),
    )
    .await;
}

/// What the user puts on the track, or changes on it, after the agent looked does not go with it.
#[tokio::test]
async fn delete_track_leaves_what_the_agent_has_not_seen() {
    let gone = json!({"track": "Picture", "withItems": true});
    let clip = |id: &str| json!([{"op": "addItem", "sequence": "s1", "track": "tp", "item": clip(id, 500, 530, json!({}))}]);
    // Between this call's look and its edit.
    let (w, s) = (cut(), agent());
    let ops = clip("new");
    *w.race.lock().unwrap() = Some(Box::new(move |st| user(st, ops)));
    assert_eq!(
        refused(&s, &w, "delete_track", gone.clone()).await,
        STALE_TEXT
    );
    // An empty one too.
    let made = ok(
        &s,
        &w,
        "add_track",
        json!({"kind": "video", "name": "Spare"}),
    )
    .await;
    let mut ops = clip("spare");
    ops[0]["track"] = made["id"].clone();
    *w.race.lock().unwrap() = Some(Box::new(move |st| user(st, ops)));
    assert_eq!(
        refused(&s, &w, "delete_track", json!({"track": "Spare"})).await,
        STALE_TEXT
    );

    // Between the agent's last look at the timeline and this call: added, or moved.
    let (w, s) = (cut(), agent());
    ok(&s, &w, "get_timeline", json!({})).await;
    w.user(clip("new"));
    assert_eq!(
        refused(&s, &w, "delete_track", gone.clone()).await,
        STALE_TEXT
    );
    ok(&s, &w, "get_timeline", json!({})).await;
    w.user(json!([{"op": "moveItem", "sequence": "s1", "item": "new", "start": 600}]));
    assert_eq!(
        refused(&s, &w, "delete_track", gone.clone()).await,
        STALE_TEXT
    );
    ok(&s, &w, "get_timeline", json!({})).await;
    ok(&s, &w, "delete_track", gone).await;
}

#[tokio::test]
async fn a_locked_track_says_which_one_and_whose_lock_it_is() {
    let (w, s) = (cut(), agent());
    for (tool, a) in [
        (
            "add_clip",
            json!({"asset": "snd", "track": "A2", "startSec": 20, "outSec": 1}),
        ),
        ("move_item", json!({"item": "x", "startSec": 30})),
        ("delete_item", json!({"item": "x"})),
        ("delete_track", json!({"track": "A2", "withItems": true})),
    ] {
        let t = refused(&s, &w, tool, a).await;
        assert_ne!(t, STALE_TEXT, "{tool}");
        for part in [
            "track Music (tm) is locked",
            "The user locked it",
            "ask them",
        ] {
            assert!(t.contains(part), "{tool}: {part} in {t}");
        }
    }
}

// Tools that choose a track themselves ---------------------------------------------------------------------------

#[tokio::test]
async fn add_caption_goes_on_the_first_caption_track_it_can_use() {
    let none = || json!({});
    let w = World::new(json!([
        track("c1", "caption", "Signs", json!([]), json!({"locked": true})),
        track("c2", "caption", "Old", json!([]), json!({"muted": true})),
        track(
            "c3",
            "caption",
            "Captions",
            json!([cap("k", 60, 90)]),
            none()
        ),
        track("c4", "caption", "Notes", json!([]), none()),
    ]));
    let s = agent();
    let line = |at: f64| json!({"text": "hi", "startSec": at, "durationSec": 1});
    let r = ok(&s, &w, "add_caption", line(0.0)).await;
    assert_eq!(
        r["track"],
        json!({"id": "c3", "tag": "C3", "name": "Captions"})
    );
    // Taken there: the next one that is free, and no new track.
    assert_eq!(
        ok(&s, &w, "add_caption", line(2.5)).await["track"]["name"],
        "Notes"
    );
    // Taken everywhere: which caption is there, not one more track.
    let t = refused(&s, &w, "add_caption", line(2.5)).await;
    for part in [
        "Captions (C3)",
        "caption k (\"line k\") from 2 to 3 s",
        "add_track",
    ] {
        assert!(t.contains(part), "{part} in {t}");
    }
    assert_eq!(w.picture().len(), 4);
}

#[tokio::test]
async fn the_first_line_on_a_caption_track_gives_it_a_look() {
    // A new project's own caption track has none; without one, letters are drawn the way of older projects.
    let line = |track: Option<&str>, at: f64| {
        let mut l = json!({"text": "café", "startSec": at, "durationSec": 1});
        if let Some(t) = track {
            l["track"] = json!(t);
        }
        l
    };
    for named in [None, Some("C1")] {
        let w = World::new(json!([track("c1", "caption", "CC", json!([]), json!({}))]));
        ok(&agent(), &w, "add_caption", line(named, 0.0)).await;
        assert_eq!(w.seq()["tracks"][0]["look"], json!({}), "{named:?}");
    }
    // One that has lines keeps what it has: an older project looks as it did.
    let w = World::new(json!([track(
        "c1",
        "caption",
        "CC",
        json!([cap("k", 60, 90)]),
        json!({})
    )]));
    ok(&agent(), &w, "add_caption", line(None, 0.0)).await;
    assert!(w.seq()["tracks"][0]["look"].is_null());
    let red = json!({"look": {"color": "#ff0000"}});
    let w = World::new(json!([track("c1", "caption", "CC", json!([]), red)]));
    ok(&agent(), &w, "add_caption", line(None, 0.0)).await;
    assert_eq!(w.seq()["tracks"][0]["look"]["color"], "#ff0000");
}

#[tokio::test]
async fn add_caption_makes_a_track_when_there_is_none_to_use() {
    let w = World::new(json!([track(
        "c1",
        "caption",
        "Captions",
        json!([]),
        json!({"locked": true})
    )]));
    let r = ok(
        &agent(),
        &w,
        "add_caption",
        json!({"text": "hi", "startSec": 0, "durationSec": 1}),
    )
    .await;
    assert_eq!(
        (&r["track"]["tag"], &r["track"]["name"]),
        (&json!("C2"), &json!("Captions 2"))
    );
    assert_eq!(w.seq()["tracks"][1]["items"][0]["text"], "hi");
    // As the studio's own: drawn alike in the preview and the export.
    assert_eq!(w.seq()["tracks"][1]["look"], json!({}));
    ok(&agent(), &w, "add_track", json!({"kind": "caption"})).await;
    assert_eq!(w.seq()["tracks"][2]["look"], json!({}));
}

#[tokio::test]
async fn add_blur_passes_over_locked_and_hidden_tracks() {
    let none = || json!({});
    let w = World::new(json!([
        track(
            "t1",
            "video",
            "V1",
            json!([clip("a", 0, 90, none())]),
            none()
        ),
        track("t2", "video", "Logo", json!([]), json!({"locked": true})),
        track("t3", "video", "Old", json!([]), json!({"muted": true})),
        track("t4", "video", "Free", json!([]), none()),
    ]));
    let region = json!({"x": 0, "y": 0, "w": 9, "h": 9});
    let r = ok(
        &agent(),
        &w,
        "add_blur",
        json!({"region": region, "startSec": 0, "durationSec": 1}),
    )
    .await;
    assert_eq!(r["track"], json!({"id": "t4", "tag": "V4", "name": "Free"}));
    let r = ok(
        &agent(),
        &w,
        "add_blur",
        json!({"region": region, "startSec": 0, "durationSec": 1}),
    )
    .await;
    assert_eq!(
        (&r["track"]["tag"], &r["track"]["name"]),
        (&json!("V5"), &json!("Blur"))
    );
}

/// In front of every picture, so an overlay shows and a blur covers what is there; behind the captions, which stay
/// readable.
#[tokio::test]
async fn a_new_video_track_goes_behind_the_captions() {
    let none = || json!({});
    let talk = || {
        World::new(json!([
            track(
                "t1",
                "video",
                "V1",
                json!([clip("a", 0, 90, none())]),
                none()
            ),
            track(
                "t2",
                "video",
                "Webcam",
                json!([clip("b", 0, 90, none())]),
                none()
            ),
            track("t3", "audio", "A1", json!([]), none()),
            track(
                "t4",
                "caption",
                "Captions",
                json!([cap("k", 0, 60)]),
                none()
            ),
        ]))
    };
    let w = talk();
    let r = ok(
        &agent(),
        &w,
        "add_track",
        json!({"kind": "video", "name": "Logo"}),
    )
    .await;
    assert_eq!(r["tag"], "V3");
    ok(&agent(), &w, "add_track", json!({"kind": "audio"})).await;
    let names = |w: &World| -> Vec<String> {
        let rows = w.picture().into_iter();
        rows.map(|r| r.split(':').next().unwrap().to_string())
            .collect()
    };
    assert_eq!(names(&w), ["V1", "Webcam", "Logo", "A1", "Captions", "A2"]);

    let w = talk();
    let region = json!({"x": 0, "y": 0, "w": 9, "h": 9});
    let r = ok(
        &agent(),
        &w,
        "add_blur",
        json!({"region": region, "startSec": 0, "durationSec": 3}),
    )
    .await;
    assert_eq!(
        (&r["track"]["tag"], &r["track"]["name"]),
        (&json!("V3"), &json!("Blur"))
    );
    assert_eq!(names(&w), ["V1", "Webcam", "Blur", "A1", "Captions"]);

    let w = World::new(json!([track("t4", "caption", "C", json!([]), none())]));
    ok(&agent(), &w, "add_track", json!({"kind": "video"})).await;
    assert_eq!(names(&w), ["V1", "C"], "the first picture too");
}

// Ripple ---------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn ripple_delete_closes_the_gap_and_says_what_moved_and_what_did_not() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "ripple_delete", json!({"items": ["b"]})).await;
    assert_eq!(
        r["deleted"],
        json!(["b", "s"]),
        "its detached sound goes with it"
    );
    assert_eq!(r["closedSec"], 1.0);
    assert_eq!(r["moved"], json!({"items": 3, "markers": 1, "comments": 1}));
    assert!(r.get("stopped").is_none(), "{r}");
    has(&r["note"], &["Music (A2)", "locked", "no longer lines up"]);
    assert_eq!((&r["rev"], &r["entryId"]), (&json!(7), &json!("e1")));
    assert_eq!(
        w.picture(),
        [
            "Picture: a@0+30 c@30+30",
            "Voice:",
            "Captions: k@30+30",
            "Titles: t@30+15",
            "Music: x@0+50 y@50+70"
        ]
    );
    assert_eq!(
        (&w.seq()["markers"][1]["at"], &w.seq()["comments"][0]["at"]),
        (&json!(65), &json!(70))
    );
    assert_eq!(w.edits().len(), 1, "one edit, one undo");
}

#[tokio::test]
async fn ripple_delete_of_one_half_of_a_pair() {
    let w = cut();
    let r = ok(
        &agent(),
        &w,
        "ripple_delete",
        json!({"items": ["b"], "linked": false}),
    )
    .await;
    assert_eq!(r["deleted"], json!(["b"]));
    assert_eq!(w.picture()[1], "Voice: s@30+30");
}

#[tokio::test]
async fn ripple_delete_says_what_is_in_the_way_and_how_much_stays_open() {
    let none = || json!({});
    let w = World::new(json!([
        track(
            "t1",
            "video",
            "V1",
            json!([
                clip("a", 0, 30, none()),
                clip("b", 30, 90, none()),
                clip("c", 90, 120, none())
            ]),
            none()
        ),
        track(
            "t2",
            "video",
            "Titles",
            json!([clip("t", 0, 75, none()), clip("u", 90, 100, none())]),
            none()
        ),
    ]));
    let r = ok(&agent(), &w, "ripple_delete", json!({"items": ["b"]})).await;
    assert_eq!(r["closedSec"], 0.5);
    has(
        &r["stopped"],
        &[
            "1.5 s of a gap stayed open",
            "t on Titles (V2) runs on until 2.5 s",
        ],
    );
    assert_eq!(
        w.picture(),
        ["V1: a@0+30 c@75+30", "Titles: t@0+75 u@75+10"]
    );
}

#[tokio::test]
async fn a_ripple_names_all_that_holds_it_up_and_what_belongs_to_the_cut_apart() {
    let none = || json!({});
    let sound = |id: &str, start: i64, end: i64, more: Value| {
        let mut c = clip(id, start, end, more);
        c["asset"] = json!("snd");
        c
    };
    let w = World::new(json!([
        track(
            "t1",
            "video",
            "V1",
            json!([
                clip("a", 0, 30, none()),
                clip("b", 30, 90, json!({"link": "l1"})),
                clip("c", 90, 120, none())
            ]),
            none()
        ),
        track(
            "t2",
            "audio",
            "Voice",
            json!([
                sound("s", 30, 90, json!({"link": "l1"})),
                sound("n", 90, 120, none())
            ]),
            none()
        ),
        track(
            "t3",
            "audio",
            "Rain",
            json!([sound("r", 0, 75, none()), sound("q", 90, 100, none())]),
            none()
        ),
        track(
            "t4",
            "audio",
            "Music",
            json!([sound("m", 0, 60, none()), sound("o", 90, 100, none())]),
            none()
        ),
    ]));
    let r = ok(
        &agent(),
        &w,
        "ripple_delete",
        json!({"items": ["b"], "linked": false}),
    )
    .await;
    assert_eq!(r["closedSec"], 0.0);
    has(
        &r["stopped"],
        &[
            "2 s of a gap stayed open",
            "r on Rain (A2) runs on until 2.5 s, m on Music (A3) runs on until 2 s, s on Voice (A1) runs on until 3 s",
            "Linked to what you cut, so cut the same out of it: s on Voice (A1)",
            "ripple: false (Rain (A2), Music (A3))",
        ],
    );
}

/// The sound of b begins before its picture (a J cut): both stay together, and the black that is left is told.
#[tokio::test]
async fn a_ripple_keeps_a_j_cut_together_and_says_what_stays_open() {
    let world = || {
        World::new(json!([
            track(
                "t1",
                "video",
                "V1",
                json!([
                    clip("a", 0, 60, json!({"link": "la"})),
                    clip("b", 60, 120, json!({"link": "lb"}))
                ]),
                json!({})
            ),
            track(
                "t2",
                "audio",
                "Voice",
                json!([
                    clip("as", 0, 45, json!({"link": "la"})),
                    clip("bs", 45, 120, json!({"link": "lb"}))
                ]),
                json!({})
            ),
        ]))
    };
    let w = world();
    let r = ok(&agent(), &w, "ripple_delete", json!({"items": ["a"]})).await;
    assert_eq!(w.picture(), ["V1: b@15+60", "Voice: bs@0+75"]);
    has(
        &r["stopped"],
        &[
            "0.5 s of a gap stayed open: bs on Voice (A1), which moves with what follows, is at the start of the video already",
            "then close_gap",
        ],
    );
    let w = world();
    let a = json!({"atSec": 2, "durationSec": 1});
    let r = ok(&agent(), &w, "insert_gap", a).await;
    assert_eq!(
        w.picture(),
        ["V1: a@0+60 b@90+60", "Voice: as@0+45 bs@75+75"]
    );
    assert!(r.get("stopped").is_none(), "{r}");
}

#[tokio::test]
async fn a_ripple_cuts_captions_and_says_which() {
    let none = || json!({});
    let world = || {
        World::new(json!([
            track(
                "t1",
                "video",
                "V1",
                json!([clip("a", 0, 30, none()), clip("c", 90, 120, none())]),
                none()
            ),
            track(
                "t2",
                "video",
                "V2",
                json!([clip("b", 30, 90, none())]),
                none()
            ),
            track(
                "t3",
                "caption",
                "Captions",
                json!([
                    cap("j", 10, 45),
                    cap("k", 45, 70),
                    cap("l", 70, 100),
                    cap("m", 100, 110)
                ]),
                none()
            ),
        ]))
    };
    let w = world();
    let r = ok(&agent(), &w, "ripple_delete", json!({"items": ["b"]})).await;
    assert_eq!(r["deleted"], json!(["b"]));
    assert_eq!(
        r["captions"],
        json!({"shortened": ["l", "j"], "removed": ["k"]})
    );
    assert!(r.get("stopped").is_none(), "{r}");
    assert_eq!(w.picture()[2], "Captions: j@10+20 l@30+10 m@40+10");
    assert_eq!(w.edits().len(), 1, "one edit, one undo");
    let w = world();
    ok(&agent(), &w, "delete_item", json!({"item": "b"})).await;
    let r = ok(
        &agent(),
        &w,
        "close_gap",
        json!({"track": "V1", "atSec": 2}),
    )
    .await;
    assert_eq!(
        r["captions"],
        json!({"shortened": ["l", "j"], "removed": ["k"]})
    );
}

#[tokio::test]
async fn ripple_delete_leaves_locked_items_and_says_so() {
    let w = cut();
    let r = ok(&agent(), &w, "ripple_delete", json!({"items": ["x", "c"]})).await;
    assert_eq!(r["deleted"], json!(["c"]));
    has(
        &r["stopped"],
        &[
            "Not deleted: x on Music (A2)",
            "ask them before you unlock it",
        ],
    );
    let t = refused(&agent(), &w, "ripple_delete", json!({"items": ["x"]})).await;
    assert!(t.contains("nothing was deleted: x on Music (A2)"), "{t}");
    let t = refused(
        &agent(),
        &w,
        "ripple_delete",
        json!({"items": ["ghost", "a"]}),
    )
    .await;
    assert!(t.starts_with("NotFound: no item ghost "), "{t}");
    refused(&agent(), &w, "ripple_delete", json!({"items": []})).await;
}

#[tokio::test]
async fn a_named_item_the_user_changed_is_not_deleted_unseen() {
    let (w, s) = (cut(), agent());
    ok(&s, &w, "get_timeline", json!({})).await;
    // Its linked sound counts as named: it would go too.
    w.user(json!([{"op": "setItem", "sequence": "s1", "item": "s", "patch": {"volumeDb": -6}}]));
    let t = refused(&s, &w, "ripple_delete", json!({"items": ["b"]})).await;
    assert!(
        t.contains("The user changed s ") && t.contains("get_timeline"),
        "{t}"
    );
    ok(&s, &w, "get_timeline", json!({})).await;
    ok(&s, &w, "ripple_delete", json!({"items": ["b"]})).await;
}

#[tokio::test]
async fn a_ripple_moves_what_the_user_changed_but_does_not_count_it_as_seen() {
    let (w, s) = (cut(), agent());
    ok(&s, &w, "get_timeline", json!({})).await;
    w.user(json!([{"op": "setItem", "sequence": "s1", "item": "c", "patch": {"volumeDb": -6}}]));
    ok(&s, &w, "ripple_delete", json!({"items": ["b"]})).await;
    assert_eq!(
        refused(&s, &w, "set_volume", json!({"item": "c", "db": 0})).await,
        STALE_TEXT
    );
    // What it moved and knew is known as moved: no second look.
    ok(&s, &w, "move_item", json!({"item": "t", "startSec": 9})).await;
}

#[tokio::test]
async fn a_ripple_is_planned_again_when_the_user_moves_something_meanwhile() {
    let (w, s) = (cut(), agent());
    ok(&s, &w, "get_timeline", json!({})).await;
    *w.race.lock().unwrap() = Some(Box::new(|st| {
        user(
            st,
            json!([{"op": "moveItem", "sequence": "s1", "item": "t", "start": 66}]),
        );
    }));
    ok(&s, &w, "ripple_delete", json!({"items": ["b"]})).await;
    assert_eq!(w.picture()[3], "Titles: t@36+15");
    // The named one, though, is not deleted when the user has just changed it.
    let (w, s) = (cut(), agent());
    ok(&s, &w, "get_timeline", json!({})).await;
    *w.race.lock().unwrap() = Some(Box::new(|st| {
        user(
            st,
            json!([{"op": "setItem", "sequence": "s1", "item": "b", "patch": {"volumeDb": -3}}]),
        );
    }));
    let t = refused(&s, &w, "ripple_delete", json!({"items": ["b"]})).await;
    assert!(t.contains("The user changed b "), "{t}");
}

/// V1: a 0-30, b 60-90. Titles: t 30-45 and u 60-75. Sound, locked: s 90-120.
fn gappy() -> World {
    let none = || json!({});
    World::new(json!([
        track(
            "t1",
            "video",
            "V1",
            json!([clip("a", 0, 30, none()), clip("b", 60, 90, none())]),
            none()
        ),
        track(
            "t2",
            "video",
            "Titles",
            json!([clip("t", 30, 45, none()), clip("u", 60, 75, none())]),
            none()
        ),
        track(
            "t3",
            "audio",
            "Sound",
            json!([clip("s", 90, 120, json!({"asset": "snd"}))]),
            json!({"locked": true})
        ),
    ]))
}

#[tokio::test]
async fn close_gap_moves_what_follows_up_as_far_as_there_is_room() {
    let w = gappy();
    let r = ok(
        &agent(),
        &w,
        "close_gap",
        json!({"track": "V2", "atSec": 1.6}),
    )
    .await;
    assert_eq!(
        r["track"],
        json!({"id": "t2", "tag": "V2", "name": "Titles"})
    );
    assert_eq!(r["closedSec"], 0.5);
    assert_eq!(r["moved"], json!({"items": 2, "markers": 1, "comments": 1}));
    assert!(r.get("stopped").is_none(), "{r}");
    has(&r["note"], &["Sound (A1)", "no longer lines up"]);
    assert_eq!(
        w.picture(),
        [
            "V1: a@0+30 b@45+30",
            "Titles: t@30+15 u@45+15",
            "Sound: s@90+30"
        ]
    );
    assert_eq!(w.edits().len(), 1, "one edit, one undo");

    let w = gappy();
    let r = ok(
        &agent(),
        &w,
        "close_gap",
        json!({"track": "V1", "atSec": 1}),
    )
    .await;
    assert_eq!(r["closedSec"], 0.5);
    has(
        &r["stopped"],
        &[
            "0.5 s of a gap stayed open",
            "t on Titles (V2) runs on until 1.5 s",
        ],
    );
}

/// "Follow cuts" off (`ripple` false): set and read, and what each ripple says about such a track.
#[tokio::test]
async fn a_track_that_does_not_follow_cuts_holds_nothing_up() {
    let (w, s) = (gappy(), agent());
    let close = || json!({"track": "V1", "atSec": 1.6});
    let r = ok(&s, &w, "close_gap", close()).await;
    has(&r["stopped"], &["t on Titles (V2)", "ripple: false"]);

    let (w, s) = (gappy(), agent());
    let r = ok(
        &s,
        &w,
        "set_track",
        json!({"track": "Titles", "ripple": false}),
    )
    .await;
    assert_eq!(r["track"]["tag"], "V2");
    let t = ok(&s, &w, "get_timeline", json!({})).await;
    assert_eq!(t["tracks"][1]["ripple"], false);
    assert_eq!(t["tracks"][0].get("ripple"), None);
    let r = ok(&s, &w, "close_gap", close()).await;
    assert_eq!(r["closedSec"], 1.0);
    assert!(r.get("stopped").is_none(), "{r}");
    assert_eq!(
        w.picture()[..2],
        ["V1: a@0+30 b@30+30", "Titles: t@30+15 u@60+15"]
    );
    // Something running through there on purpose is no news.
    let r = ok(
        &s,
        &w,
        "insert_gap",
        json!({"atSec": 1.2, "durationSec": 1}),
    )
    .await;
    has(&r["note"], &["b on V1"]);
    assert!(!r["note"].as_str().unwrap().contains("Titles"), "{r}");

    ok(&s, &w, "set_track", json!({"track": "V2", "ripple": true})).await;
    assert_eq!(w.seq()["tracks"][1].get("ripple"), None);
    refused(&s, &w, "set_track", json!({"track": "V2", "ripple": null})).await;
    // Locked and not following: it stayed because it should.
    w.user(
        json!([{"op": "setTrack", "sequence": "s1", "track": "t3", "patch": {"ripple": false}}]),
    );
    let r = ok(&s, &w, "insert_gap", json!({"atSec": 0, "durationSec": 1})).await;
    assert!(r.get("note").is_none(), "{r}");
}

#[tokio::test]
async fn a_ripple_says_which_linked_clip_had_no_room_to_go_along() {
    let sound = |id: &str, start: i64, end: i64, more: Value| {
        let mut c = clip(id, start, end, more);
        c["asset"] = json!("snd");
        c
    };
    let world = |first_end: i64| {
        World::new(json!([
            track(
                "t1",
                "video",
                "V1",
                json!([
                    clip("a", 0, 30, json!({})),
                    clip("b", 60, 90, json!({"link": "l1"}))
                ]),
                json!({})
            ),
            track(
                "t2",
                "audio",
                "Voice",
                json!([
                    sound("r", 0, first_end, json!({})),
                    sound("s", 60, 90, json!({"link": "l1"}))
                ]),
                json!({"ripple": false})
            ),
        ]))
    };
    let close = || json!({"track": "V1", "atSec": 1.5});
    let w = world(20);
    let r = ok(&agent(), &w, "close_gap", close()).await;
    assert!(r.get("stopped").is_none(), "{r}");
    assert_eq!(w.picture()[1], "Voice: r@0+20 s@30+30");
    let w = world(45);
    let r = ok(&agent(), &w, "close_gap", close()).await;
    assert_eq!(r["closedSec"], 1.0);
    has(&r["stopped"], &["s on Voice (A1)", "out of step"]);
    assert!(
        !r["stopped"].as_str().unwrap().contains("stayed open"),
        "{r}"
    );
    assert_eq!(w.picture()[1], "Voice: r@0+45 s@60+30");
}

#[tokio::test]
async fn close_gap_says_why_there_is_none_to_close() {
    let w = gappy();
    for (track, at, says) in [
        ("V1", 0.5, &["no gap", "a is there from 0 to 1 s"][..]),
        ("V1", 3.0, &["Nothing follows 3 s on V1"]),
        ("Sound", 1.0, &["Locked", "ask them before you unlock it"]),
        ("V7", 1.0, &["NotFound: track V7"]),
    ] {
        let a = json!({"track": track, "atSec": at});
        let t = refused(&agent(), &w, "close_gap", a).await;
        has(&json!(t), says);
    }
    w.user(json!([{"op": "moveItem", "sequence": "s1", "item": "t", "start": 45}]));
    let a = json!({"track": "V1", "atSec": 1.5});
    let t = refused(&agent(), &w, "close_gap", a).await;
    has(
        &json!(t),
        &["Nothing moved", "t on Titles (V2) runs on until 2 s"],
    );
}

#[tokio::test]
async fn move_items_moves_them_together_with_what_is_linked() {
    let (w, s) = (cut(), agent());
    let r = ok(
        &s,
        &w,
        "move_items",
        json!({"items": ["b", "c"], "bySec": 1}),
    )
    .await;
    assert_eq!(
        r["items"],
        json!([
            {"item": "b", "track": "Picture (V1)", "startSec": 2.0},
            {"item": "c", "track": "Picture (V1)", "startSec": 3.0},
            {"item": "s", "track": "Voice (A1)", "startSec": 2.0},
        ])
    );
    assert!(r.get("stopped").is_none() && r.get("note").is_none(), "{r}");
    assert_eq!(w.edits().len(), 1, "one edit, one undo");
    assert_eq!(w.seq()["markers"][1]["at"], 95, "it is no ripple");
    let a = json!({"items": ["b"], "bySec": -0.5, "linked": false});
    let r = ok(&s, &w, "move_items", a).await;
    assert_eq!(r["items"].as_array().unwrap().len(), 1);
    assert_eq!(w.picture()[1], "Voice: s@60+30");
}

/// A picture goes up a track; its sound, which was not named, stays on its own.
#[tokio::test]
async fn move_items_changes_tracks_of_the_named_kind() {
    let w = cut();
    let a = json!({"items": ["b"], "bySec": 0, "byTracks": 1});
    let r = ok(&agent(), &w, "move_items", a).await;
    assert_eq!(
        r["items"],
        json!([{"item": "b", "track": "Titles (V2)", "startSec": 1.0}])
    );
    let a = json!({"items": ["b"], "bySec": 0, "byTracks": 5});
    let t = refused(&agent(), &w, "move_items", a).await;
    has(&json!(t), &["Nothing moved", "Titles (V2) is the last"]);
    let a = json!({"items": ["b"], "bySec": 0, "byTracks": -4});
    let r = ok(&agent(), &w, "move_items", a).await;
    has(
        &r["stopped"],
        &["by -1 track, not -4", "Picture (V1) is the first"],
    );
}

#[tokio::test]
async fn move_items_says_what_stopped_or_sidestepped_it() {
    let w = cut();
    // c would lie on t (V2, 60-75): it goes on to a new track, which it names.
    let a = json!({"items": ["c"], "bySec": 0, "byTracks": 1});
    let r = ok(&agent(), &w, "move_items", a).await;
    let new = r["created"][0].as_str().unwrap().to_string();
    assert_eq!(r["items"][0]["track"], "V3");
    has(&r["note"], &["on Titles (V2) then", "c is on V3"]);
    let ids: Vec<Value> = w.seq()["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].clone())
        .collect();
    assert_eq!(ids[4], json!(new), "right after Titles");

    let w = cut();
    let a = json!({"items": ["b", "x"], "bySec": -3});
    let r = ok(&agent(), &w, "move_items", a).await;
    has(
        &r["stopped"],
        &[
            "Not moved: x on Music (A2)",
            "ask them before you unlock it",
            "by -1 s, not -3",
            "at 0 s",
        ],
    );
    let t = refused(
        &agent(),
        &w,
        "move_items",
        json!({"items": ["b"], "bySec": -1}),
    )
    .await;
    has(&json!(t), &["Nothing moved", "at 0 s"]);
    let t = refused(
        &agent(),
        &w,
        "move_items",
        json!({"items": ["x"], "bySec": 1}),
    )
    .await;
    has(&json!(t), &["Locked: nothing moved: x on Music (A2)"]);
    let t = refused(
        &agent(),
        &w,
        "move_items",
        json!({"items": ["b"], "bySec": 0}),
    )
    .await;
    has(&json!(t), &["Invalid", "less than a frame"]);
}

#[tokio::test]
async fn insert_gap_opens_room_on_every_track_or_on_the_named_ones() {
    let (w, s) = (cut(), agent());
    let r = ok(
        &s,
        &w,
        "insert_gap",
        json!({"atSec": 1, "durationSec": 1.5}),
    )
    .await;
    assert_eq!(r["moved"], json!({"items": 5, "markers": 1, "comments": 1}));
    has(&r["note"], &["Music (A2)"]);
    assert_eq!(w.picture()[0], "Picture: a@0+30 b@75+30 c@105+30");
    let r = ok(
        &s,
        &w,
        "insert_gap",
        json!({"atSec": 0, "durationSec": 1, "tracks": ["V2", "Music"]}),
    )
    .await;
    assert_eq!(r["moved"], json!({"items": 1, "markers": 0, "comments": 0}));
    assert_eq!(
        r["tracks"],
        json!([{"id": "tt", "tag": "V2", "name": "Titles"}])
    );
    has(&r["stopped"], &["Nothing moved on Music (A2)", "ask them"]);
    let t = refused(
        &s,
        &w,
        "insert_gap",
        json!({"atSec": 0, "durationSec": 1, "tracks": ["A2"]}),
    )
    .await;
    assert!(t.contains("nothing moved: Music (A2) is locked"), "{t}");
    refused(
        &s,
        &w,
        "insert_gap",
        json!({"atSec": 0, "durationSec": 1, "tracks": ["V7"]}),
    )
    .await;
}

#[tokio::test]
async fn insert_gap_says_what_runs_through_it_and_when_nothing_was_to_move() {
    let (w, s) = (cut(), agent());
    let r = ok(
        &s,
        &w,
        "insert_gap",
        json!({"atSec": 1.5, "durationSec": 1}),
    )
    .await;
    has(
        &r["note"],
        &["b on Picture (V1)", "s on Voice (A1)", "split_item"],
    );
    let edits = w.edits().len();
    let r = ok(&s, &w, "insert_gap", json!({"atSec": 90, "durationSec": 1})).await;
    assert_eq!(r["moved"]["items"], 0);
    has(&r["note"], &["Nothing starts at 90 s or later"]);
    assert_eq!(w.edits().len(), edits);
}

// Copies ---------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn duplicate_items_says_where_each_copy_went() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "duplicate_items", json!({"items": ["b"]})).await;
    // b would land on c, so its copy goes one track up; the sound's own track is free.
    let copies = r["copies"].as_array().unwrap();
    let place: Vec<Value> = copies
        .iter()
        .map(|c| json!([c["from"], c["track"], c["startSec"]]))
        .collect();
    assert_eq!(
        json!(place),
        json!([["b", "V3", 2.0], ["s", "Voice (A1)", 2.0]])
    );
    let created = r["created"].as_array().unwrap();
    assert_eq!(created.len(), 3, "the copies, then the new track");
    assert_eq!(
        (&created[0], &created[1]),
        (&copies[0]["item"], &copies[1]["item"])
    );
    let link = |id: &Value| {
        let sq = w.seq();
        let tracks = sq["tracks"].as_array().unwrap().clone();
        let items = tracks
            .iter()
            .flat_map(|t| t["items"].as_array().unwrap().clone());
        items.into_iter().find(|i| i["id"] == *id).unwrap()["link"].clone()
    };
    assert_eq!(
        link(&created[0]),
        link(&created[1]),
        "the copies belong together"
    );
    assert_ne!(link(&created[0]), "l1");
    // What is on a locked track can be copied: the copy goes elsewhere.
    let r = ok(&s, &w, "duplicate_items", json!({"items": ["y"]})).await;
    assert_ne!(r["copies"][0]["track"], "Music (A2)");
    ok(
        &s,
        &w,
        "delete_item",
        json!({"item": r["copies"][0]["item"]}),
    )
    .await;
}

#[tokio::test]
async fn detach_audio_gives_the_sound_its_own_clip() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "detach_audio", json!({"items": ["a", "b", "k"]})).await;
    assert_eq!(r["sound"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&r["sound"][0]["clip"], &r["sound"][0]["track"]),
        (&json!("a"), &json!("Voice (A1)"))
    );
    assert_eq!(r["created"][0], r["sound"][0]["item"]);
    assert_eq!(
        r["skipped"],
        json!([{"item": "b", "why": "its sound is off or detached already"}, {"item": "k", "why": "it is not on a video track"}])
    );
    assert_eq!(w.seq()["tracks"][0]["items"][0]["audio"], false);
    let t = refused(&s, &w, "detach_audio", json!({"items": ["a"]})).await;
    assert!(
        t.contains("No sound was detached. a: its sound is off"),
        "{t}"
    );
    w.user(json!([{"op": "setTrack", "sequence": "s1", "track": "tp", "patch": {"locked": true}}]));
    let r = ok(&s, &w, "detach_audio", json!({"items": ["c", "t"]})).await;
    has(&r["stopped"], &["Not detached: c on Picture (V1)"]);
}

// Markers --------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn markers_take_a_colour_change_and_go() {
    let (w, s) = (cut(), agent());
    let r = ok(
        &s,
        &w,
        "add_marker",
        json!({"atSec": 1, "label": "beat", "color": "#112233"}),
    )
    .await;
    let id = r["created"][0].clone();
    let get = |id: &Value| {
        let sq = w.seq();
        let all = sq["markers"].as_array().unwrap().clone();
        all.into_iter().find(|m| m["id"] == *id)
    };
    assert_eq!(get(&id).unwrap()["color"], "#112233");
    ok(
        &s,
        &w,
        "set_marker",
        json!({"marker": id, "atSec": 2, "kind": "chapter", "color": null}),
    )
    .await;
    assert_eq!(
        get(&id).unwrap(),
        json!({"id": id, "at": 60, "label": "beat", "kind": "chapter"})
    );
    let t = refused(&s, &w, "set_marker", json!({"marker": id})).await;
    assert!(t.contains("atSec"), "{t}");
    ok(&s, &w, "delete_marker", json!({"marker": id})).await;
    assert_eq!(get(&id), None);
    let t = refused(&s, &w, "delete_marker", json!({"marker": id})).await;
    assert!(t.starts_with("NotFound"), "{t}");
}

// Cutting by the words -------------------------------------------------------------------------------------------

#[tokio::test]
async fn cut_range_takes_time_out_of_every_track_that_follows_cuts() {
    let (w, s) = (cut(), agent());
    let ranges = json!([{"startSec": 0.5, "endSec": 1.5}]);
    let r = ok(&s, &w, "cut_range", json!({"ranges": ranges})).await;
    assert_eq!(r["shorter"], json!(["a", "b", "s"]));
    assert_eq!((&r["deleted"], &r["created"]), (&json!([]), &json!([])));
    assert_eq!(r["closedSec"], 1.0);
    assert!(r.get("stopped").is_none(), "{r}");
    has(&r["note"], &["Music (A2)", "locked"]);
    assert_eq!(
        w.picture(),
        [
            "Picture: a@0+15 b@15+15 c@30+30",
            "Voice: s@15+15",
            "Captions: k@30+30",
            "Titles: t@30+15",
            "Music: x@0+50 y@50+70"
        ]
    );
    assert_eq!(w.edits().len(), 1, "one edit, one undo");
}

#[tokio::test]
async fn cut_range_by_the_words_goes_where_the_core_hears_them_end() {
    let (w, s) = (cut(), agent());
    let ranges = json!([{"startSec": 0.5, "endSec": 1.5}]);
    let a = json!({"ranges": ranges, "words": true, "tracks": ["Picture", "Voice"]});
    let r = ok(&s, &w, "cut_range", a).await;
    assert_eq!(r["cut"], json!([{"startSec": 0.567, "endSec": 1.567}]));
    assert_eq!(w.picture()[0], "Picture: a@0+17 b@17+13 c@30+30");
    let sent = w.sent.lock().unwrap().clone();
    let asked = sent.iter().find(|(p, _)| p == "/api/audio/cut-edges");
    assert_eq!(
        asked.unwrap().1,
        Some(
            json!({"sequence": "s1", "ranges": [{"start": 15, "end": 45}], "tracks": ["tp", "tv"]})
        )
    );
    let seq = w.seq();
    let items = &seq["tracks"][0]["items"];
    assert_eq!(items[0]["soundFadeOut"], 1);
    // The next picture has its sound on the voice track: the fade is there.
    assert!(items[1].get("soundFadeIn").is_none());
    assert_eq!(seq["tracks"][1]["items"][0]["soundFadeIn"], 1);
    // A breath that stays is the core's to find.
    let w = cut();
    let a = json!({"ranges": ranges, "words": true, "breathSec": 0.3});
    ok(&agent(), &w, "cut_range", a).await;
    let sent = w.sent.lock().unwrap().clone();
    let asked = sent.iter().find(|(p, _)| p == "/api/audio/cut-edges");
    assert_eq!(asked.unwrap().1.as_ref().unwrap()["breath"], 0.3);
    let a = json!({"ranges": ranges, "breathSec": 0.3});
    let said = refused(&agent(), &cut(), "cut_range", a).await;
    assert!(said.contains("words: true"), "{said}");
    // Exact seconds stay exact, with no fade.
    let w = cut();
    let r = ok(&agent(), &w, "cut_range", json!({"ranges": ranges})).await;
    assert!(r.get("cut").is_none(), "{r}");
    assert!(
        w.seq()["tracks"][0]["items"][0]
            .get("soundFadeOut")
            .is_none()
    );
}

#[tokio::test]
async fn cut_range_on_named_tracks_leaves_the_others_and_says_so() {
    let (w, s) = (cut(), agent());
    let ranges = json!([{"startSec": 0.2, "endSec": 0.4}, {"startSec": 2, "endSec": 3}]);
    let a = json!({"ranges": ranges, "tracks": ["Picture", "A1"]});
    let r = ok(&s, &w, "cut_range", a).await;
    assert_eq!(r["deleted"], json!(["c"]));
    assert_eq!(r["created"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["closedSec"], 1.2);
    has(
        &r["note"],
        &["still running there", "Titles (V2)", "Captions (C1)"],
    );
    let p = w.picture();
    assert!(p[0].starts_with("Picture: a@0+6 "), "{p:?}");
    assert_eq!(p[1], "Voice: s@24+30");
    assert_eq!(p[2], "Captions: k@60+30");
}

#[tokio::test]
async fn cut_range_says_why_it_cut_nothing() {
    let (w, s) = (cut(), agent());
    let none = json!({"ranges": [{"startSec": 1, "endSec": 1}]});
    assert!(refused(&s, &w, "cut_range", none).await.contains("endSec"));
    let locked = json!({"ranges": [{"startSec": 0, "endSec": 1}], "tracks": ["Music"]});
    let said = refused(&s, &w, "cut_range", locked).await;
    assert!(said.contains("Music (A2) is locked"), "{said}");
    let misspelt = json!({"ranges": [{"startSec": 0, "endSec": 1, "end": 2}]});
    assert!(
        refused(&s, &w, "cut_range", misspelt)
            .await
            .contains("'end'")
    );
    assert_eq!(w.edits().len(), 0);
}

// Captions ---------------------------------------------------------------------------------------------------------

/// Three lines on one caption track (0-1 s, 1-2 s, 2-3 s) and an empty one.
fn lines() -> World {
    let k = |id: &str, start: i64| json!({"id": id, "type": "caption", "start": start, "version": 1, "duration": 30, "text": id, "style": "default"});
    World::new(json!([
        {"id": "tc", "kind": "caption", "name": "Captions", "muted": false, "items": [k("a", 0), k("b", 30), k("c", 60)]},
        {"id": "te", "kind": "caption", "name": "Extra", "muted": false, "items": []},
    ]))
}

#[tokio::test]
async fn set_captions_changes_adds_and_deletes_lines_in_one_edit() {
    let (w, s) = (lines(), agent());
    // Every line a second later: each new place is where another line is now.
    let r = ok(
        &s,
        &w,
        "set_captions",
        json!({"lines": [
            {"item": "a", "startSec": 1, "endSec": 2.5, "text": "안녕하세요"},
            {"item": "b", "startSec": 2.5, "endSec": 3},
            {"item": "c", "delete": true},
            {"text": "new", "startSec": 0, "endSec": 1},
        ]}),
    )
    .await;
    let new = r["created"][0].as_str().unwrap().to_string();
    assert_eq!(
        w.picture()[0],
        format!("Captions: {new}@0+30 a@30+45 b@75+15")
    );
    assert_eq!(
        (&r["changed"], &r["deleted"]),
        (&json!(["a", "b"]), &json!(["c"]))
    );
    assert_eq!(w.seq()["tracks"][0]["items"][1]["text"], "안녕하세요");
    assert!(
        w.seq()["tracks"][0].get("look").is_none(),
        "old lines keep how they look"
    );
    assert_eq!(w.edits().len(), 1, "one edit, one undo");
}

#[tokio::test]
async fn set_captions_looks_go_on_the_track_or_on_a_line() {
    let (w, s) = (lines(), agent());
    let a = json!({"track": "Captions", "look": {"size": 72, "place": "top"}, "lines": [{"item": "b", "look": {"color": "#ffcc00"}}]});
    ok(&s, &w, "set_captions", a).await;
    // What is given is changed, the rest stays; null takes a look off.
    let a = json!({"track": "Captions", "look": {"size": 60}, "lines": [{"item": "b", "look": {"shadow": true}}]});
    ok(&s, &w, "set_captions", a).await;
    let t = &w.seq()["tracks"][0];
    assert_eq!(t["look"], json!({"size": 60, "place": "top"}));
    assert_eq!(
        t["items"][1]["look"],
        json!({"color": "#ffcc00", "shadow": true})
    );
    let a = json!({"track": "Captions", "look": null, "lines": [{"item": "b", "look": null}]});
    ok(&s, &w, "set_captions", a).await;
    let t = &w.seq()["tracks"][0];
    assert!(t.get("look").is_none() && t["items"][1].get("look").is_none());
}

#[tokio::test]
async fn set_captions_starts_an_empty_track_and_a_new_one_with_a_look() {
    let (w, s) = (lines(), agent());
    let line = json!([{"text": "hi", "startSec": 0, "endSec": 1}]);
    ok(
        &s,
        &w,
        "set_captions",
        json!({"track": "Extra", "lines": line}),
    )
    .await;
    assert_eq!(w.seq()["tracks"][1]["look"], json!({}));

    let (w, s) = (World::new(json!([])), agent());
    let r = ok(
        &s,
        &w,
        "set_captions",
        json!({"lines": line, "look": {"size": 80}}),
    )
    .await;
    assert_eq!(w.seq()["tracks"][0]["look"], json!({"size": 80}));
    assert_eq!(r["track"], w.seq()["tracks"][0]["id"]);
}

#[tokio::test]
async fn new_captions_of_a_tall_picture_stand_clear_of_its_foot() {
    let w = World::new(json!([]));
    {
        let mut st = w.state.lock().unwrap();
        (st.project.width, st.project.height) = (1080, 1920);
    }
    clear_of_its_foot(w).await;
}

/// A tall timeline of a wide project.
#[tokio::test]
async fn new_captions_of_a_tall_timeline_stand_clear_of_its_foot() {
    let w = World::new(json!([]));
    {
        let mut st = w.state.lock().unwrap();
        for q in st.sequences.values_mut() {
            q.size = Some(FrameSize {
                width: 1080,
                height: 1920,
            });
        }
    }
    clear_of_its_foot(w).await;
}

async fn clear_of_its_foot(w: World) {
    let s = agent();
    let line = json!([{"text": "hi", "startSec": 0, "endSec": 1}, {"text": "up", "startSec": 1, "endSec": 2, "look": {"place": "top"}}]);
    ok(
        &s,
        &w,
        "set_captions",
        json!({"lines": line, "look": {"size": 80}}),
    )
    .await;
    let t = &w.seq()["tracks"][0];
    assert_eq!(t["look"], json!({"size": 80, "dy": -230}));
    // At the top the same distance would push the words off the picture.
    assert_eq!(t["items"][1]["look"], json!({"place": "top", "dy": 0}));
    ok(&s, &w, "set_captions", json!({"look": {"place": "middle"}})).await;
    let look = w.seq()["tracks"][0]["look"].clone();
    assert_eq!(look, json!({"size": 80, "dy": 0, "place": "middle"}));
}

#[tokio::test]
async fn set_captions_gives_words_their_times() {
    let (w, s) = (lines(), agent());
    let said = |w: &World, i: usize| -> Vec<Value> {
        let words = w.seq()["tracks"][0]["items"][i]["words"].clone();
        let short = |w: &Value| json!([w["text"], w["start"], w["end"]]);
        words.as_array().unwrap().iter().map(short).collect()
    };
    // In seconds of the video, written as they were heard; and nobody's, shared out.
    let a = json!({"look": {"spoken": "color"}, "lines": [
        {"item": "a", "text": "Hi there.", "words": [{"text": "hi", "startSec": 0, "endSec": 0.2}, {"text": "there", "startSec": 0.4, "endSec": 0.8}]},
        {"text": "one two", "startSec": 5, "endSec": 6, "words": "even"},
    ]});
    ok(&s, &w, "set_captions", a).await;
    assert_eq!(
        said(&w, 0),
        [json!(["Hi", 0, 6]), json!([" there.", 12, 24])]
    );
    assert_eq!(
        said(&w, 3),
        [json!(["one", 0, 15]), json!([" two", 15, 30])]
    );
    // A new start with the end where it was: they stay where they are said. A new text: those that stay keep theirs.
    let a = json!({"lines": [{"item": "a", "startSec": 0.1, "endSec": 1, "text": "Hey there."}]});
    ok(&s, &w, "set_captions", a).await;
    assert_eq!(
        said(&w, 0),
        [json!(["Hey", -3, 3]), json!([" there.", 9, 21])]
    );
    let a = json!({"lines": [{"item": "a", "words": null}]});
    ok(&s, &w, "set_captions", a).await;
    assert!(w.seq()["tracks"][0]["items"][0].get("words").is_none());
    let back =
        json!({"lines": [{"item": "b", "words": [{"text": "x", "startSec": 2, "endSec": 1}]}]});
    assert!(
        refused(&s, &w, "set_captions", back)
            .await
            .contains("order")
    );
}

#[tokio::test]
async fn set_captions_says_why_it_did_nothing() {
    let (w, s) = (lines(), agent());
    for (args, why) in [
        (json!({}), "lines, look or file"),
        (json!({"lines": [{"startSec": 0, "endSec": 1}]}), "text"),
        (
            json!({"lines": [{"text": "x", "startSec": 1, "endSec": 1}]}),
            "endSec",
        ),
        (
            json!({"lines": [{"text": "x", "startSec": 0.5, "endSec": 0.8}]}),
            "Overlap",
        ),
        (json!({"lines": [{"item": "a", "endSec": 1.5}]}), "Overlap"),
        (json!({"lines": [{"item": "zz", "text": "x"}]}), "NotFound"),
        (json!({"lines": [{"item": "a", "txt": "x"}]}), "'txt'"),
        (json!({"look": {"size": 2}}), "size"),
        (json!({"look": {"colour": "#ffffff"}}), "'colour'"),
        (json!({"look": "big"}), "look"),
    ] {
        let said = refused(&s, &w, "set_captions", args.clone()).await;
        assert!(said.contains(why), "{args}: {said}");
    }
    assert_eq!(w.edits().len(), 0);
}
