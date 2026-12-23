//! The sound part of the core: what the preview asks about a file's sound.
use crate::common::*;
use crate::media_ffmpeg::korean_project;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// A sound made by ffmpeg's `aevalsrc` (`exprs`: one per channel, `|` between).
pub(crate) fn sound_file(dir: &Path, name: &str, exprs: &str, sec: f64) -> PathBuf {
    let p = dir.join(name);
    let st = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args(["-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi"])
        .arg("-i")
        .arg(format!("aevalsrc='{exprs}':s=48000:d={sec}"))
        .args(["-c:a", "pcm_s16le"])
        .arg(&p)
        .status()
        .unwrap();
    assert!(st.success());
    p
}

#[tokio::test(flavor = "multi_thread")]
async fn says_where_a_track_steps_back() {
    let core = Core::boot().await;
    let (dir, seq, _) = korean_project(&core, "DU", json!({})).await;
    let word = sound_file(&dir, "말 voice.wav", "0.2*sin(2*PI*440*t)", 1.0);
    let bed = sound_file(&dir, "bed.wav", "0.2*sin(2*PI*300*t)", 6.0);
    let got = core
        .post("/api/import", json!({ "paths": [word, bed] }))
        .await
        .json();
    let id = |i: usize| got["assets"][i]["id"].clone();
    let clip = |id: &str, asset: Value, start: i64, out: i64| {
        json!({"id": id, "type": "clip", "start": start, "version": 1, "asset": asset, "in": 0, "out": out, "volumeDb": 0,
            "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}})
    };
    let ops = json!([
        {"op": "addTrack", "sequence": seq, "id": "mu", "kind": "audio", "name": "Music"},
        {"op": "addTrack", "sequence": seq, "id": "vo", "kind": "audio", "name": "Voice"},
        {"op": "addItem", "sequence": seq, "track": "mu", "item": clip("b", id(1), 0, 180)},
        {"op": "addItem", "sequence": seq, "track": "vo", "item": clip("w", id(0), 60, 30)},
        {"op": "setTrack", "sequence": seq, "track": "mu", "patch": {"duck": {"by": 10, "fade": 0.4}}},
    ]);
    let r = core
        .post(
            "/api/ops",
            json!({"actor": {"kind": "human", "name": "t"}, "clientBatchId": "b1", "ops": ops}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.json());
    let at = core
        .get(&format!("/api/audio/ducking?sequence={seq}"))
        .await
        .json();
    // Words from 2.0 to 3.0 s, 0.05 s of room, 0.4 s down and up.
    assert_eq!(
        at[&seq]["mu"],
        json!([[46.5, 0.0], [58.5, -10.0], [91.5, -10.0], [103.5, 0.0]])
    );
    assert_eq!(
        core.get("/api/audio/ducking?sequence=nope").await.status,
        404
    );
    // And where nobody speaks, whole frames with the room left around the words. The ducked track is not listened to.
    let pauses = async |more: &str| {
        let path = format!("/api/audio/pauses?sequence={seq}{more}");
        core.get(&path).await.json()
    };
    assert_eq!(
        pauses("&min=21&start=0&end=180").await,
        json!({"tracks": ["vo"], "music": [], "pauses": [{"start": 0, "end": 58}, {"start": 92, "end": 180}],
            "speaks": true, "unheard": [id(0)]})
    );
    let part = pauses("&min=21&tracks=vo&start=70&end=130").await;
    assert_eq!(part["pauses"], json!([{"start": 92, "end": 130}]));
    // Nobody names a part: from the first clip that speaks to the last one.
    assert_eq!(pauses("&min=21").await["pauses"], json!([]));
    // The bed sounds from end to end.
    assert_eq!(pauses("&min=21&tracks=mu,vo").await["pauses"], json!([]));
    let r = core.get("/api/audio/pauses?sequence=nope&min=9").await;
    assert_eq!(r.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_the_ums_and_what_is_said_round_a_pause() {
    use ovs_core::models::said::{Line, keep};
    let core = Core::boot().await;
    let (dir, seq, _) = korean_project(&core, "UM", json!({})).await;
    // A word, an um, a word, 1.5 s of nothing, a word; and music under it all.
    let said = "0.3*sin(2*PI*440*t)*(lt(t,1)+between(t,1.2,1.5)+between(t,1.7,2.7)+gt(t,4.2))";
    let word = sound_file(&dir, "말 voice.wav", said, 5.0);
    let bed = sound_file(&dir, "bed.wav", "0.2*sin(2*PI*300*t)", 25.0);
    let got = core
        .post("/api/import", json!({ "paths": [word, bed] }))
        .await
        .json();
    let asset = |i: usize| got["assets"][i].clone();
    let clip = |id: &str, i: usize, start: i64, out: i64| {
        json!({"id": id, "type": "clip", "start": start, "version": 1, "asset": asset(i)["id"], "in": 0, "out": out, "volumeDb": 0,
            "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}})
    };
    let ops = json!([
        {"op": "addTrack", "sequence": seq, "id": "vo", "kind": "audio", "name": "Voice"},
        {"op": "addTrack", "sequence": seq, "id": "mu", "kind": "audio", "name": "Music"},
        {"op": "addItem", "sequence": seq, "track": "vo", "item": clip("w", 0, 30, 150)},
        {"op": "addItem", "sequence": seq, "track": "mu", "item": clip("b", 1, 0, 750)},
    ]);
    let edit = json!({"actor": {"kind": "human", "name": "t"}, "clientBatchId": "b1", "ops": ops});
    let r = core.post("/api/ops", edit).await;
    assert_eq!(r.status, 200, "{}", r.json());
    let ask = async |more: &str| {
        let path = format!("/api/audio/pauses?sequence={seq}&min=21{more}");
        let r = core.get(&path).await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    };
    // Nobody has listened to the voice: the pauses are there all the same.
    let r = ask("&fillers=1").await;
    assert_eq!(
        (&r["tracks"], &r["music"]),
        (&json!(["vo"]), &json!(["mu"]))
    );
    assert_eq!(r["unheard"], json!([asset(0)["id"]]));
    assert_eq!(r["fillers"], json!([]));
    let rows = |r: &Value, k: &str| -> Vec<(i64, i64)> {
        let l = r[k].as_array().unwrap().iter();
        l.map(|p| (p["start"].as_i64().unwrap(), p["end"].as_i64().unwrap()))
            .collect()
    };
    assert_eq!(rows(&r, "pauses"), [(113, 154)]);

    let w = |s: f64, e: f64, t: &str| (s, e, t.to_string());
    let line = Line {
        start: 0.0,
        end: 5.0,
        text: "so Um, we go home".into(),
        words: vec![
            w(0.0, 1.0, "so"),
            w(1.15, 1.55, " Um,"),
            w(1.7, 2.7, " the car"),
            w(4.2, 5.0, " home"),
        ],
    };
    let inputs = json!({"audio": {"asset": asset(0)["id"], "path": asset(0)["path"]}});
    let said = |ums: bool, lines: Vec<Line>| {
        keep(&dir, inputs.as_object().unwrap(), lines, "test", ums);
    };
    said(false, vec![line.clone()]);
    let r = ask("&fillers=1&clips=w").await;
    assert_eq!(r["unheard"], json!([]));
    // Heard for its words alone; heard for the ums too.
    assert_eq!(r["noUms"], json!([asset(0)["id"]]));
    said(true, vec![line.clone()]);
    let r = ask("&fillers=1&clips=w").await;
    assert_eq!((&r["noUms"], &r["sounds"]), (&json!([]), &json!([])));
    assert_eq!(
        r["pauses"],
        json!([{"start": 113, "end": 154, "before": "so Um, the car", "after": "home"}])
    );
    assert_eq!(
        r["fillers"],
        json!([{"start": 61, "end": 80, "text": "Um,", "before": "so", "after": "the car home"}])
    );
    assert_eq!(
        ask("&words=the%20car,home").await["fillers"][1]["text"],
        "home"
    );

    // The person's own list; an agent cannot change it.
    let put = async |b: Value| core.api("PUT", "/api/audio/fillers", Some(b)).await;
    let mine = json!({"language": "en", "words": ["home", " "]});
    let mut by = mine.clone();
    by["actor"] = json!({"kind": "agent", "name": "x"});
    assert_eq!(put(by).await.status, 403);
    assert_eq!(
        put(json!({"language": "xx", "words": []})).await.status,
        400
    );
    let r = put(mine).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        (&r.json()["lists"]["en"], &r.json()["changed"]),
        (&json!(["home"]), &json!(["en"]))
    );
    let r = ask("&fillers=1&language=en").await;
    // The pause before it touches it: ticked both, they are one cut.
    assert_eq!(rows(&r, "fillers"), [(154, 180)]);
    let back = put(json!({"language": "en", "words": null})).await.json();
    assert_eq!(
        (&back["lists"]["en"][0], &back["changed"]),
        (&json!("um"), &json!([]))
    );

    // Cut with a breath: 0.3 s of the 1.5 stay, whatever the music does.
    let cut = json!({"sequence": seq, "ranges": [{"start": 113, "end": 154}], "breath": 0.3});
    let r = core.post("/api/audio/cut-edges", cut).await.json();
    let at = |k: &str| r["ranges"][0][k].as_i64().unwrap();
    let stays = 45 - (at("end") - at("start"));
    assert!((9..=11).contains(&stays), "{r}");
}

#[tokio::test(flavor = "multi_thread")]
async fn says_where_a_cut_by_the_words_goes() {
    let core = Core::boot().await;
    let (dir, seq, _) = korean_project(&core, "CE", json!({})).await;
    // Two words with 0.2 s between them, from 1.0 s to 1.2 s.
    let said = "0.3*sin(2*PI*440*t)*(lt(t,1)+gt(t,1.2))";
    let word = sound_file(&dir, "말 voice.wav", said, 2.0);
    let got = core.post("/api/import", json!({ "paths": [word] })).await;
    let clip = json!({"id": "w", "type": "clip", "start": 0, "version": 1, "asset": got.json()["assets"][0]["id"], "in": 0, "out": 60,
        "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}});
    let ops = json!([
        {"op": "addTrack", "sequence": seq, "id": "vo", "kind": "audio", "name": "Voice"},
        {"op": "addItem", "sequence": seq, "track": "vo", "item": clip},
    ]);
    let r = core
        .post(
            "/api/ops",
            json!({"actor": {"kind": "human", "name": "t"}, "clientBatchId": "b1", "ops": ops}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.json());
    let ask = async |body: Value| core.post("/api/audio/cut-edges", body).await;
    // 0.07 s inside the first word: it moves on into the pause. The end is the clip's own.
    let r = ask(json!({"sequence": seq, "ranges": [{"start": 28, "end": 60}]})).await;
    assert_eq!(r.status, 200, "{}", r.json());
    let start = r.json()["ranges"][0]["start"].as_i64().unwrap();
    assert!((30..=36).contains(&start), "{start}");
    assert_eq!(r.json()["ranges"][0]["end"], 60);
    for (body, status) in [
        (json!({"sequence": "nope", "ranges": []}), 404),
        (json!({"sequence": seq, "ranges": [1]}), 400),
        (json!({"ranges": []}), 400),
    ] {
        assert_eq!(ask(body.clone()).await.status, status, "{body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn finds_the_beats_of_a_song_and_of_a_clip_of_it() {
    let core = Core::boot().await;
    let (dir, seq, _) = korean_project(&core, "BE", json!({})).await;
    // A click every half second from 0.25 s on.
    let song = sound_file(
        &dir,
        "노래 song.wav",
        "0.7*exp(-40*mod(t+0.25,0.5))*sin(2*PI*180*t)",
        12.0,
    );
    let hum = sound_file(&dir, "hum.wav", "0.2*sin(2*PI*110*t)", 12.0);
    let got = core
        .post("/api/import", json!({ "paths": [song, hum] }))
        .await
        .json();
    let id = |i: usize| got["assets"][i]["id"].as_str().unwrap().to_string();
    let all = core
        .get(&format!("/api/audio/beats?asset={}", id(0)))
        .await
        .json();
    assert_eq!(all["bpm"], json!(120.0));
    let first = all["beats"][0].as_f64().unwrap();
    assert!((first - 0.25).abs() < 0.015, "{first}");
    assert_eq!(
        core.get(&format!("/api/audio/beats?asset={}", id(1)))
            .await
            .json(),
        json!({"bpm": 0.0, "beats": []})
    );
    let clip = |id: &str, asset: String, start: i64, extra: Value| {
        let mut c = json!({"id": id, "type": "clip", "start": start, "version": 1, "asset": asset, "in": 60, "out": 120, "volumeDb": 0,
            "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}});
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    };
    let ops = json!([
        {"op": "addTrack", "sequence": seq, "id": "mu", "kind": "audio", "name": "Music"},
        {"op": "addItem", "sequence": seq, "track": "mu", "item": clip("c", id(0), 100, json!({}))},
        {"op": "addItem", "sequence": seq, "track": "mu", "item": clip("f", id(0), 200, json!({"speed": 2, "speedFrom": 60, "duration": 30}))},
    ]);
    let r = core
        .post(
            "/api/ops",
            json!({"actor": {"kind": "human", "name": "t"}, "clientBatchId": "b1", "ops": ops}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.json());
    let frames = async |item: &str| -> Vec<i64> {
        let v = core
            .get(&format!("/api/audio/beats?sequence={seq}&item={item}"))
            .await
            .json();
        serde_json::from_value(v["frames"].clone()).unwrap()
    };
    // Seconds 2 to 4 of the song: beats at 2.25, 2.75, 3.25 and 3.75.
    let near = |got: Vec<i64>, want: [f64; 4]| {
        assert!(
            got.len() == 4
                && got
                    .iter()
                    .zip(want)
                    .all(|(g, w)| (*g as f64 - w).abs() <= 1.0),
            "{got:?}, want {want:?}"
        );
    };
    near(frames("c").await, [107.5, 122.5, 137.5, 152.5]);
    near(frames("f").await, [203.75, 211.25, 218.75, 226.25]);
    for bad in ["asset=nope", "item=nope"] {
        let r = core.get(&format!("/api/audio/beats?{bad}")).await;
        assert_eq!(r.status, 404, "{bad}");
    }
    assert_eq!(core.get("/api/audio/beats").await.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn measures_the_whole_video_and_knows_it_until_it_changes() {
    let core = Core::boot().await;
    let (dir, seq, _) = korean_project(&core, "LO", json!({})).await;
    // Both sides at 0.1: -23 LUFS for a tone of 1 kHz (BS.1770), peaks at -20 dB.
    let tone = sound_file(
        &dir,
        "소리 tone.wav",
        "0.1*sin(2*PI*997*t)|0.1*sin(2*PI*997*t)",
        6.0,
    );
    let got = core
        .post("/api/import", json!({ "paths": [tone] }))
        .await
        .json();
    let edit = async |id: &str, ops: Value| {
        let r = core
            .post(
                "/api/ops",
                json!({"actor": {"kind": "human", "name": "t"}, "clientBatchId": id, "ops": ops}),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.json());
    };
    // An empty timeline is silent, and there is nothing to measure.
    let a = core.post("/api/audio/mix", json!({})).await.json();
    assert_eq!((&a["state"], &a["lufs"]), (&json!("ready"), &Value::Null));
    edit("b1", json!([
        {"op": "addTrack", "sequence": seq, "id": "mu", "kind": "audio", "name": "Music"},
        {"op": "addItem", "sequence": seq, "track": "mu", "item": {"id": "c", "type": "clip", "start": 0, "version": 1, "asset": got["assets"][0]["id"],
            "in": 0, "out": 180, "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}}},
    ])).await;
    let ask = async || core.get("/api/audio/mix").await.json();
    assert_eq!(ask().await, json!({"state": "none", "target": -14.0}));
    let measured = async || {
        let r = core.post("/api/audio/mix", json!({})).await;
        assert_eq!(r.status, 200, "{}", r.json());
        for _ in 0..200 {
            let a = ask().await;
            if a["state"] == "ready" {
                return a;
            }
            assert_eq!(a["state"], "making");
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("not measured");
    };
    let near = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 0.3;
    let a = measured().await;
    assert!(
        near(&a["lufs"], -20.0) && near(&a["truePeak"], -20.0),
        "{a}"
    );
    // The picture and the export's loudness leave it as it is; a fader does not.
    edit("b2", json!([{"op": "setLoudness", "lufs": null}])).await;
    let a = ask().await;
    assert_eq!((&a["state"], &a["target"]), (&json!("ready"), &Value::Null));
    edit(
        "b3",
        json!([{"op": "setTrack", "sequence": seq, "track": "mu", "patch": {"volumeDb": -6}}]),
    )
    .await;
    assert_eq!(ask().await["state"], "none");
    let a = measured().await;
    assert!(near(&a["lufs"], -26.0), "{a}");
    edit(
        "b4",
        json!([{"op": "setTrack", "sequence": seq, "track": "mu", "patch": {"muted": true}}]),
    )
    .await;
    assert_eq!(measured().await["lufs"], Value::Null);
    assert_eq!(core.get("/api/audio/mix?sequence=x").await.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn says_how_many_channels_a_sound_has() {
    let core = Core::boot().await;
    let (dir, _, _) = korean_project(&core, "CH", json!({})).await;
    let one = sound_file(&dir, "one voice.wav", "0.1*sin(2*PI*440*t)", 1.0);
    let two = sound_file(
        &dir,
        "두 채널.wav",
        "0.1*sin(2*PI*440*t)|0.1*sin(2*PI*550*t)",
        1.0,
    );
    let got = core
        .post("/api/import", json!({ "paths": [one, two] }))
        .await
        .json();
    let ids: Vec<&str> = got["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    let ask = async |id: &str| -> Value {
        core.get(&format!("/api/audio/channels?asset={id}"))
            .await
            .json()
    };
    assert_eq!(ask(ids[0]).await, json!({ "channels": 1 }));
    assert_eq!(ask(ids[1]).await, json!({ "channels": 2 }));
    assert_eq!(core.get("/api/audio/channels?asset=nope").await.status, 404);
    assert_eq!(core.get("/api/audio/channels").await.status, 400);
}
