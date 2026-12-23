//! Subtitle files over the API: what comes in lies on tracks, and goes out as it came.
use std::path::Path;

use crate::common::{Core, Resp, agent, human};
use serde_json::{Value, json};

const TWO: &str = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>안녕</i>하세요\r\n둘째 줄\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nHello\r\n";

async fn tracks(core: &Core, seq: &str) -> Vec<Value> {
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let all = s["tracks"].as_array().unwrap().clone();
    all.into_iter().filter(|t| t["kind"] == "caption").collect()
}

/// `start+length text` of each line of a track.
fn lines(t: &Value) -> Vec<String> {
    let line = |i: &Value| {
        format!(
            "{}+{} {}",
            i["start"],
            i["duration"],
            i["text"].as_str().unwrap()
        )
    };
    t["items"].as_array().unwrap().iter().map(line).collect()
}

async fn ops(core: &Core, ops: Value) {
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

fn ok(r: Resp) -> Value {
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

fn file(dir: &Path, name: &str, bytes: impl AsRef<[u8]>) -> String {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p.to_string_lossy().into_owned()
}

/// The job `id` once it has ended.
async fn ended(core: &Core, id: &Value) -> Value {
    for _ in 0..600 {
        let j = core
            .get(&format!("/api/jobs/{}", id.as_str().unwrap()))
            .await
            .json();
        if matches!(j["state"].as_str(), Some("done" | "failed" | "cancelled")) {
            return j;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the job did not end");
}

async fn import(core: &Core, body: Value) -> Value {
    ok(core.post("/api/subtitles/import", body).await)
}

async fn export(core: &Core, body: Value) -> (String, Value) {
    let r = ok(core.post("/api/subtitles/export", body).await);
    (
        std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap(),
        r,
    )
}

/// In a 9:16 timeline of a wide project the lines stand above the buttons of the apps.
#[tokio::test]
async fn in_a_tall_timeline_the_lines_stand_where_new_captions_do() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let tall = json!({ "do": "duplicate", "width": 1080, "height": 1920, "actor": human() });
    let l = ok(core.post("/api/timelines", tall).await);
    let open = l["timelines"].as_array().unwrap().iter();
    let open = open.clone().find(|t| t["open"] == true).unwrap()["id"].clone();
    let path = file(&dir, "a.srt", TWO);
    let r = import(&core, json!({ "path": path, "actor": human() })).await;
    let now = tracks(&core, open.as_str().unwrap()).await;
    let t = now.iter().find(|t| t["id"] == r["tracks"][0]).unwrap();
    assert_eq!(t["look"]["dy"], -230, "{t}");
}

#[tokio::test]
async fn a_file_becomes_captions_in_one_edit_and_goes_out_as_it_came() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    let path = file(&dir, "자막 한국어.srt", TWO);
    let seen = ok(core
        .post("/api/subtitles/read", json!({ "path": path }))
        .await);
    assert_eq!(
        seen,
        json!({ "name": "자막 한국어.srt", "encoding": "utf-8", "sure": true, "lines": 2, "first": ["안녕하세요\n둘째 줄", "Hello"] })
    );
    let before = tracks(&core, &seq).await;

    let r = import(&core, json!({ "path": path, "actor": human() })).await;
    let entry = r["entryId"].clone();
    assert_eq!(
        (&r["lines"], &r["start"], &r["end"]),
        (&json!(2), &json!(30), &json!(120))
    );
    let now = tracks(&core, &seq).await;
    let t = now.iter().find(|t| t["id"] == r["tracks"][0]).unwrap();
    assert_eq!(lines(t), ["30+45 안녕하세요\n둘째 줄", "90+30 Hello"]);
    assert!(
        t["look"].is_object(),
        "drawn the same in the preview and the render"
    );
    if before.is_empty() {
        assert_eq!(t["name"], "자막 한국어");
    }

    let (srt, r) = export(&core, json!({ "path": "out.srt" })).await;
    assert_eq!(r["lines"], 2);
    assert!(
        srt.contains("00:00:01,000 --> 00:00:02,500\r\n안녕하세요\r\n둘째 줄\r\n"),
        "{srt}"
    );
    // Nothing is written over, unless the person said so.
    let (_, r) = export(&core, json!({ "path": "out.srt" })).await;
    assert!(r["path"].as_str().unwrap().ends_with("out-2.srt"), "{r}");
    let (vtt, _) = export(&core, json!({ "path": "out.vtt" })).await;
    assert!(
        vtt.starts_with("WEBVTT\n\n00:00:01.000 --> 00:00:02.500\n"),
        "{vtt}"
    );
    // Only a part, counted from its start.
    let part = json!({ "path": "out.srt", "range": { "in": 45, "out": 100 }, "replace": true });
    let (srt, r) = export(&core, part).await;
    assert!(r["path"].as_str().unwrap().ends_with("out.srt"), "{r}");
    assert!(
        srt.contains("00:00:00,000 --> 00:00:01,000\r\n안녕"),
        "{srt}"
    );
    assert!(
        srt.contains("00:00:01,500 --> 00:00:01,833\r\nHello"),
        "{srt}"
    );

    ok(core
        .post("/api/undo", json!({ "entryId": entry, "actor": human() }))
        .await);
    assert_eq!(tracks(&core, &seq).await, before, "one undo");
}

#[tokio::test]
async fn lines_at_one_time_stand_on_tracks_of_their_own() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    let caption = |id: &str, name: &str, patch: Value| json!({ "op": "addTrack", "sequence": seq, "kind": "caption", "name": name, "id": id, "patch": patch });
    let look = json!({ "size": 80, "place": "top", "dy": 40 });
    ops(&core, json!([
        caption("mine", "Mine", json!({ "look": look })),
        { "op": "addItem", "sequence": seq, "track": "mine", "item": { "type": "caption", "start": 0, "duration": 30, "text": "mine", "style": "default" } },
        caption("locked", "Locked", json!({ "locked": true })),
    ])).await;
    let both = "00:01.000 --> 00:03.000 align:left\nOne\n\n00:02.000 --> 00:04.000\nTwo\n";
    let path = file(
        &dir,
        "both.vtt",
        format!("WEBVTT\n\nNOTE no line\n\n{both}"),
    );
    let r = import(&core, json!({ "path": path, "at": 10 })).await;
    let now = tracks(&core, &seq).await;
    let of = |id: &Value| now.iter().find(|t| t["id"] == *id).unwrap();
    let (one, two) = (of(&r["tracks"][0]), of(&r["tracks"][1]));
    // An empty track is used. The look is the project's; the second line's gives up the place set by hand, and stacks.
    assert_eq!(
        (lines(one), lines(two)),
        (vec!["40+60 One".into()], vec!["70+60 Two".into()])
    );
    assert!(
        now.iter()
            .all(|t| t["id"] != "locked" || lines(t).is_empty())
    );
    assert_ne!(one["id"], "mine");
    assert_eq!(two["look"], json!({ "size": 80, "place": "top" }));
    let new = now
        .iter()
        .filter(|t| t["name"].as_str().unwrap().starts_with("both"));
    assert!(new.count() <= 1);

    // Hidden captions are not in the video, so not in its file; when all are hidden, they are what is asked for.
    let hide = |id: &Value| json!([{ "op": "setTrack", "sequence": seq, "track": id, "patch": { "muted": true } }]);
    ops(&core, hide(&two["id"])).await;
    let (srt, r) = export(&core, json!({ "path": "a.srt" })).await;
    assert_eq!(r["lines"], 2, "{srt}");
    assert!(!srt.contains("Two"));
    let (srt, _) = export(&core, json!({ "path": "b.srt", "tracks": [two["id"]] })).await;
    assert!(srt.contains("Two") && !srt.contains("One"));
    for t in now.iter().filter(|t| t["id"] != "locked") {
        ops(&core, hide(&t["id"])).await;
    }
    let (_, r) = export(&core, json!({ "path": "c.srt" })).await;
    assert_eq!(r["lines"], 3);
}

/// A new caption track of a tall picture stands clear of its foot, and lines at one time still step aside there.
#[tokio::test]
async fn captions_of_a_tall_picture_begin_at_its_own_height() {
    let core = Core::boot().await;
    let dir = core.tmp.path().join("tall");
    let made = json!({ "dir": dir, "name": "Tall", "fps": 30, "width": 1080, "height": 1920 });
    let p = ok(core.post("/api/project/create", made).await);
    let seq = p["project"]["mainSequence"].as_str().unwrap().to_string();
    let both = "00:01.000 --> 00:03.000\nOne\n\n00:02.000 --> 00:04.000\nTwo\n";
    let path = file(&dir, "tall.vtt", format!("WEBVTT\n\n{both}"));
    let r = import(&core, json!({ "path": path })).await;
    let now = tracks(&core, &seq).await;
    for id in r["tracks"].as_array().unwrap() {
        let t = now.iter().find(|t| t["id"] == *id).unwrap();
        assert_eq!(t["look"], json!({ "dy": -230 }), "{t}");
    }
}

#[cfg(windows)]
#[tokio::test]
async fn an_old_korean_file_is_a_guess_that_can_be_changed() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    // 안녕하세요
    let old = b"1\r\n00:00:01,000 --> 00:00:02,000\r\n\xbe\xc8\xb3\xe7\xc7\xcf\xbc\xbc\xbf\xe4\r\n";
    let path = file(&dir, "old.smi.srt", old);
    let seen = ok(core
        .post("/api/subtitles/read", json!({ "path": path }))
        .await);
    assert_eq!(
        (&seen["encoding"], &seen["sure"], &seen["first"]),
        (&json!("korean"), &json!(false), &json!(["안녕하세요"]))
    );
    let other = json!({ "path": path, "encoding": "western" });
    let seen = ok(core.post("/api/subtitles/read", other).await);
    assert_eq!(seen["first"], json!(["¾È³çÇÏ¼¼¿ä"]));
    let r = import(&core, json!({ "path": path })).await;
    assert_eq!(
        (&r["sure"], &r["first"]),
        (&json!(false), &json!(["안녕하세요"]))
    );
    let t = tracks(&core, &seq).await;
    assert!(t.iter().any(|t| lines(t) == ["30+30 안녕하세요"]));
}

