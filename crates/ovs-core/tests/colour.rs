//! Colour in the core (pro editor, stage 4): the project's LUTs, matching two clips and the scopes' numbers. The
//! picture cases need ffmpeg (`OVS_FFMPEG`) and Chrome, as `media_ffmpeg.rs` says.
use crate::common;

use std::path::PathBuf;

use common::*;
use serde_json::{Value, json};

/// A LUT of two points a side that turns every colour over.
const NEGATIVE: &str =
    "TITLE \"Negative\"\nLUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n";

async fn project(core: &Core) -> (PathBuf, String, String) {
    let dir = core.tmp.path().join("내 영상 프로젝트").join("색 보정");
    let c = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "색 보정", "width": 640, "height": 360 }),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let seq = c.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let v1 = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    (dir, seq, v1)
}

#[tokio::test(flavor = "multi_thread")]
async fn luts_are_copied_in_listed_and_read() {
    let core = Core::boot().await;
    let (dir, _, _) = project(&core).await;
    assert_eq!(core.get("/api/luts").await.json(), json!({ "luts": [] }));
    let src = core.tmp.path().join("받은 파일");
    std::fs::create_dir_all(&src).unwrap();
    let file = src.join("필름 look.cube");
    std::fs::write(&file, NEGATIVE).unwrap();
    let add = async |p: Value| core.post("/api/luts", json!({ "paths": p })).await;

    let r = add(json!([file])).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let card = json!({ "path": "luts/필름 look.cube", "size": 2, "title": "Negative" });
    assert_eq!(r.json(), json!({ "luts": [card] }));
    assert_eq!(
        std::fs::read_to_string(dir.join("luts/필름 look.cube")).unwrap(),
        NEGATIVE
    );
    // The same file again is the one there; another of that name gets its own.
    assert_eq!(add(json!([file])).await.json(), json!({ "luts": [card] }));
    std::fs::write(&file, NEGATIVE.replace("Negative", "Other")).unwrap();
    assert_eq!(
        add(json!([file])).await.json()["luts"][0]["path"],
        "luts/필름 look-2.cube"
    );

    // One that cannot be used refuses all, and says why.
    let bad = src.join("bad.cube");
    std::fs::write(&bad, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
    std::fs::write(src.join("good.cube"), NEGATIVE).unwrap();
    let r = add(json!([src.join("good.cube"), bad])).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("bad.cube"), "{}", r.text());
    assert!(!dir.join("luts/good.cube").exists());
    for p in [json!(["a.cube"]), json!([src.join("없는.cube")]), json!([])] {
        assert_eq!(add(p.clone()).await.status, 400, "{p}");
    }

    // A broken file someone put there is listed with its fault.
    std::fs::write(dir.join("luts/broken.cube"), "nothing").unwrap();
    let list = core.get("/api/luts").await.json()["luts"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(list.len(), 3, "{list:?}");
    assert!(list[0]["error"].is_string(), "{list:?}");

    // What the preview draws: 16-bit levels, red fastest.
    let path = encode("luts/필름 look.cube");
    let p = core.get(&format!("/api/luts/points?path={path}")).await;
    assert_eq!(p.status, 200, "{}", p.text());
    let v: Vec<u64> = p.json()["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    assert_eq!(v.len(), 24);
    assert!(v[..3].iter().all(|x| *x > 65_000), "{v:?}");
    assert_eq!(v[3], 0, "{v:?}");
    for bad in ["../project.json", "luts/none.cube", "scenes/a.cube"] {
        let r = core
            .get(&format!("/api/luts/points?path={}", encode(bad)))
            .await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
}

/// `encodeURIComponent` for a query value.
fn encode(s: &str) -> String {
    s.bytes().map(|b| format!("%{b:02X}")).collect()
}

/// Two shots of one picture, the second darker and bluer: matched, its frame reads as the first's does, whatever
/// curve the clip has, and matching is no edit.
#[tokio::test(flavor = "multi_thread")]
async fn a_clip_is_matched_to_another_and_the_scopes_agree() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) = project(&core).await;
    std::fs::create_dir_all(dir.join("media")).unwrap();
    let (a, b) = (dir.join("media/a.png"), dir.join("media/b.png"));
    for (out, filter) in [
        (&a, "null"),
        (&b, "lutrgb=r='val*0.7':g='val*0.8':b='val*0.85+20'"),
    ] {
        let ok = std::process::Command::new(&ffmpeg)
            .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg(format!(
                "gradients=s=640x360:c0=0x101418:c1=0xe0d8d0:c2=0x806050:n=3:seed=4:x0=0:y0=0:x1=640:y1=360,format=rgb24,{filter}"
            ))
            .args(["-frames:v", "1"])
            .arg(out)
            .status()
            .unwrap();
        assert!(ok.success());
    }
    let imp = core
        .post("/api/import", json!({ "paths": [a, b] }))
        .await
        .json();
    let id = |n: usize| imp["assets"][n]["id"].as_str().unwrap().to_string();
    let item = |name: &str, asset: String, start: i64, color: Value| {
        json!({ "op": "addItem", "sequence": seq, "track": v1, "item": {
            "id": name, "type": "clip", "start": start, "asset": asset, "in": 0, "out": 30, "volumeDb": 0,
            "transform": transform(), "color": color }})
    };
    let curve = json!({ "curve": [[0, 0], [0.5, 0.55], [1, 1]], "gainR": 0.9 });
    let ops = json!({ "actor": human(), "ops": [item("one", id(0), 0, json!({ "gainG": 0.05 })), item("two", id(1), 30, curve)] });
    let r = core.post("/api/ops", ops).await;
    assert_eq!(r.status, 200, "{}", r.text());

    let scopes = async |at: i64| {
        let r = core.get(&format!("/api/colour/scopes?at={at}")).await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    };
    // How far the levels of two frames are apart, at most, in percent of the range.
    let apart = |x: &Value, y: &Value| {
        let mut worst: f64 = 0.0;
        for c in ["red", "green", "blue"] {
            for l in ["black", "mid", "white"] {
                worst = worst.max((x[c][l].as_f64().unwrap() - y[c][l].as_f64().unwrap()).abs());
            }
        }
        worst
    };
    let want = scopes(10).await;
    let m = core
        .post("/api/colour/match", json!({ "item": "two", "to": "one" }))
        .await;
    assert_eq!(m.status, 200, "{}", m.text());
    let m = m.json();
    assert_eq!((&m["at"], &m["toAt"]), (&json!(45), &json!(15)));
    let before = scopes(45).await;
    assert!(apart(&want, &before) > 8.0, "{want} {before}");
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "setItem", "sequence": seq, "item": "two", "patch": { "color": m["color"] } }] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let after = scopes(45).await;
    println!(
        "before {before}\nafter {after}\nwant {want}\nwheels {}",
        m["color"]
    );
    assert!(
        apart(&want, &after) < 3.0,
        "{} apart: {want} {after}",
        apart(&want, &after)
    );
    // Its curve stayed.
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let two = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["items"].as_array().unwrap())
        .find(|i| i["id"] == "two")
        .unwrap()
        .clone();
    assert_eq!(two["color"]["curve"][1], json!([0.5, 0.55]));

    for (body, status) in [
        (json!({ "item": "two", "to": "two" }), 400),
        (json!({ "item": "two", "to": "none" }), 404),
        (json!({ "item": "two", "to": "one", "at": 5 }), 400),
        (json!({ "item": "two" }), 400),
    ] {
        let r = core.post("/api/colour/match", body.clone()).await;
        assert_eq!(r.status, status, "{body}: {}", r.text());
    }

    // The same on another timeline, while the main one has no video track.
    let ask = json!({ "do": "duplicate", "timeline": seq, "name": "둘째", "actor": human() });
    let r = core.post("/api/timelines", ask).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let p = core.get("/api/project").await.json();
    let ids = p["project"]["sequenceIds"].as_array().unwrap();
    let other = ids.iter().find(|id| **id != seq[..]).unwrap();
    let t = (core.get(&format!("/api/sequence/{}", other.as_str().unwrap()))).await;
    let t = t.json();
    let on = |name: &str| {
        let tracks = t["tracks"].as_array().unwrap().iter();
        let mut items = tracks.flat_map(|t| t["items"].as_array().unwrap());
        items
            .find(|i| i["start"] == if name == "two" { 30 } else { 0 })
            .unwrap()["id"]
            .clone()
    };
    let gone: Vec<Value> = (s["tracks"].as_array().unwrap().iter())
        .filter(|t| t["kind"] == "video")
        .map(|t| json!({ "op": "removeTrack", "sequence": seq, "track": t["id"] }))
        .collect();
    let ask = json!({ "sequence": other, "item": on("two"), "to": on("one") });
    let there = core.post("/api/colour/match", ask.clone()).await.json();
    let r = (core.post("/api/ops", json!({ "actor": human(), "ops": gone }))).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let alone = core.post("/api/colour/match", ask).await;
    assert_eq!(alone.status, 200, "{}", alone.text());
    assert_eq!(alone.json(), there);
}

