//! The style tools end to end: a `ToolSession` (what an agent calls) against a real core over HTTP, with a real
//! picture on disk. Create a style with a `{path}` picture, read it back with its picture as an image (made small by
//! ffmpeg, so this needs `OVS_FFMPEG`), edit it keeping the picture as `{file}`, use it and stop using it; the open
//! project's pin is checked after each step. Paths and names carry spaces and Korean.
use crate::common;

use base64::Engine;
use common::*;
use ovs_tools::{CallToolResult, ClientError, ToolSession};
use serde_json::{Map, Value, json};

/// The booted core as an agent's tools reach it: every request with the API token, over HTTP.
#[derive(Clone)]
struct Http {
    port: u16,
    token: String,
}

impl Http {
    async fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Resp {
        let bearer = format!("Bearer {}", self.token);
        let bytes = body.map(|v| v.to_string().into_bytes());
        http(
            self.port,
            method,
            path,
            &[("authorization", &bearer)],
            bytes.as_deref(),
        )
        .await
    }
}

impl ovs_tools::Core for Http {
    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        let r = self.send(method, path, body).await;
        if !(200..300).contains(&r.status) {
            return Err(ClientError::Core(ovs_tools::to_error(r.status, &r.body)));
        }
        serde_json::from_slice(&r.body).map_err(|e| ClientError::Other(e.to_string()))
    }

    async fn bytes(&self, path: &str) -> Result<Vec<u8>, ClientError> {
        let r = self.send("GET", path, None).await;
        if !(200..300).contains(&r.status) {
            return Err(ClientError::Core(ovs_tools::to_error(r.status, &r.body)));
        }
        Ok(r.body)
    }

    async fn frame(
        &self,
        _sequence: Option<&str>,
        _at: i64,
        _width: Option<u32>,
    ) -> Result<Vec<u8>, ClientError> {
        Err(ClientError::Other("no frames in this test".into()))
    }

    fn control_owner(&self) -> Option<String> {
        None
    }

    fn set_control_owner(&self, _owner: Option<String>) {}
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

/// The first block as JSON, after checking the call was not refused.
fn ok(r: &CallToolResult) -> Value {
    assert_ne!(r.is_error, Some(true), "{}", text_of(r));
    serde_json::from_str(&r.content[0].as_text().unwrap().text).unwrap()
}

async fn pin(core: &Core) -> Value {
    core.get("/api/project").await.json()["project"]["stylePin"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn create_read_edit_use_and_stop_using_a_style_through_the_tools() {
    let core = Core::boot().await;
    let dir = core.tmp.path().join("내 영상 프로젝트");
    let r = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "영상 Test" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // A real 600×300 PNG in a folder with a space and Korean.
    let pictures = core.tmp.path().join("참고 그림");
    std::fs::create_dir_all(&pictures).unwrap();
    let look = pictures.join("네온 거리 1.png");
    let made =
        std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg("color=c=magenta:s=600x300")
            .args(["-frames:v", "1"])
            .arg(&look)
            .status()
            .unwrap();
    assert!(made.success());

    let c = Http {
        port: core.port,
        token: core.token.clone(),
    };
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));

    // create_style with a picture on disk.
    let r = s
        .call(
            &c,
            "create_style",
            args(json!({
                "name": "네온 Neon", "doc": "# Look\nNeon lights on wet streets.",
                "description": "bright city nights", "words": {"look": "neon, wet streets"},
                "refs": [{"path": look, "kind": "look", "label": "거리"}],
            })),
        )
        .await;
    let v = ok(&r);
    let id = v["id"].as_str().unwrap().to_string();
    assert_eq!(v["version"], 1);
    assert_eq!(pin(&core).await, Value::Null, "saving pins nothing");
    let stored = core.get(&format!("/api/styles/{id}")).await.json();
    let file = stored["refs"][0]["file"].as_str().unwrap().to_string();
    assert!(file.ends_with(".png"), "{file}");

    // list_styles({style}): the record, then the picture as an image at most 512 px.
    let r = s
        .call(&c, "list_styles", args(json!({ "style": "네온 Neon" })))
        .await;
    let v = ok(&r);
    assert_eq!(v["id"], json!(id));
    assert_eq!(v["doc"], "# Look\nNeon lights on wet streets.");
    let image = r
        .content
        .iter()
        .find_map(|b| b.as_image().cloned())
        .unwrap_or_else(|| panic!("no image block: {}", text_of(&r)));
    assert_eq!(image.mime_type, "image/png");
    let png = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let n = |i: usize| u32::from_be_bytes([png[i], png[i + 1], png[i + 2], png[i + 3]]);
    assert_eq!((n(16), n(20)), (512, 256));
    assert_eq!(pin(&core).await, Value::Null);

    // edit_style keeping the picture as {file}.
    let r = s
        .call(
            &c,
            "edit_style",
            args(json!({
                "style": id, "doc": "# Look\nNeon, brighter.", "change": "brighter, as the user asked",
                "refs": [{"file": file, "kind": "look", "label": "거리"}],
            })),
        )
        .await;
    let v = ok(&r);
    assert_eq!(v["version"], 2);
    let stored = core.get(&format!("/api/styles/{id}")).await.json();
    assert_eq!(stored["doc"], "# Look\nNeon, brighter.");
    assert_eq!(stored["refs"][0]["file"], json!(file));
    assert_eq!(stored["by"]["kind"], "agent");
    assert_eq!(pin(&core).await, Value::Null, "an edit pins nothing");

    // use_style pins the newest version; use_style(null) stops.
    let r = s
        .call(&c, "use_style", args(json!({ "style": "네온 Neon" })))
        .await;
    assert_ne!(r.is_error, Some(true), "{}", text_of(&r));
    assert_eq!(pin(&core).await, json!({"id": id, "version": 2}));
    let r = s
        .call(&c, "use_style", args(json!({ "style": null })))
        .await;
    assert_ne!(r.is_error, Some(true), "{}", text_of(&r));
    assert_eq!(pin(&core).await, Value::Null);
}
