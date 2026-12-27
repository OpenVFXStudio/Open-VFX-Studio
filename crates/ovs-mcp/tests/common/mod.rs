#![allow(dead_code)]
// MCP logging is SEP-2577-deprecated in rmcp 3; the pending_edits notification still uses it.
#![allow(deprecated)]
//! Harness: an in-process core on port 0 with its own OVS home (so tests run in parallel), a raw API helper, and an
//! rmcp client connected to an [`OvsMcp`] over an in-memory duplex (the `InMemoryTransport` of the TS tests).
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ovs_core::{CoreHandle, CoreOpts, start_core};
use ovs_mcp::{ConnectOpts, McpOpts, OvsMcp};
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, CustomNotification, Implementation,
    LoggingMessageNotificationParam,
};
use rmcp::service::{NotificationContext, RunningService};
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{Map, Value, json};

/// A temp folder removed on drop; the name has a space and Korean (Review Focus 2).
pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(prefix: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!(
            "{prefix}{} 홈-{:08x}",
            std::process::id(),
            fastrand_u32()
        ));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

fn fastrand_u32() -> u32 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(std::time::SystemTime::now()) as u32
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn human() -> Value {
    json!({"kind": "human", "name": "josh"})
}

pub fn transform() -> Value {
    json!({"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1})
}

pub fn asset() -> Value {
    json!({"id": "av", "path": "media/a.mp4", "kind": "video", "durationFrames": 1000, "srcFps": 30, "width": 640,
        "height": 360, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}})
}

pub fn clip(id: &str, start: i64, len: i64) -> Value {
    json!({"id": id, "type": "clip", "start": start, "asset": "av", "in": 0, "out": len, "volumeDb": 0,
        "transform": transform()})
}

/// No test asks a real server.
struct Offline;

impl ovs_core::agent_install::Fetch for Offline {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(format!("offline: {url}")))
    }
}

/// Z-Image Turbo in the list of the home `home`, as the collection brings it.
fn put_z_image(home: &Path) {
    let to = home.join("registry/recipes/z-image-turbo");
    std::fs::create_dir_all(&to).unwrap();
    let from =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ovs-core/tests/fixtures/z-image-turbo");
    for f in ["recipe.json", "family.json", "family.py"] {
        std::fs::copy(from.join(f), to.join(f)).unwrap();
    }
}

pub async fn core_in(home: &Path, project_dir: Option<PathBuf>) -> CoreHandle {
    put_z_image(home);
    let home = home.to_path_buf();
    let opts = tokio::task::spawn_blocking(move || {
        use ovs_core::server::{resolve_engine, resolve_families, resolve_recipes};
        let models = ovs_core::models::Models::new(
            resolve_recipes(),
            resolve_engine(),
            home.clone(),
            ovs_core::process::real_spawner(),
            Arc::new(Offline),
            None,
        )
        .with_families_dir(resolve_families());
        let models = Arc::new(models);
        CoreOpts {
            port: Some(0),
            ovs_home: Some(home),
            project_dir,
            models: Some(models),
            ..CoreOpts::default()
        }
    })
    .await
    .unwrap();
    start_core(opts).await.unwrap()
}

/// `(status, json)` of an authenticated `/api` call.
pub async fn api(core: &CoreHandle, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    api_at(core.port, &core.token, method, path, body).await
}

pub async fn api_at(
    port: u16,
    token: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let c = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut r = c
        .request(
            reqwest::Method::from_bytes(method.as_bytes()).unwrap(),
            format!("http://127.0.0.1:{port}{path}"),
        )
        .header("authorization", format!("Bearer {token}"));
    if let Some(b) = body {
        r = r
            .header("content-type", "application/json")
            .body(b.to_string());
    }
    let res = r.send().await.unwrap();
    let status = res.status().as_u16();
    let bytes = res.bytes().await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[derive(Clone)]
pub struct LogClient {
    pub name: String,
    pub logs: Arc<Mutex<Vec<String>>>,
    /// `(method, params)` of every custom notification (e.g. `notifications/claude/channel`).
    pub custom: Arc<Mutex<Vec<(String, Value)>>>,
}

impl ClientHandler for LogClient {
    #[allow(deprecated)]
    async fn on_logging_message(
        &self,
        params: LoggingMessageNotificationParam,
        _c: NotificationContext<RoleClient>,
    ) {
        let text = match params.data {
            Value::String(s) => s,
            other => other.to_string(),
        };
        self.logs.lock().unwrap().push(text);
    }

    async fn on_custom_notification(
        &self,
        n: CustomNotification,
        _c: NotificationContext<RoleClient>,
    ) {
        let params = n.params.unwrap_or(Value::Null);
        self.custom.lock().unwrap().push((n.method, params));
    }

    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new(self.name.clone(), "1.0.0"),
        )
    }
}

pub struct Mcp {
    pub client: RunningService<RoleClient, LogClient>,
    pub server: OvsMcp,
    pub logs: Arc<Mutex<Vec<String>>>,
    pub custom: Arc<Mutex<Vec<(String, Value)>>>,
}

pub struct Out {
    pub is_error: bool,
    pub text: String,
    pub content: Vec<Value>,
}

impl Out {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.text))
    }
}