/// `/api/colour/picked`: the picked part of a clip as it is, the rest of it dark and grey, and the project as it was.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_pick_picks_is_shown_and_a_picked_clip_is_not_matched() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) = project(&core).await;
    std::fs::create_dir_all(dir.join("media")).unwrap();
    let a = dir.join("media/a.png");
    let ok = std::process::Command::new(&ffmpeg)
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("color=c=0xc81e1e:s=640x360,format=rgb24,drawbox=x=320:y=0:w=320:h=360:color=0x2846b4:t=fill")
        .args(["-frames:v", "1"])
        .arg(&a)
        .status()
        .unwrap();
    assert!(ok.success());
    let imp = core
        .post("/api/import", json!({ "paths": [a] }))
        .await
        .json();
    let item = |name: &str, start: i64, color: Value| {
        json!({ "op": "addItem", "sequence": seq, "track": v1, "item": {
            "id": name, "type": "clip", "start": start, "asset": imp["assets"][0]["id"], "in": 0, "out": 30, "volumeDb": 0,
            "transform": transform(), "color": color }})
    };
    let ops = json!({ "actor": human(), "ops": [
        item("red", 0, json!({ "gainB": 0.5, "pick": "#c81e1e" })),
        item("all", 30, json!({ "exposure": 0.1 })),
    ] });
    let r = core.post("/api/ops", ops).await;
    assert_eq!(r.status, 200, "{}", r.text());

    let r = core.get("/api/colour/picked?item=red&at=10").await;
    assert_eq!(r.status, 200, "{}", r.text());
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD
        .decode(r.json()["png"].as_str().unwrap())
        .unwrap();
    let file = dir.join("picked.png");
    std::fs::write(&file, png).unwrap();
    let px = std::process::Command::new(&ffmpeg)
        .args(["-loglevel", "error", "-i"])
        .arg(&file)
        .args([
            "-vf",
            "scale=2:1:flags=area,format=rgb24",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap()
        .stdout;
    let near = |got: &[u8], want: [i32; 3]| {
        got.iter()
            .zip(want)
            .all(|(g, w)| (i32::from(*g) - w).abs() <= 5)
    };
    // Red as the picture has it, without the grade; the blue a dark grey.
    assert!(near(&px[..3], [200, 30, 30]), "{px:?}");
    assert!(near(&px[3..], [24, 24, 24]), "{px:?}");

    let r = core.get("/api/colour/picked?item=all&at=40").await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = core
        .post("/api/colour/match", json!({ "item": "red", "to": "all" }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    assert_eq!(s["tracks"][0]["items"][0]["color"]["gainB"], 0.5);
}
