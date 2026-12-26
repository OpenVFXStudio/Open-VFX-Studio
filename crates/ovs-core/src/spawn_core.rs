//! R36 (I11): only the CLI and the desktop app run cores. A client that finds no live core (the MCP server,
//! `ovs new`) starts a detached `ovs core --headless` process with this helper and waits until it answers (port of
//! `spawnCore.ts`).
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::mcp_launch::{McpLaunch, McpLaunchOpts, ovs_command};
use crate::process::{SpawnSpec, spawn_detached};
use crate::session::{Session, ovs_home, read_session};

/// Starts the core process; it must outlive the caller (detached, no inherited stdio). Test hook.
pub type CoreSpawner = Arc<dyn Fn(&SpawnSpec) -> io::Result<()> + Send + Sync>;

pub struct StartDetachedCoreOpts {
    /// Where the core writes its session file; default env `OVS_HOME`, else `~/.ovs`. Passed to the core as
    /// `OVS_HOME`.
    pub home: Option<PathBuf>,
    /// Command to run; default `<this ovs binary> core --headless` ([`core_launch_command`]).
    pub launch: Option<McpLaunch>,
    /// Default: [`spawn_detached`].
    pub spawn: Option<CoreSpawner>,
    pub timeout: Duration,
    pub interval: Duration,
    /// Whether a port is free; default: try to listen on it. Test hook.
    pub port_free: Option<fn(u16) -> bool>,
}

impl Default for StartDetachedCoreOpts {
    fn default() -> Self {
        StartDetachedCoreOpts {
            home: None,
            launch: None,
            spawn: None,
            timeout: Duration::from_secs(15),
            interval: Duration::from_millis(100),
            port_free: None,
        }
    }
}

/// `ovs core --headless` with the running binary (R33).
pub fn core_launch_command(opts: &McpLaunchOpts) -> io::Result<McpLaunch> {
    ovs_command(&["core", "--headless"], opts)
}

/// `GET /api/health` with the session's token: `None` unless it answers 200; else its JSON body (`Null` when the
/// body is not JSON).
async fn health(s: &Session) -> Option<Value> {
    let req = format!(
        "GET /api/health HTTP/1.1\r\nhost: 127.0.0.1:{}\r\nauthorization: Bearer {}\r\nconnection: close\r\n\r\n",
        s.port, s.token
    );
    let attempt = async {
        let c = TcpStream::connect(("127.0.0.1", s.port)).await?;
        let (mut r, mut w) = c.into_split();
        w.write_all(req.as_bytes()).await?;
        let mut buf = Vec::new();
        (&mut r).take(1 << 20).read_to_end(&mut buf).await?;
        io::Result::Ok(buf)
    };
    let buf = tokio::time::timeout(Duration::from_secs(2), attempt)
        .await
        .ok()?
        .ok()?;
    if !buf.starts_with(b"HTTP/1.1 200") {
        return None;
    }
    let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Some(Value::Null);
    };
    let head = String::from_utf8_lossy(&buf[..at]).to_ascii_lowercase();
    let chunked = head
        .lines()
        .any(|l| l.starts_with("transfer-encoding:") && l.contains("chunked"));
    let body = &buf[at + 4..];
    let body = if chunked {
        dechunk(body)
    } else {
        body.to_vec()
    };
    Some(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// The payload of a `Transfer-Encoding: chunked` body (as far as it is well-formed).
fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = b.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&b[..eol])
            .ok()
            .and_then(|l| usize::from_str_radix(l.split(';').next()?.trim(), 16).ok());
        let Some(n) = size.filter(|&n| n > 0) else {
            break;
        };
        let Some(chunk) = b.get(eol + 2..eol + 2 + n) else {
            break;
        };
        out.extend_from_slice(chunk);
        b = b.get(eol + 2 + n + 2..).unwrap_or_default();
    }
    out
}

/// What `<home>/session.json` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreProbe {
    /// No session file, or the core it names does not answer `/api/health` with its token.
    None,
    /// A live core of this build's [`crate::VERSION`]: safe to reuse.
    Live(Session),
    /// A live core of another version (`version` is what its `/api/health` reports; `None` for a core older than
    /// that field). Never reused, and left running: it may still serve another shell or terminal, an older core has
    /// no way to be asked to stop, and killing it by pid could lose its unsaved work. A new core is started next to it
    /// on a free port and takes over `session.json`; the old one removes the file on exit only while it is still its
    /// own.
    Stale {
        session: Session,
        version: Option<String>,
    },
}

/// Reads `<home>/session.json` and asks the core it names for `/api/health`.
pub async fn probe_session(home: &Path) -> CoreProbe {
    let h = home.to_path_buf();
    let Some(s) = tokio::task::spawn_blocking(move || read_session(&h))
        .await
        .ok()
        .flatten()
    else {
        return CoreProbe::None;
    };
    match health(&s).await {
        None => CoreProbe::None,
        Some(v) => match v.get("version").and_then(Value::as_str) {
            Some(crate::VERSION) => CoreProbe::Live(s),
            other => CoreProbe::Stale {
                version: other.map(str::to_string),
                session: s,
            },
        },
    }
}

