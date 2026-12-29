#![allow(dead_code)]
//! Test harness: a started core on port 0 with a temp OVS home, and a raw HTTP/1.1 client (exact paths and Host
//! headers: no URL normalization, so `/%61pi/...` and `/media/asset/..` reach the server as written).
pub mod fake_agent;

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use ovs_core::{CoreHandle, CoreOpts, resolve_scene_runtime, start_core};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// The PC with an NVIDIA card that the model tests play: one with this system, but on a Mac, which never has such a card,
/// one with Windows. Folders and programs stay this system's own.
pub fn nvidia_pc() -> ovs_core::models::sysinfo::Place {
    use ovs_core::models::sysinfo::Place;
    if cfg!(target_os = "macos") {
        Place::WINDOWS
    } else {
        Place::HERE
    }
}

/// The models of [`nvidia_pc`]. (A `gpu` of `None` is asked for as there: `nvidia-smi`, through the spawner.)
pub fn models(
    recipes_dir: PathBuf,
    engine_src: PathBuf,
    home: PathBuf,
    spawner: std::sync::Arc<dyn ovs_core::process::Spawner>,
    fetch: std::sync::Arc<dyn ovs_core::agent_install::Fetch>,
    gpu: Option<ovs_core::models::gpu::Gpu>,
) -> ovs_core::models::Models {
    let m = ovs_core::models::Models::new(recipes_dir, engine_src, home, spawner, fetch, gpu);
    m.play_for_tests(nvidia_pc());
    m
}

/// Z-Image Turbo in the list of the home `home`, as the collection brings it: a real model with a family.
pub fn put_z_image(home: &Path) {
    let to = home.join("registry").join("recipes").join("z-image-turbo");
    std::fs::create_dir_all(&to).unwrap();
    let from = repo_root().join("crates/ovs-core/tests/fixtures/z-image-turbo");
    for f in ["recipe.json", "family.json", "family.py"] {
        std::fs::copy(from.join(f), to.join(f)).unwrap();
    }
}

/// A temp folder removed on drop.
pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(prefix: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!(
            "{prefix}{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(&d).unwrap();
        // By its own name: a Mac's temp folder is under `/var`, a link to `/private/var`, which is what OVS keeps of a
        // folder that was chosen. (Windows' answer has a prefix of its own.)
        Tmp(if cfg!(windows) {
            d
        } else {
            d.canonicalize().unwrap()
        })
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The user lets agents install without asking (Settings › Models).
pub async fn let_agents_install(core: &Core) {
    let on = json!({ "installWithoutAsking": true });
    let r = core.api("PUT", "/api/settings", Some(on)).await;
    assert_eq!(r.status, 200, "{}", r.text());
}

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

pub fn fixtures() -> PathBuf {
    repo_root().join("tests").join("fixtures")
}

#[derive(Debug)]
pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(
            std::str::from_utf8(&b[..i])
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .trim(),
            16,
        )
        .unwrap_or(0);
        if n == 0 {
            break;
        }
        out.extend_from_slice(&b[i + 2..i + 2 + n]);
        b = &b[i + 2 + n + 2..];
    }
    out
}

/// One request on a fresh connection. A `host` header in `headers` replaces the default `127.0.0.1:<port>`.
pub async fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Resp {
    let mut req = format!("{method} {path} HTTP/1.1\r\nconnection: close\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req.push_str(&format!("host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!(
            "content-type: application/json\r\ncontent-length: {}\r\n",
            b.len()
        ));
    } else if method != "GET" {
        req.push_str("content-length: 0\r\n");
    }
    req.push_str("\r\n");
    exchange(port, req, body.unwrap_or_default()).await
}

