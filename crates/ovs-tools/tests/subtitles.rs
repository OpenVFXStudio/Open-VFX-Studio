//! Subtitle files as tools: what the core is asked, in frames.
use crate::timeline::{World, agent, cut, ok, refused};
use serde_json::{Value, json};

/// The body of the last request to `path`, without who asked.
pub(crate) fn asked(w: &World, path: &str) -> Value {
    let sent = w.sent.lock().unwrap();
    let mut b = sent
        .iter()
        .rfind(|s| s.0 == path)
        .unwrap()
        .1
        .clone()
        .unwrap();
    b.as_object_mut().unwrap().remove("actor");
    b
}

fn captions() -> World {
    World::new(
        json!([{"id": "tc", "kind": "caption", "name": "Captions", "muted": false, "items": []}]),
    )
}

#[tokio::test]
async fn set_captions_brings_a_subtitle_file_in() {
    let (w, s) = (cut(), agent());
    let a = json!({"file": "C:/내 자막/a.srt", "atSec": 1.5, "encoding": "korean"});
    let r = ok(&s, &w, "set_captions", a).await;
    assert_eq!(
        asked(&w, "/api/subtitles/import"),
        json!({"path": "C:/내 자막/a.srt", "sequence": "s1", "at": 45, "encoding": "korean"})
    );
    assert_eq!((&r["startSec"], &r["endSec"]), (&json!(1.5), &json!(3.333)));
    assert_eq!((&r["sure"], &r["tracks"]), (&json!(false), &json!(["t9"])));
    assert!(r.get("start").is_none(), "seconds only");
    let a = json!({"file": "a.srt", "lines": [{"text": "x", "startSec": 0, "endSec": 1}]});
    assert!(refused(&s, &w, "set_captions", a).await.contains("first"));
    // As media it would be nothing.
    let a = json!({"paths": ["C:/a.mp4", "C:/a.SRT"]});
    assert!(
        refused(&s, &w, "import_media", a)
            .await
            .contains("set_captions")
    );
}

#[tokio::test]
async fn export_captions_and_render_write_subtitle_files() {
    let (w, s) = (captions(), agent());
    let r = ok(&s, &w, "export_captions", json!({"path": "a.srt"})).await;
    assert_eq!(r, json!({"path": "C:/x/a.srt", "lines": 3}));
    assert_eq!(
        asked(&w, "/api/subtitles/export"),
        json!({"path": "a.srt", "sequence": "s1"})
    );
    let a = json!({"path": "a.vtt", "track": "C1", "startSec": 1, "endSec": 2});
    ok(&s, &w, "export_captions", a).await;
    assert_eq!(
        asked(&w, "/api/subtitles/export"),
        json!({"path": "a.vtt", "sequence": "s1", "tracks": ["tc"], "range": {"in": 30, "out": 60}})
    );
    refused(
        &s,
        &w,
        "export_captions",
        json!({"path": "a.srt", "track": "C7"}),
    )
    .await;
    refused(
        &s,
        &w,
        "export_captions",
        json!({"path": "a.srt", "format": "srt"}),
    )
    .await;
    let a = json!({"preset": "youtube", "outFile": "a.mp4", "subtitles": true});
    ok(&s, &w, "render", a).await;
    assert_eq!(asked(&w, "/api/render")["subtitles"], true);
}