/// The live core of `home` that this build may reuse: its session file names a core that answers `/api/health` with
/// that token and reports this build's version ([`probe_session`]).
pub async fn live_session(home: &Path) -> Option<Session> {
    match probe_session(home).await {
        CoreProbe::Live(s) => Some(s),
        _ => None,
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct StartCoreError(pub String);

/// Spawns a detached headless core and resolves with its session once it is live (this build's version); fails after
/// the timeout. When `session.json` names a live core of another version ([`CoreProbe::Stale`]), that core is left
/// running and the new one gets `--port 0`, so the two never fight over the default port; the same when anything else
/// holds the port the new core would take (an old core with no session file, another program).
pub async fn start_detached_core(o: StartDetachedCoreOpts) -> Result<Session, StartCoreError> {
    let home = o.home.clone().unwrap_or_else(ovs_home);
    let mut launch = match o.launch.clone() {
        Some(l) => l,
        None => core_launch_command(&McpLaunchOpts::default())
            .map_err(|e| StartCoreError(format!("cannot locate the ovs binary: {e}")))?,
    };
    let stale = matches!(probe_session(&home).await, CoreProbe::Stale { .. });
    if stale || !o.port_free.unwrap_or(port_is_free)(wanted_port()) {
        launch.args.extend(["--port".to_string(), "0".to_string()]);
    }
    spawn_and_wait(
        &home,
        &launch,
        &o,
        o.timeout,
        "a headless OVS core",
        "; is port 47811 in use?",
    )
    .await
}

/// The port a core started without `--port` takes: env `OVS_PORT`, else [`crate::DEFAULT_PORT`].
fn wanted_port() -> u16 {
    std::env::var("OVS_PORT")
        .ok()
        .and_then(|p| p.trim().parse().ok())
        .unwrap_or(crate::DEFAULT_PORT)
}

/// Whether a core could listen on `port` now (port 0 always can).
fn port_is_free(port: u16) -> bool {
    port == 0 || std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// The file in the OVS home where the desktop shell records how to open its window (written on every start).
pub const APP_FILE: &str = "app.json";

/// How to open OVS's window: `<home>/app.json` (`{"command", "args"}`, written by the desktop shell when it starts),
/// when its command still exists. `None` on a computer that never ran the app (the CLI alone).
pub fn desktop_app(home: &Path) -> Option<McpLaunch> {
    let v: Value = serde_json::from_slice(&std::fs::read(home.join(APP_FILE)).ok()?).ok()?;
    let command = v.get("command")?.as_str()?.to_string();
    if !Path::new(&command).is_file() {
        return None;
    }
    let args = v
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some(McpLaunch {
        command,
        args,
        env: None,
    })
}

/// How long the desktop app gets to show its window and start its core (an Electron cold start is slower than a core).
pub const APP_START_TIMEOUT: Duration = Duration::from_secs(45);

/// For an agent that needs OVS while it is closed: opens OVS's window (the desktop app recorded in [`APP_FILE`]), which
/// starts its core, and resolves with that core's session; the user sees what the agent does. Only on a computer
/// without the app is a detached headless core started instead ([`start_detached_core`]).
pub async fn open_ovs(o: StartDetachedCoreOpts) -> Result<Session, StartCoreError> {
    let home = o.home.clone().unwrap_or_else(ovs_home);
    let h = home.clone();
    let app = tokio::task::spawn_blocking(move || desktop_app(&h))
        .await
        .ok()
        .flatten();
    match app {
        Some(app) => {
            let timeout = o.timeout.max(APP_START_TIMEOUT);
            spawn_and_wait(&home, &app, &o, timeout, "the OVS app", "").await
        }
        None => start_detached_core(o).await,
    }
}

/// Spawns `launch` detached (with `OVS_HOME`) and waits until `home` names a live core of this build. A core of another
/// version that was not there before ends the wait: OVS was updated, and none of this build will come.
async fn spawn_and_wait(
    home: &Path,
    launch: &McpLaunch,
    o: &StartDetachedCoreOpts,
    timeout: Duration,
    what: &str,
    hint: &str,
) -> Result<Session, StartCoreError> {
    let line = std::iter::once(launch.command.as_str())
        .chain(launch.args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let mut spec = SpawnSpec::new(&launch.command)
        .args(&launch.args)
        .env("OVS_HOME", home);
    // Not in the folder of whoever asks (an agent's: a project): the core runs on after them, and what it starts stands
    // where it does.
    if home.is_absolute() && std::fs::create_dir_all(home).is_ok() {
        spec = spec.cwd(home);
    }
    for (k, v) in launch.env.iter().flatten() {
        spec = spec.env(k, v);
    }
    let stale = async || match probe_session(home).await {
        CoreProbe::Stale { session, version } => Some((session.pid, version)),
        _ => None,
    };
    let before = stale().await;
    let spawn = o
        .spawn
        .clone()
        .unwrap_or_else(|| Arc::new(|s: &SpawnSpec| spawn_detached(s).map(|_| ())));
    tokio::task::spawn_blocking(move || spawn(&spec))
        .await
        .map_err(|e| StartCoreError(e.to_string()))?
        .map_err(|e| StartCoreError(format!("could not start {what} ({line}): {e}")))?;
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(s) = live_session(home).await {
            return Ok(s);
        }
        let other = stale().await;
        if other != before
            && let Some((_, Some(v))) = other
        {
            return Err(StartCoreError(format!(
                "{what} that started is another version ({v}; this is {})",
                crate::VERSION
            )));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(StartCoreError(format!(
                "could not start {what} ({line}){hint}"
            )));
        }
        tokio::time::sleep(o.interval).await;
    }
}
