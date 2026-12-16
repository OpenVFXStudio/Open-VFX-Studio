//! Port of `packages/core/test/exportOtio.test.ts`. The scene cases need Chrome (the bundled shell in `.cache`), the
//! built scene runtime and ffmpeg (`OVS_FFMPEG`): P24, they fail loudly instead of skipping.
use crate::common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use ovs_core::export_otio::{ExportOtioOpts, export_otio};
use ovs_project::{CreateProjectOpts, Item, Sequence, State, create_project};
use serde_json::{Value, json};

const COUNTER: &str = r#"import { useFrame } from '@ovs/scene'

export const meta = { transparent: true }

export default function Scene({ label = 'f' }: { label?: string }) {
  const frame = useFrame()
  return (
    <>
    <div style={{ position: 'absolute', left: 200, top: 300, width: 100, height: 100, background: '#f00' }} />
    <div style={{ position: 'absolute', left: 40, top: 40, fontSize: 120, color: 'white', fontFamily: 'sans-serif' }}>
      {label}
      {frame}
    </div>
    </>
  )
}
"#;

async fn wait(core: &Core, id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let j = core.get(&format!("/api/jobs/{id}")).await.json();
        if matches!(j["state"].as_str(), Some("done" | "failed" | "cancelled")) {
            return j;
        }
        assert!(Instant::now() < deadline, "job timeout: {j}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A project (`내 프로젝트`) with clip c1 (asset av, `media/a.mp4`) at 30..60 on V1.
async fn boot() -> (Core, PathBuf, String, String) {
    let core = Core::boot().await;
    let (dir, seq, v1) = core.with_project().await;
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "addItem", "sequence": seq, "track": v1, "item": {
                "id": "c1", "type": "clip", "start": 30, "asset": "av", "in": 10, "out": 40, "volumeDb": 0, "transform": transform()
            } }] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    (core, dir, seq, v1)
}

fn file_path_of(url: &str) -> PathBuf {
    let rest = url.strip_prefix("file://").expect("file url");
    let decoded = percent_encoding::percent_decode_str(rest)
        .decode_utf8()
        .unwrap()
        .into_owned();
    // `/C:/x` on Windows.
    let p = if cfg!(windows) {
        decoded.trim_start_matches('/').to_string()
    } else {
        decoded
    };
    PathBuf::from(p)
}

