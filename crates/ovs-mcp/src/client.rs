//! HTTP/WS client for the running OVS core (port of `packages/mcp/src/client.ts`): the session file gives port and
//! token. When no core is live, [`CoreClient::connect`] opens OVS's window (the desktop app, which starts its core), or
//! on a computer without the app a detached `ovs core --headless` (R36); it never runs a core inside its own process.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use ovs_core::McpLaunch;
use ovs_core::session::{Session, ovs_home, read_session};
use ovs_core::spawn_core::{
    CoreProbe, CoreSpawner, StartDetachedCoreOpts, open_ovs, probe_session,
};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

pub use ovs_tools::{ClientError, CoreError, to_error};

/// How [`CoreClient::connect`] finds the core and starts one when none is live (tests inject the spawner).
#[derive(Clone, Default)]
pub struct ConnectOpts {
    /// The OVS home with `session.json`; `None` = env `OVS_HOME`, else `~/.ovs` (read at connect time).
    pub home: Option<PathBuf>,
    /// The core command; default `<this ovs binary> core --headless`.
    pub launch: Option<McpLaunch>,
    /// Default: a real detached spawn.
    pub spawn: Option<CoreSpawner>,
    /// Default 15 s.
    pub timeout: Option<Duration>,
    /// Default 100 ms.
    pub interval: Option<Duration>,
}

/// The core a request goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub port: u16,
    pub token: String,
}

type OnPending = Arc<dyn Fn(u64) + Send + Sync>;
/// Told when the user presses Stop in OVS.
type OnStopped = Arc<dyn Fn() + Send + Sync>;

struct Inner {
    home: PathBuf,
    /// This connection's id: the core marks the jobs it starts with it ([`ovs_core::jobs::AGENT_HEADER`]).
    agent: String,
    http: reqwest::Client,
    target: Mutex<Target>,
    events_open: AtomicBool,
    reopen: Notify,
    closed: CancellationToken,
    /// The last requests sent (`METHOD path`), newest last; a test probe.
    log: Mutex<Vec<String>>,
    /// Who edits the project (`inApp` / `external`), as last heard: a granted claim, or a `control` event. Lets an
    /// edit skip asking again while this side is still in control.
    control_owner: Mutex<Option<String>>,
    /// What the hello says of this connection beside its name (its side and its session).
    who: Mutex<Option<(&'static str, String)>>,
    on_stopped: Mutex<Option<OnStopped>>,
    /// The last Stop heard (its time), so each Stop is told once.
    stopped_at: Mutex<Option<i64>>,
    /// The failed jobs this connection started, as the last answer named them ([`ovs_core::jobs::FAILED_HEADER`]).
    failed: Mutex<Vec<String>>,
}

/// Whether version `a` (`x.y.z`, a `-pre` part ignored) is newer than `b`.
fn is_newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|n| n.parse().unwrap_or(0))
            .collect()
    };
    parts(a) > parts(b)
}

/// What the agent hears when the open OVS is newer than this connection.
fn updated_text(v: &str) -> String {
    format!(
        "OVS was updated (the open app is {v}; this agent's OVS connection is still {}). Tell the user, and reconnect the ovs MCP server (Claude Code: /mcp, choose ovs, Reconnect) or start a new session; then try again.",
        ovs_core::VERSION
    )
}

/// That text, when the running OVS of `home` is newer.
async fn updated(home: &std::path::Path) -> Option<String> {
    match probe_session(home).await {
        CoreProbe::Stale {
            version: Some(v), ..
        } if is_newer(&v, ovs_core::VERSION) => Some(updated_text(&v)),
        _ => None,
    }
}

/// A connection to one running core. Cheap to clone; [`CoreClient::close`] stops its events socket.
#[derive(Clone)]
pub struct CoreClient {
    inner: Arc<Inner>,
}

async fn session_of(home: PathBuf) -> Option<Session> {
    tokio::task::spawn_blocking(move || read_session(&home))
        .await
        .ok()
        .flatten()
}

fn conn_error(e: reqwest::Error) -> ClientError {
    ClientError::Conn(if e.is_timeout() {
        "The operation was aborted due to timeout".to_string()
    } else {
        "fetch failed".to_string()
    })
}