/// A request with exactly the given headers (plus Host, unless given, and `connection: close`) and body bytes.
pub async fn http_raw(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Resp {
    let mut req = format!("{method} {path} HTTP/1.1\r\nconnection: close\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req.push_str(&format!("host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    exchange(port, req, body).await
}

/// Writes the request (a server that answers early may stop reading: write errors are ignored) and reads the
/// response until the server closes.
async fn exchange(port: u16, head: String, body: &[u8]) -> Resp {
    let s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (mut rd, mut wr) = s.into_split();
    // What comes after a server has answered the head alone and closed resets the connection, and Windows then drops
    // the answer: a small body goes with the head in one piece, a large one after a wait for such an answer.
    let (first, rest) = if body.len() > 1 << 20 {
        (head.into_bytes(), body.to_vec())
    } else {
        ([head.as_bytes(), body].concat(), vec![])
    };
    let _ = wr.write_all(&first).await;
    if !rest.is_empty() {
        let _ = tokio::time::timeout(Duration::from_millis(500), rd.readable()).await;
    }
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    if let Ok(n) = rd.try_read(&mut chunk) {
        buf.extend_from_slice(&chunk[..n]);
    }
    let early = !buf.is_empty();
    let writer = tokio::spawn(async move {
        if !early {
            let _ = wr.write_all(&rest).await;
        }
        wr
    });
    loop {
        match rd.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    writer.abort();
    let split = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response head");
    let head = String::from_utf8_lossy(&buf[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let mut body = buf[split + 4..].to_vec();
    if headers
        .iter()
        .any(|(k, v)| k == "transfer-encoding" && v.contains("chunked"))
    {
        body = dechunk(&body);
    }
    Resp {
        status,
        headers,
        body,
    }
}

pub fn human() -> Value {
    json!({ "kind": "human", "name": "josh" })
}
pub fn agent() -> Value {
    json!({ "kind": "agent", "name": "claude" })
}

pub fn asset_json() -> Value {
    json!({
        "id": "av", "path": "media/a.mp4", "kind": "video", "durationFrames": 100_000, "srcFps": 30, "width": 640,
        "height": 360, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}
    })
}

pub fn transform() -> Value {
    json!({ "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 })
}

pub fn clip_op(seq: &str, track: &str, id: &str, start: i64, len: i64) -> Value {
    json!({
        "op": "addItem", "sequence": seq, "track": track,
        "item": { "id": id, "type": "clip", "start": start, "asset": "av", "in": 0, "out": len, "volumeDb": 0, "transform": transform() }
    })
}

pub struct Core {
    pub h: Option<CoreHandle>,
    pub port: u16,
    pub token: String,
    pub media_token: String,
    pub home: Tmp,
    pub tmp: Tmp,
}

#[derive(Default)]
pub struct Boot {
    pub studio_dist: Option<PathBuf>,
    pub project_dir: Option<PathBuf>,
    /// Default: `resolve_scene_runtime()`.
    pub scene_runtime: Option<PathBuf>,
    /// Starts background agents; default the real spawner.
    pub spawner: Option<std::sync::Arc<dyn ovs_core::Spawner>>,
    /// Prefix of the temp OVS home folder (default `ovs-home-`).
    pub home_prefix: Option<&'static str>,
    /// Finds Claude Code and Codex (default: none installed; tests never look at this computer's own).
    pub programs: Option<std::sync::Arc<dyn ovs_core::agent_link::program::Programs>>,
    /// The Node the scene packages use.
    pub node: Option<PathBuf>,
    /// The agents' keys (default: in memory; tests never touch the real keychain).
    pub secrets: Option<std::sync::Arc<dyn ovs_core::secrets::Secrets>>,
    /// An existing OVS home (a "next launch" on the same home); default a new temp one.
    pub home: Option<Tmp>,
    /// The generator (default: the workspace recipes, nothing installed, real downloads never started by tests).
    pub models: Option<std::sync::Arc<ovs_core::models::Models>>,
    /// Reads Hugging Face with a bearer (default: real HTTPS).
    pub fetch: Option<std::sync::Arc<dyn ovs_core::agent_install::Fetch>>,
    /// OVS's playbooks folder (built-in effects; default the workspace's).
    pub playbooks: Option<PathBuf>,
    /// When the pictures for the home screen are made.
    pub pictures: Option<ovs_core::home_pictures::Pace>,
}

/// The home whose agent settings (`.claude.json`, `.codex`) this core writes.
pub fn agents_home(core: &Core) -> PathBuf {
    core.home.path().join("agents-home")
}

impl Core {
    pub async fn boot() -> Core {
        Self::boot_with(Boot {
            studio_dist: None,
            project_dir: None,
            ..Default::default()
        })
        .await
    }

    pub async fn boot_with(b: Boot) -> Core {
        let home = b
            .home
            .unwrap_or_else(|| Tmp::new(b.home_prefix.unwrap_or("ovs-home-")));
        let h = start_core(CoreOpts {
            port: Some(0),
            project_dir: b.project_dir,
            studio_dist: b.studio_dist,
            scene_runtime: b.scene_runtime.unwrap_or_else(resolve_scene_runtime),
            ovs_home: Some(home.path().to_path_buf()),
            spawner: b.spawner,
            // Never the user's own agents' settings.
            agents_home: Some(home.path().join("agents-home")),
            programs: Some(
                b.programs
                    .unwrap_or_else(|| std::sync::Arc::new(fake_agent::FakePrograms::default())),
            ),
            node: b.node,
            secrets: Some(b.secrets.unwrap_or_else(|| {
                std::sync::Arc::new(ovs_core::secrets::MemorySecrets::default())
            })),
            crash_reports: false,
            models: b.models,
            fetch: b.fetch,
            playbooks: b.playbooks,
            pictures: b.pictures,
        })
        .await
        .unwrap();
        Core {
            port: h.port,
            token: h.token.clone(),
            media_token: h.media_token.clone(),
            h: Some(h),
            home,
            tmp: Tmp::new("ovs-core-"),
        }
    }

    pub fn handle(&self) -> &CoreHandle {
        self.h.as_ref().unwrap()
    }

    pub async fn close(&mut self) {
        if let Some(h) = self.h.take() {
            h.shutdown().await.unwrap();
        }
    }

    pub async fn raw(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Resp {
        let b = body.map(|v| serde_json::to_vec(v).unwrap());
        http(self.port, method, path, headers, b.as_deref()).await
    }

    /// /api with the Bearer API token; /media with the media token (?mt=), per R25.
    pub async fn api(&self, method: &str, path: &str, body: Option<Value>) -> Resp {
        if path.starts_with("/media/") {
            let sep = if path.contains('?') { '&' } else { '?' };
            let p = format!("{path}{sep}mt={}", self.media_token);
            return self.raw(method, &p, &[], body.as_ref()).await;
        }
        let bearer = format!("Bearer {}", self.token);
        self.raw(method, path, &[("authorization", &bearer)], body.as_ref())
            .await
    }

    pub async fn get(&self, path: &str) -> Resp {
        self.api("GET", path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Resp {
        self.api("POST", path, Some(body)).await
    }

    /// Creates a project (in a folder named `내 프로젝트`) with one video asset; returns (dir, seq id, V1 id).
    pub async fn with_project(&self) -> (PathBuf, String, String) {
        let dir = self
            .tmp
            .path()
            .join(format!("{:06x}", fastrand::u32(..0xffffff)))
            .join("내 프로젝트");
        let c = self
            .post("/api/project/create", json!({ "dir": dir, "name": "Test" }))
            .await;
        assert_eq!(c.status, 200, "{}", c.text());
        let p = self.get("/api/project").await.json();
        let seq = p["project"]["mainSequence"].as_str().unwrap().to_string();
        let s = self.get(&format!("/api/sequence/{seq}")).await.json();
        let v1 = s["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["kind"] == "video")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let a = self
            .post(
                "/api/ops",
                json!({ "actor": human(), "ops": [{ "op": "addAsset", "asset": asset_json() }] }),
            )
            .await;
        assert_eq!(a.status, 200, "{}", a.text());
        (dir, seq, v1)
    }

    pub async fn ws(&self, path: &str) -> Result<Ws, u16> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let url = format!("ws://127.0.0.1:{}{path}", self.port);
        let req = url.into_client_request().unwrap();
        match tokio_tungstenite::client_async(req, stream).await {
            Ok((ws, resp)) => {
                assert_eq!(resp.status().as_u16(), 101);
                Ok(Ws { ws })
            }
            Err(tokio_tungstenite::tungstenite::Error::Http(r)) => Err(r.status().as_u16()),
            Err(e) => panic!("ws: {e}"),
        }
    }

    pub async fn events(&self) -> Ws {
        self.ws(&format!("/api/events?token={}", self.token))
            .await
            .expect("ws open")
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // Tests call close() when they check shutdown; otherwise dropping the handle stops serving.
        self.h.take();
    }
}

pub struct Ws {
    pub ws: tokio_tungstenite::WebSocketStream<TcpStream>,
}

impl Ws {
    /// The next event matching `f` (10 s timeout).
    pub async fn wait_for(&mut self, f: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let m = tokio::time::timeout_at(deadline, self.ws.next())
                .await
                .expect("timed out waiting for an event")
                .expect("ws ended")
                .expect("ws error");
            if let Message::Text(t) = m {
                let v: Value = serde_json::from_str(t.as_str()).unwrap();
                if f(&v) {
                    return v;
                }
            }
        }
    }

    /// Every event that arrives within `ms`.
    pub async fn collect(&mut self, ms: u64) -> Vec<Value> {
        let mut out = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
        while let Ok(Some(Ok(m))) = tokio::time::timeout_at(deadline, self.ws.next()).await {
            if let Message::Text(t) = m {
                out.push(serde_json::from_str(t.as_str()).unwrap());
            }
        }
        out
    }
}

pub fn items_of(seq: &Value) -> Vec<Value> {
    seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["items"].as_array().unwrap().clone())
        .collect()
}

pub fn ids_of(seq: &Value) -> Vec<String> {
    items_of(seq)
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

pub fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

// --- fake child processes (agents) --------------------------------------------------------------------------

/// One spawn seen by [`FakeSpawner`]: what was asked for, and handles to drive the fake child.
pub struct FakeCall {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    stdout: tokio::sync::Mutex<Option<tokio::io::DuplexStream>>,
    stderr: tokio::sync::Mutex<Option<tokio::io::DuplexStream>>,
    exit: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<Option<i32>>>>,
    pub killed: std::sync::atomic::AtomicBool,
}

impl FakeCall {
    pub async fn write_stdout(&self, s: &str) {
        if let Some(w) = self.stdout.lock().await.as_mut() {
            w.write_all(s.as_bytes()).await.unwrap();
        }
    }
    pub async fn write_stderr(&self, s: &str) {
        if let Some(w) = self.stderr.lock().await.as_mut() {
            w.write_all(s.as_bytes()).await.unwrap();
        }
    }
    /// Ends the output streams, then exits with `code` a moment later (like the TS FakeChild).
    pub async fn finish(&self, code: i32) {
        self.stdout.lock().await.take();
        self.stderr.lock().await.take();
        tokio::time::sleep(Duration::from_millis(5)).await;
        if let Some(tx) = self.exit.lock().unwrap().take() {
            let _ = tx.send(Some(code));
        }
    }
}

struct FakeChild {
    call: std::sync::Arc<FakeCall>,
    rx: Option<tokio::sync::oneshot::Receiver<Option<i32>>>,
}

impl ovs_core::process::ChildProc for FakeChild {
    fn wait(&mut self) -> ovs_core::process::BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move {
            match self.rx.take() {
                Some(rx) => Ok(rx.await.unwrap_or(None)),
                None => Ok(None),
            }
        })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        self.call
            .killed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut g) = self.call.stdout.try_lock() {
            g.take();
        }
        if let Ok(mut g) = self.call.stderr.try_lock() {
            g.take();
        }
        if let Some(tx) = self.call.exit.lock().unwrap().take() {
            let _ = tx.send(None);
        }
        Ok(())
    }
}

/// Records every spawn and hands back a child the test drives (stdout/stderr lines, exit code).
#[derive(Default)]
pub struct FakeSpawner {
    pub calls: std::sync::Mutex<Vec<std::sync::Arc<FakeCall>>>,
}

impl FakeSpawner {
    pub fn new() -> std::sync::Arc<FakeSpawner> {
        std::sync::Arc::new(FakeSpawner::default())
    }
    pub fn calls(&self) -> Vec<std::sync::Arc<FakeCall>> {
        self.calls.lock().unwrap().clone()
    }
    /// Waits until `n` spawns happened; returns them.
    pub async fn wait_calls(&self, n: usize) -> Vec<std::sync::Arc<FakeCall>> {
        until("the spawn", || self.calls().len() >= n).await;
        self.calls()
    }
}

impl ovs_core::Spawner for FakeSpawner {
    fn spawn(&self, spec: &ovs_core::SpawnSpec) -> std::io::Result<ovs_core::process::Spawned> {
        let (out_w, out_r) = tokio::io::duplex(64 * 1024);
        let (err_w, err_r) = tokio::io::duplex(64 * 1024);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let call = std::sync::Arc::new(FakeCall {
            program: spec.program.to_string_lossy().into_owned(),
            args: spec
                .args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
            cwd: spec.cwd.clone(),
            stdout: tokio::sync::Mutex::new(Some(out_w)),
            stderr: tokio::sync::Mutex::new(Some(err_w)),
            exit: std::sync::Mutex::new(Some(tx)),
            killed: std::sync::atomic::AtomicBool::new(false),
        });
        self.calls.lock().unwrap().push(call.clone());
        Ok(ovs_core::process::Spawned {
            stdin: None,
            stdout: Some(Box::new(out_r)),
            stderr: Some(Box::new(err_r)),
            child: Box::new(FakeChild { call, rx: Some(rx) }),
        })
    }
}

/// Polls `f` every 10 ms until it holds (10 s timeout).
pub async fn until(what: &str, f: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The comments of a sequence in the open project.
pub fn comments_of(core: &Core, seq: &str) -> Vec<ovs_project::Comment> {
    let (_, state) = core.handle().service().require().unwrap();
    state.sequences[seq].comments.clone()
}

pub fn status_of(core: &Core, seq: &str, id: &str) -> String {
    let c = comments_of(core, seq);
    let c = c.iter().find(|c| c.id == id).expect("comment");
    serde_json::to_value(c.status)
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

/// `node` must be on PATH for the fake agent scripts (P24: fail loudly).
pub fn node() -> PathBuf {
    which_node().expect("node must be on PATH for the fake agent tests")
}

fn which_node() -> Option<PathBuf> {
    ovs_core::process::resolve_program(std::ffi::OsStr::new("node"), None, None).ok()
}

/// The arguments of a `uv pip install` and, after them, the packages its `--requirement` file names (`torch==2.11.0+cu128`
/// and `torch`).
pub fn with_requirements(mut args: Vec<String>) -> Vec<String> {
    if let Some(at) = args.iter().position(|a| a == "--requirement") {
        let text = std::fs::read_to_string(&args[at + 1]).unwrap_or_default();
        for l in text.lines() {
            assert!(l.contains(" --hash=sha256:"), "{l}");
            let pin = l.split(' ').next().unwrap();
            args.push(pin.to_string());
            args.push(pin.split("==").next().unwrap().to_string());
        }
    }
    args
}

/// A job in every place of the GPU and the light lane, until it is let go: what is asked meanwhile waits in the queue.
pub struct Held(std::sync::Arc<tokio::sync::Semaphore>);

impl Held {
    pub fn let_go(self) {
        self.0.add_permits(3);
    }
}

fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let dest = to.join(e.file_name());
        if e.path().is_dir() {
            copy_folder(&e.path(), &dest);
        } else {
            // A file being written has a passing name.
            match std::fs::copy(e.path(), dest) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => panic!("{e}"),
                _ => {}
            }
        }
    }
}

impl Core {
    /// A run begun by `actor`.
    pub async fn run_of(&self, actor: Value) -> String {
        let ask = json!({ "actor": actor, "description": "a job" });
        let r = self.post("/api/runs", ask).await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()["id"].as_str().unwrap().to_string()
    }

    pub async fn end_run(&self, run: &str) {
        let r = self.post(&format!("/api/runs/{run}/end"), json!({})).await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    /// What came before is done first: an import's own work that ended while a copy of the project is made would be in one
    /// of the two only, which looks like a result that landed.
    pub async fn hold_the_queue(&self) -> Held {
        let mut left = Vec::new();
        for _ in 0..3000 {
            let all = self.get("/api/jobs").await.json()["jobs"].clone();
            left = (all.as_array().unwrap().iter())
                .filter(|j| j["state"] == "queued" || j["state"] == "running")
                .map(|j| j["label"].clone())
                .collect();
            if left.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(left.is_empty(), "still at work: {left:?}");
        let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
        for gpu in [true, false, false] {
            let gate = gate.clone();
            let held = move |_| async move {
                gate.acquire().await.unwrap().forget();
                Ok(Value::Null)
            };
            self.handle()
                .service()
                .jobs()
                .add(ovs_core::jobs::JobSpec::new("held", "Held", gpu, held));
        }
        Held(gate)
    }

    pub async fn open(&self, dir: &std::path::Path) {
        let r = self
            .post("/api/project/open", json!({ "dir": dir.to_string_lossy() }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    /// Opens a copy of the project in `dir`, which is open: the same clips and assets by the same ids in another
    /// folder, so nothing but the folder keeps the work of the one out of the other. Returns the copy's folder.
    pub async fn open_a_copy(&self, dir: &std::path::Path) -> PathBuf {
        // Opening writes what is not saved yet.
        self.open(dir).await;
        let copy = self.tmp.path().join("사본 copy");
        copy_folder(dir, &copy);
        self.open(&copy).await;
        copy
    }

    /// The open project and its sequences, as they are now. Without what OVS makes by itself of a file for the preview when a
    /// project opens (`import::make_missing_previews`): that is no result that landed.
    pub async fn contents(&self) -> Value {
        let mut p = self.get("/api/project").await.json()["project"].clone();
        for a in p["assets"].as_object_mut().unwrap().values_mut() {
            a["proxy"] = Value::Null;
            if let Some(meta) = a["meta"].as_object_mut() {
                for k in [
                    "thumbs",
                    "waveform",
                    "proxyHeight",
                    "proxyFps",
                    "proxyColour",
                ] {
                    meta.remove(k);
                }
            }
        }
        let main = p["mainSequence"].as_str().unwrap();
        let s = self.get(&format!("/api/sequence/{main}")).await.json();
        json!([p["assets"], s["tracks"]])
    }

    /// Once `job` ended while the copy in `copy` is open: it is done, says that its result waits for the project in
    /// `dir`, and the copy (`before`: its contents) got nothing of it.
    pub async fn waits_for(
        &self,
        job: &Value,
        dir: &std::path::Path,
        copy: &std::path::Path,
        before: &Value,
    ) {
        assert_eq!(job["state"], "done", "{job}");
        assert_eq!(
            job["result"]["waitingFor"],
            dir.to_string_lossy().as_ref(),
            "{job}"
        );
        assert_eq!(&self.contents().await, before, "the copy got it");
        let id = job["id"].as_str().unwrap();
        assert!(!copy.join("generated").join(id).exists());
    }

    /// Opens the project in `dir` and waits until it is not `before` any more: what waited for it landed.
    pub async fn lands_in(&self, dir: &std::path::Path, before: &Value) -> Value {
        self.open(dir).await;
        for _ in 0..1500 {
            let now = self.contents().await;
            if &now != before {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("nothing landed in {}", dir.display());
    }
}

/// A second of a tone, as a WAV file.
pub fn a_sound() -> Vec<u8> {
    let data: Vec<u8> = (0..8000)
        .flat_map(|i| (((f64::from(i) * 0.35).sin() * 12000.0) as i16).to_le_bytes())
        .collect();
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(8000u32.to_le_bytes());
    out.extend(16000u32.to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

/// The page a scene's answer opens piece by piece (`open_when_ready.js`); it has to be one.
pub fn opened_page(answer: &str) -> String {
    let (_, page) = answer
        .rsplit_once("\novsOpenWhenReady(")
        .unwrap_or_else(|| panic!("not opened when ready: {answer}"));
    let page = page.strip_suffix(")</script></head><body></body></html>");
    serde_json::from_str(page.expect("the end of the page")).expect("the page as a string")
}