#[tokio::test(flavor = "multi_thread")]
async fn returns_a_job_that_writes_the_otio_file_a_second_export_never_overwrites() {
    let (core, dir, _, _) = boot().await;
    let out = dir.join("exports").join("cut.otio");
    let a = core.post("/api/export-otio", json!({ "path": out })).await;
    assert_eq!(a.status, 200, "{}", a.text());
    assert_eq!(a.json()["kind"], "export-otio");
    assert_eq!(a.json()["gpu"], true);
    let ja = wait(&core, a.json()["id"].as_str().unwrap()).await;
    assert_eq!(ja["state"], "done", "{}", ja["error"]);
    assert_eq!(ja["result"], out.to_string_lossy().as_ref());
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.ends_with("}\n") && text.contains("\n  \"OTIO_SCHEMA\""));
    let otio: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(otio["OTIO_SCHEMA"], "Timeline.1");
    let kids = &otio["tracks"]["children"][0]["children"];
    assert_eq!(kids[0]["OTIO_SCHEMA"], "Gap.1");
    let url = kids[1]["media_reference"]["target_url"].as_str().unwrap();
    assert!(
        url.starts_with("file:///") && url.ends_with("media/a.mp4"),
        "{url}"
    );
    assert_eq!(file_path_of(url), dir.join("media").join("a.mp4"));

    let b = core.post("/api/export-otio", json!({ "path": out })).await;
    let jb = wait(&core, b.json()["id"].as_str().unwrap()).await;
    assert_eq!(jb["state"], "done", "{}", jb["error"]);
    assert_eq!(
        jb["result"],
        dir.join("exports")
            .join("cut-2.otio")
            .to_string_lossy()
            .as_ref()
    );
    assert!(out.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_an_unknown_sequence_with_404_and_a_missing_path_with_400() {
    let (core, _, _, _) = boot().await;
    assert_eq!(
        core.post(
            "/api/export-otio",
            json!({ "path": "x.otio", "sequence": "nope" })
        )
        .await
        .status,
        404
    );
    let missing = core.post("/api/export-otio", json!({})).await;
    assert_eq!(missing.status, 400);
    assert_eq!(missing.json()["error"]["message"], "path: Required");
}

#[tokio::test(flavor = "multi_thread")]
async fn renders_the_scene_to_a_cached_mov_and_references_it() {
    let (core, dir, seq, v1) = boot().await;
    std::fs::create_dir_all(dir.join("scenes")).unwrap();
    std::fs::write(dir.join("scenes").join("counter.tsx"), COUNTER).unwrap();
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "addItem", "sequence": seq, "track": v1, "item": {
                "id": "s1", "type": "scene", "start": 0, "src": "scenes/counter.tsx", "duration": 10, "props": {}, "transform": transform()
            } }] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = core
        .post("/api/export-otio", json!({ "path": "scene.otio" }))
        .await;
    let j = wait(&core, j.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{}", j["error"]);
    let written = PathBuf::from(j["result"].as_str().unwrap());
    assert_eq!(written, dir.join("scene.otio"));
    let otio: Value = serde_json::from_str(&std::fs::read_to_string(&written).unwrap()).unwrap();
    let clip = otio["tracks"]["children"][0]["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["OTIO_SCHEMA"] == "Clip.1" && c["metadata"]["ovs"]["item"] == "s1")
        .unwrap()
        .clone();
    let url = clip["media_reference"]["target_url"].as_str().unwrap();
    let re_ok = url.contains("cache/scenes/") && url.ends_with(".mov");
    assert!(re_ok, "{url}");
    assert!(file_path_of(url).exists(), "{url}");
}

fn item(v: Value) -> Item {
    serde_json::from_value(v).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn renders_scenes_on_muted_tracks_also_inside_a_nested_sequence() {
    let tmp = Tmp::new("ovs-muted-");
    let dir = tmp.path().join("무음 muted");
    std::fs::create_dir_all(dir.join("scenes")).unwrap();
    std::fs::write(dir.join("scenes").join("counter.tsx"), COUNTER).unwrap();
    let (project, mut sequence) = create_project(
        "M",
        CreateProjectOpts {
            width: Some(320),
            height: Some(180),
            ..Default::default()
        },
    );
    let scene = |id: &str| {
        item(
            json!({ "id": id, "type": "scene", "start": 0, "version": 1, "src": "scenes/counter.tsx", "duration": 5, "props": {}, "transform": transform() }),
        )
    };
    sequence.tracks[0].muted = true;
    sequence.tracks[0].items.push(scene("s1"));
    let inner: Sequence = serde_json::from_value(json!({
        "id": "q2", "name": "Inner", "markers": [], "comments": [],
        "tracks": [{ "id": "ti", "kind": "video", "name": "V1", "muted": true, "items": [] }]
    }))
    .unwrap();
    let mut inner = inner;
    inner.tracks[0].items.push(scene("s2"));
    sequence.tracks[1].items.push(item(
        json!({ "id": "n1", "type": "sequence", "start": 0, "version": 1, "sequence": "q2", "in": 0, "out": 5 }),
    ));
    let main = sequence.id.clone();
    let state = Arc::new(State::new(project, vec![sequence, inner]));
    let progress = Arc::new(std::sync::Mutex::new(Vec::<f64>::new()));
    let p2 = progress.clone();
    let out = export_otio(ExportOtioOpts {
        project_dir: dir.clone(),
        state: state.clone(),
        sequence_id: main,
        out: PathBuf::from("muted.otio"),
        runtime_js: ovs_core::resolve_scene_runtime(),
        cancel: None,
        on_progress: Some(Arc::new(move |f| p2.lock().unwrap().push(f))),
    })
    .await
    .unwrap();
    assert_eq!(out, dir.join("muted.otio"));
    let otio: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let tracks = &otio["tracks"]["children"];
    assert_eq!(tracks[0]["enabled"], false);
    let mov = |v: &Value| {
        let u = v["media_reference"]["target_url"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(u.ends_with(".mov"), "{u}");
        assert!(file_path_of(&u).exists(), "{u}");
    };
    mov(&tracks[0]["children"][0]);
    mov(&tracks[1]["children"][0]["children"][0]["children"][0]);
    let p = progress.lock().unwrap().clone();
    assert_eq!(p.last(), Some(&1.0));
    assert!(p.windows(2).all(|w| w[0] <= w[1]), "{p:?}");
    // An unknown sequence is refused before anything is rendered.
    let bad = export_otio(ExportOtioOpts {
        project_dir: dir.clone(),
        state,
        sequence_id: "nope".into(),
        out: PathBuf::from("x.otio"),
        runtime_js: ovs_core::resolve_scene_runtime(),
        cancel: None,
        on_progress: None,
    })
    .await;
    assert_eq!(bad.unwrap_err().to_string(), "sequence nope not found");
}