impl CoreClient {
    fn new(home: PathBuf, s: &Session) -> Result<CoreClient, ClientError> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| ClientError::Other(e.to_string()))?;
        Ok(CoreClient {
            inner: Arc::new(Inner {
                home,
                agent: ovs_core::jobs::random_uuid(),
                http,
                target: Mutex::new(Target {
                    port: s.port,
                    token: s.token.clone(),
                }),
                events_open: AtomicBool::new(false),
                reopen: Notify::new(),
                closed: CancellationToken::new(),
                log: Mutex::new(Vec::new()),
                control_owner: Mutex::new(None),
                who: Mutex::new(None),
                on_stopped: Mutex::new(None),
                stopped_at: Mutex::new(None),
                failed: Mutex::new(Vec::new()),
            }),
        })
    }

    /// Connects to the core named by the session file. Only when there is no session file or the recorded core is
    /// unreachable is OVS opened ([`open_ovs`]: its window, or a headless core without the app), then attached to; a
    /// live core that answers 401 is an error, never replaced.
    pub async fn connect(opts: &ConnectOpts) -> Result<CoreClient, ClientError> {
        let home = opts.home.clone().unwrap_or_else(ovs_home);
        if let Some(c) = CoreClient::attach_home(home.clone()).await? {
            return Ok(c);
        }
        // OVS was updated while this session kept its connection (this process is the old build): OVS is open, so
        // opening it again cannot help; the agent's client has to start this server anew.
        if let Some(text) = updated(&home).await {
            return Err(ClientError::Other(text));
        }
        let mut o = StartDetachedCoreOpts {
            home: Some(home.clone()),
            launch: opts.launch.clone(),
            spawn: opts.spawn.clone(),
            ..Default::default()
        };
        if let Some(t) = opts.timeout {
            o.timeout = t;
        }
        if let Some(i) = opts.interval {
            o.interval = i;
        }
        if let Err(e) = open_ovs(o).await {
            // It was closed, and what opened is the newer one.
            let text = updated(&home).await.unwrap_or(e.0);
            return Err(ClientError::Other(text));
        }
        CoreClient::attach_home(home)
            .await?
            .ok_or_else(|| ClientError::Other("the OVS core went away right after starting".into()))
    }

    /// The running core named by the session file of env `OVS_HOME` / `~/.ovs`, or `None`; never starts one.
    pub async fn attach() -> Result<Option<CoreClient>, ClientError> {
        CoreClient::attach_home(ovs_home()).await
    }

    /// The running core named by `<home>/session.json`, or `None` when there is none, it does not answer, or its
    /// `/api/health` reports a version other than this build's (a stale core is never reused; see
    /// [`ovs_core::CoreProbe::Stale`]).
    pub async fn attach_home(home: PathBuf) -> Result<Option<CoreClient>, ClientError> {
        let Some(s) = session_of(home.clone()).await else {
            return Ok(None);
        };
        let c = CoreClient::new(home, &s)?;
        match c.fetch_raw(&c.target(), "GET", "/api/health", None).await {
            Ok((200, body)) => {
                let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                Ok(
                    (v.get("version").and_then(Value::as_str) == Some(ovs_core::VERSION))
                        .then_some(c),
                )
            }
            Ok(_) => Ok(Some(c)),
            Err(ClientError::Conn(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Whether the OVS home still names a core (`session.json`; a core removes it when it shuts down, e.g. when the
    /// user closes OVS). False means this client's core is gone and a new connection is needed.
    pub async fn core_present(&self) -> bool {
        session_of(self.inner.home.clone()).await.is_some()
    }

    /// The core this client currently talks to.
    pub fn target(&self) -> Target {
        self.inner.target.lock().unwrap().clone()
    }

    #[doc(hidden)]
    /// Requests sent so far (`METHOD path`, at most the last 256). Test probe.
    pub fn request_log(&self) -> Vec<String> {
        self.inner.log.lock().unwrap().clone()
    }

    async fn fetch_raw(
        &self,
        t: &Target,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), ClientError> {
        {
            let mut log = self.inner.log.lock().unwrap();
            if log.len() >= 256 {
                log.remove(0);
            }
            log.push(format!("{method} {path}"));
        }
        let m = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|e| ClientError::Other(e.to_string()))?;
        let mut req = self
            .inner
            .http
            .request(m, format!("http://127.0.0.1:{}{path}", t.port))
            .header("authorization", format!("Bearer {}", t.token))
            .header(ovs_core::jobs::AGENT_HEADER, &self.inner.agent);
        if let Some(b) = body {
            req = req
                .header("content-type", "application/json")
                .body(serde_json::to_vec(b).map_err(|e| ClientError::Other(e.to_string()))?);
        }
        let res = req.send().await.map_err(conn_error)?;
        let status = res.status().as_u16();
        let failed = res.headers().get(ovs_core::jobs::FAILED_HEADER);
        let failed = failed.and_then(|v| v.to_str().ok()).unwrap_or_default();
        *self.inner.failed.lock().unwrap() = failed
            .split(',')
            .filter(|i| !i.is_empty())
            .map(str::to_string)
            .collect();
        let bytes = res.bytes().await.map_err(conn_error)?.to_vec();
        if status == 401 {
            return Err(ClientError::Core(to_error(status, &bytes)));
        }
        Ok((status, bytes))
    }

    /// Re-reads the session file; true when it points at a different core than the one held (then `reopen` also
    /// moves the events socket).
    #[doc(hidden)]
    pub async fn refresh_session(&self, reopen: bool) -> bool {
        let Some(s) = session_of(self.inner.home.clone()).await else {
            return false;
        };
        {
            let mut t = self.inner.target.lock().unwrap();
            if s.port == t.port && s.token == t.token {
                return false;
            }
            *t = Target {
                port: s.port,
                token: s.token,
            };
        }
        if reopen {
            self.reopen_events();
        }
        true
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), ClientError> {
        self.send_from(self.target(), method, path, body).await
    }

    /// One request to `t`; on a refused connection or 401 re-reads the session file and retries once on the core
    /// held now. The events socket may already have picked up the new session, so the retry happens whenever the
    /// held core differs from `t`, not only when this call refreshed it (91808b5).
    #[doc(hidden)]
    pub async fn send_from(
        &self,
        t: Target,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), ClientError> {
        match self.fetch_raw(&t, method, path, body).await {
            Ok(r) => Ok(r),
            Err(e) => {
                let retriable = matches!(&e, ClientError::Conn(_))
                    || matches!(&e, ClientError::Core(c) if c.status == 401);
                if !retriable {
                    return Err(e);
                }
                let refreshed = self.refresh_session(true).await;
                let now = self.target();
                if !refreshed && now == t {
                    return Err(e);
                }
                self.fetch_raw(&now, method, path, body).await
            }
        }
    }

    /// JSON answer of a request; an error status is a [`ClientError::Core`].
    pub async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        let (status, bytes) = self.send(method, path, body).await?;
        if !(200..300).contains(&status) {
            return Err(ClientError::Core(to_error(status, &bytes)));
        }
        serde_json::from_slice(&bytes).map_err(|e| ClientError::Other(e.to_string()))
    }

    /// Raw bytes of a GET (images).
    pub async fn bytes(&self, path: &str) -> Result<Vec<u8>, ClientError> {
        let (status, bytes) = self.send("GET", path, None).await?;
        if !(200..300).contains(&status) {
            return Err(ClientError::Core(to_error(status, &bytes)));
        }
        Ok(bytes)
    }

    /// A PNG of `/api/frame` at frame `at`.
    pub async fn frame(
        &self,
        sequence: Option<&str>,
        at: i64,
        width: Option<u32>,
    ) -> Result<Vec<u8>, ClientError> {
        let query = {
            let mut q = form_urlencoded::Serializer::new(String::new());
            q.append_pair("at", &at.to_string());
            if let Some(s) = sequence.filter(|s| !s.is_empty()) {
                q.append_pair("sequence", s);
            }
            if let Some(w) = width.filter(|w| *w > 0) {
                q.append_pair("width", &w.to_string());
            }
            q.finish()
        };
        self.bytes(&format!("/api/frame?{query}")).await
    }

    /// Who edits the project as last heard (`inApp` / `external`), or `None` when unknown.
    pub fn control_owner(&self) -> Option<String> {
        self.inner
            .control_owner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn set_control_owner(&self, owner: Option<String>) {
        *self
            .inner
            .control_owner
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = owner;
    }

    /// Says where this connection's agent is (`inApp` / `external`) and which session it is (before
    /// [`Self::open_events`]).
    pub fn identify(&self, side: &'static str, session: &str) {
        *self.inner.who.lock().unwrap_or_else(|p| p.into_inner()) =
            Some((side, session.to_string()));
    }

    /// Registers this connection as an agent (`hello` with `role:'agent'`) and reports `pending_edits` broadcasts;
    /// reconnects with backoff. One task owns the socket, so there is never more than one (I9).
    pub fn open_events(&self, client_name: &str, on_pending: OnPending) {
        if self.inner.closed.is_cancelled() || self.inner.events_open.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let name = client_name.to_string();
        tokio::spawn(async move { me.events_loop(name, on_pending).await });
    }

    /// Drops the current socket (also one still connecting) and connects again at once to the held core.
    #[doc(hidden)]
    pub fn reopen_events(&self) {
        if self.inner.events_open.load(Ordering::SeqCst) {
            self.inner.reopen.notify_one();
        }
    }

    async fn events_loop(self, name: String, on_pending: OnPending) {
        let closed = self.inner.closed.clone();
        let mut retry: u32 = 0;
        loop {
            let t = self.target();
            let url = format!("ws://127.0.0.1:{}/api/events?token={}", t.port, t.token);
            let connected = tokio::select! {
                _ = closed.cancelled() => return,
                _ = self.inner.reopen.notified() => { retry = 0; continue }
                r = tokio_tungstenite::connect_async(url) => r,
            };
            if let Ok((mut ws, _)) = connected {
                retry = 0;
                let mut hello = json!({"type": "hello", "client": name, "role": "agent"});
                if let Some((side, session)) = self
                    .inner
                    .who
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone()
                {
                    hello["side"] = json!(side);
                    hello["session"] = json!(session);
                }
                if ws.send(Message::text(hello.to_string())).await.is_ok() {
                    loop {
                        let msg = tokio::select! {
                            _ = closed.cancelled() => { let _ = ws.close(None).await; return }
                            _ = self.inner.reopen.notified() => None,
                            m = ws.next() => Some(m),
                        };
                        match msg {
                            // Reopen: drop this socket and connect again at once.
                            None => break,
                            Some(Some(Ok(Message::Text(t)))) => {
                                let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else {
                                    continue;
                                };
                                match v.get("type").and_then(Value::as_str) {
                                    Some("pending_edits") => {
                                        if let Some(n) = v.get("count").and_then(Value::as_f64) {
                                            on_pending(n as u64);
                                        }
                                    }
                                    Some("agent_work") => self.heard_agent_work(&v),
                                    Some("control") => self.set_control_owner(
                                        v.get("owner").and_then(Value::as_str).map(str::to_string),
                                    ),
                                    _ => {}
                                }
                            }
                            Some(Some(Ok(_))) => {}
                            Some(_) => {
                                // Who has the project may change unheard from here on.
                                self.set_control_owner(None);
                                // Lost: back off, then pick up a moved core before reconnecting.
                                if !self.backoff(&mut retry, &closed).await {
                                    return;
                                }
                                break;
                            }
                        }
                    }
                    continue;
                }
            }
            if !self.backoff(&mut retry, &closed).await {
                return;
            }
        }
    }

    /// Waits `min(5000, 200·2^retry)` ms (cut short by a reopen), then re-reads the session. False when closed.
    async fn backoff(&self, retry: &mut u32, closed: &CancellationToken) -> bool {
        let delay = 200u64.saturating_mul(1u64 << (*retry).min(20)).min(5000);
        *retry += 1;
        tokio::select! {
            _ = closed.cancelled() => return false,
            _ = self.inner.reopen.notified() => { *retry = 0; return true }
            _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
        }
        self.refresh_session(false).await;
        true
    }

    /// Called when the user presses Stop in OVS (set before [`Self::open_events`]).
    pub fn on_stopped(&self, f: OnStopped) {
        *self
            .inner
            .on_stopped
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(f);
    }

    fn heard_agent_work(&self, v: &Value) {
        let at = v["stopped"]["at"].as_i64();
        let mut last = self
            .inner
            .stopped_at
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if at.is_some() && *last != at {
            *last = at;
            drop(last);
            let f = self
                .inner
                .on_stopped
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(f) = f {
                f();
            }
        } else if at.is_none() {
            *last = None;
        }
    }

    /// Stops the events socket; later requests still work.
    pub fn close(&self) {
        self.inner.closed.cancel();
    }
}

impl ovs_tools::Core for CoreClient {
    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        CoreClient::request(self, method, path, body).await
    }

    async fn bytes(&self, path: &str) -> Result<Vec<u8>, ClientError> {
        CoreClient::bytes(self, path).await
    }

    async fn frame(
        &self,
        sequence: Option<&str>,
        at: i64,
        width: Option<u32>,
    ) -> Result<Vec<u8>, ClientError> {
        CoreClient::frame(self, sequence, at, width).await
    }

    fn control_owner(&self) -> Option<String> {
        CoreClient::control_owner(self)
    }

    fn set_control_owner(&self, owner: Option<String>) {
        CoreClient::set_control_owner(self, owner)
    }

    fn failed_jobs(&self) -> Vec<String> {
        self.inner.failed.lock().unwrap().clone()
    }
}