#[tokio::test]
async fn what_cannot_be_done_is_said_and_changes_nothing() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    let before = tracks(&core, &seq).await;
    let text = file(&dir, "notes.srt", "Shopping list\n- eggs\n");
    let many: String = (0..9)
        .map(|n| format!("00:00:01,000 --> 00:00:02,000\nLine {n}\n\n"))
        .collect();
    let many = file(&dir, "many.srt", many);
    for (body, status, words) in [
        (json!({ "path": text }), 400, "no subtitles"),
        (json!({ "path": many }), 400, "9 lines at the same time"),
        (json!({ "path": "gone.srt" }), 400, "no such file"),
        (json!({ "path": dir }), 400, "no subtitles"),
        (
            json!({ "path": text, "encoding": "klingon" }),
            400,
            "encoding",
        ),
    ] {
        let r = core.post("/api/subtitles/import", body).await;
        assert_eq!(r.status, status, "{}", r.text());
        assert!(r.text().contains(words), "{}", r.text());
    }
    assert_eq!(tracks(&core, &seq).await, before);
    let r = core
        .post("/api/subtitles/export", json!({ "path": "x.srt" }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(!dir.join("x.srt").exists());

    // After Stop an agent's edit waits, like any other.
    let srt = file(&dir, "a.srt", TWO);
    ok(core.post("/api/agent-work/stop", json!({})).await);
    let r = core
        .post(
            "/api/subtitles/import",
            json!({ "path": srt, "actor": agent() }),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
}

/// The sound only, so that no browser draws the picture.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_leaves_the_captions_beside_it_under_its_name() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    import(&core, json!({ "path": file(&dir, "a.srt", TWO) })).await;
    let make = async |body: Value| {
        let mut b = json!({ "outFile": "out/film.wav", "format": "wav", "subtitles": true });
        b.as_object_mut()
            .unwrap()
            .extend(body.as_object().unwrap().clone());
        let job = ok(core.post("/api/render", b).await);
        let j = ended(&core, &job["id"]).await;
        assert_eq!(j["state"], "done", "{j}");
        j["result"].clone()
    };
    let r = make(json!({})).await;
    assert_eq!(r["outFile"], json!(dir.join("out").join("film.wav")));
    assert_eq!(r["subtitles"], json!(dir.join("out").join("film.srt")));
    let srt = std::fs::read_to_string(dir.join("out/film.srt")).unwrap();
    assert!(
        srt.contains("00:00:03,000 --> 00:00:04,000\r\nHello"),
        "{srt}"
    );

    // A part: its own times. What a person wrote beside the video before stays theirs, and the two keep one name.
    std::fs::write(dir.join("out/part.srt"), "mine").unwrap();
    let r = make(json!({ "outFile": "out/part.wav", "range": { "in": 60 } })).await;
    assert_eq!(r["outFile"], json!(dir.join("out").join("part-2.wav")));
    let srt = std::fs::read_to_string(dir.join("out/part-2.srt")).unwrap();
    assert!(
        srt.contains("00:00:01,000 --> 00:00:02,000\r\nHello"),
        "{srt}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("out/part.srt")).unwrap(),
        "mine"
    );

    // Nothing is said there: no file, and no fault.
    let r = make(json!({ "outFile": "out/none.wav", "range": { "in": 0, "out": 20 } })).await;
    assert!(r.get("subtitles").is_none(), "{r}");
    assert!(!dir.join("out/none.srt").exists());
}