impl Mcp {
    pub async fn connect(name: &str, opts: McpOpts) -> Mcp {
        let (a, b) = tokio::io::duplex(1 << 20);
        let server = OvsMcp::new(opts);
        let s = server.clone();
        tokio::spawn(async move {
            if let Ok(r) = s.service().serve(b).await {
                let _ = r.waiting().await;
            }
        });
        let logs = Arc::new(Mutex::new(Vec::new()));
        let custom = Arc::new(Mutex::new(Vec::new()));
        let client = LogClient {
            name: name.into(),
            logs: logs.clone(),
            custom: custom.clone(),
        }
        .serve(a)
        .await
        .unwrap();
        Mcp {
            client,
            server,
            logs,
            custom,
        }
    }

    pub async fn tool(&self, name: &str, args: Value) -> Out {
        let mut p = CallToolRequestParams::new(name.to_string());
        if let Value::Object(m) = args {
            p.arguments = Some(m);
        } else {
            p.arguments = Some(Map::new());
        }
        let r = self.client.call_tool(p).await.unwrap();
        let content: Vec<Value> = r
            .content
            .iter()
            .map(|c| serde_json::to_value(c).unwrap())
            .collect();
        let text = content
            .iter()
            .find(|c| c["type"] == "text")
            .and_then(|c| c["text"].as_str())
            .unwrap_or_default()
            .to_string();
        Out {
            is_error: r.is_error == Some(true),
            text,
            content,
        }
    }

    pub fn logs(&self) -> Vec<String> {
        self.logs.lock().unwrap().clone()
    }

    pub fn custom(&self) -> Vec<(String, Value)> {
        self.custom.lock().unwrap().clone()
    }

    pub async fn close(self) {
        let _ = self.client.cancel().await;
        self.server.close().await;
    }
}

/// A core with a project (`proj` under a temp dir), the placeholder asset `av`, and an MCP client named `name`.
pub struct Setup {
    pub home: Tmp,
    pub root: Tmp,
    pub core: Option<CoreHandle>,
    pub dir: PathBuf,
    pub seq: String,
    pub v1: String,
    pub mcp: Mcp,
}

impl Setup {
    pub fn core(&self) -> &CoreHandle {
        self.core.as_ref().unwrap()
    }

    pub async fn api(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        api(self.core(), method, path, body).await
    }

    pub async fn tool(&self, name: &str, args: Value) -> Out {
        self.mcp.tool(name, args).await
    }

    pub async fn items(&self, track: &str) -> Vec<Value> {
        let (_, seq) = self
            .api("GET", &format!("/api/sequence/{}", self.seq), None)
            .await;
        seq["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == track)
            .unwrap()["items"]
            .as_array()
            .unwrap()
            .clone()
    }

    pub async fn close(mut self) {
        if let Some(c) = self.core.take() {
            let _ = c.shutdown().await;
        }
    }
}

pub fn opts_for(home: &Path) -> McpOpts {
    McpOpts {
        connect: ConnectOpts {
            home: Some(home.to_path_buf()),
            timeout: Some(Duration::from_secs(5)),
            interval: Some(Duration::from_millis(20)),
            ..Default::default()
        },
        in_app: false,
    }
}

pub async fn setup(name: &str) -> Setup {
    let home = Tmp::new("ovs-home-");
    let root = Tmp::new("ovs-mcp-");
    let core = core_in(home.path(), None).await;
    let dir = root.path().join("proj");
    let (s, b) = api(
        &core,
        "POST",
        "/api/project/create",
        Some(json!({"dir": dir.to_string_lossy(), "name": "T"})),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    let (s, b) = api(
        &core,
        "POST",
        "/api/ops",
        Some(json!({"actor": human(), "ops": [{"op": "addAsset", "asset": asset()}]})),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    let (_, p) = api(&core, "GET", "/api/project", None).await;
    let seq = p["project"]["mainSequence"].as_str().unwrap().to_string();
    let (_, sq) = api(&core, "GET", &format!("/api/sequence/{seq}"), None).await;
    let v1 = sq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mcp = Mcp::connect(name, opts_for(home.path())).await;
    Setup {
        home,
        root,
        core: Some(core),
        dir,
        seq,
        v1,
        mcp,
    }
}

pub async fn until<T>(what: &str, ms: u64, mut f: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
    loop {
        if let Some(v) = f().await {
            return v;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("timed out waiting for {what}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The `tools/list` result exactly as it goes over the wire: raw JSON-RPC lines over a duplex to the server, the way
/// the TS capture was taken (protocol 2025-06-18).
pub async fn raw_tools_list(opts: McpOpts) -> Value {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (a, b) = tokio::io::duplex(1 << 20);
    let server = OvsMcp::new(opts);
    tokio::spawn(async move {
        if let Ok(r) = server.service().serve(b).await {
            let _ = r.waiting().await;
        }
    });
    let (read, mut write) = tokio::io::split(a);
    let mut lines = BufReader::new(read).lines();
    let mut send = async |v: Value| {
        write.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    };
    send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18",
        "capabilities": {}, "clientInfo": {"name": "cap", "version": "1"}}}))
    .await;
    send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})).await;
    loop {
        let line = lines.next_line().await.unwrap().expect("a reply");
        let m: Value = serde_json::from_str(&line).unwrap();
        if m["id"] == 2 {
            return m["result"].clone();
        }
    }
}
