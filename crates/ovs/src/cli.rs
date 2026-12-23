//! `ovs` command line (port of `packages/cli/src/index.ts`): scripts the editor through the running core (session
//! file → port + token). Exit codes: 0 ok, 1 failure or usage, 2 an op error (StaleVersion, Locked, Overlap,
//! NotFound, Invalid).
use std::ffi::OsString;
use std::future::Future;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use clap::{Parser, Subcommand};
use ovs_core::session::{ovs_home, read_session};
use ovs_core::spawn_core::{CoreProbe, StartDetachedCoreOpts, probe_session, start_detached_core};
use ovs_core::{CoreOpts, start_core};
use ovs_mcp::{ClientError, CoreClient, McpOpts};
use serde_json::{Map, Value, json};

/// Error codes of the editing ops (OpError): exit code 2.
const OP_ERROR_CODES: [&str; 5] = ["StaleVersion", "Locked", "Overlap", "NotFound", "Invalid"];

#[derive(Debug)]
pub enum CliError {
    /// `error: <message>`, exit 1.
    Usage(String),
    /// A core answer or a connection failure.
    Client(ClientError),
    /// A line printed as is (a failed job), exit 1.
    Failed(String),
}

impl From<ClientError> for CliError {
    fn from(e: ClientError) -> Self {
        CliError::Client(e)
    }
}

impl CliError {
    /// The stderr line and the exit code.
    pub fn report(&self) -> (String, i32) {
        match self {
            CliError::Usage(m) => (format!("error: {m}"), 1),
            CliError::Client(ClientError::Core(e)) => {
                let item = e
                    .item
                    .as_ref()
                    .map(|i| format!(" (item {i})"))
                    .unwrap_or_default();
                let code = if OP_ERROR_CODES.contains(&e.code.as_str()) {
                    2
                } else {
                    1
                };
                (format!("{}: {}{item}", e.code, e.message), code)
            }
            CliError::Client(other) => (format!("error: {other}"), 1),
            CliError::Failed(line) => (line.clone(), 1),
        }
    }
}

type R<T> = Result<T, CliError>;

#[derive(Parser, Debug)]
#[command(name = "ovs", about = "Open VFX Studio command line")]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// where the downloaded models are, and deleting them (the uninstaller asks this)
    #[command(hide = true)]
    ModelsFolder {
        /// write the answer into this file (UTF-16)
        #[arg(long, value_name = "file")]
        text: PathBuf,
        /// delete them
        #[arg(long)]
        delete: bool,
        /// what an agent made for models, in place of what was downloaded
        #[arg(long)]
        made: bool,
    },
    /// run the core server in the foreground until Ctrl+C
    Core {
        /// no UI (default for the CLI)
        // Accepted for compatibility with the TS CLI, where it was also never read: the core has no UI of its own.
        #[arg(long)]
        headless: bool,
        /// port (default 47811)
        #[arg(long, value_name = "n")]
        port: Option<String>,
        /// open this project
        #[arg(long, value_name = "dir")]
        project: Option<PathBuf>,
        /// shut down (like Ctrl+C) once stdin reaches EOF: the parent lifeline of a shell that starts the core as
        /// its child with a stdin pipe, so the core also stops when that parent dies
        // A flag, not an env var: an env var would be inherited by detached cores started further down (agents →
        // `ovs mcp` → `ovs core` with a null stdin), which would then exit at once.
        #[arg(long = "exit-on-stdin-eof")]
        exit_on_stdin_eof: bool,
    },
    /// run the MCP server on stdio
    Mcp,
    /// start the core if needed and open the studio
    Studio {
        dir: Option<PathBuf>,
        /// open in the browser (the only option until the desktop app ships)
        #[arg(long)]
        browser: bool,
        /// print the URL without opening it
        #[arg(long = "no-open")]
        no_open: bool,
    },
    /// create a project (starting a headless core if none is running) and open it
    New {
        dir: PathBuf,
        /// project name
        #[arg(long)]
        name: Option<String>,
        /// frames per second
        #[arg(long, value_name = "n", default_value = "30")]
        fps: String,
        /// frame size
        #[arg(long, value_name = "WxH", default_value = "1920x1080")]
        size: String,
    },
    /// import media files into the project
    Import {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// act as this agent instead of the human "cli" actor
        #[arg(long)]
        agent: Option<String>,
    },
    /// show the main (or given) sequence
    Timeline {
        /// machine-readable output
        #[arg(long)]
        json: bool,
        /// sequence id
        #[arg(long)]
        sequence: Option<String>,
    },
    /// apply a JSON array of ops from a file, or - for stdin
    Ops {
        file: PathBuf,
        /// group the edit into this run
        #[arg(long)]
        run: Option<String>,
        /// history description
        #[arg(long)]
        description: Option<String>,
        /// act as this agent instead of the human "cli" actor
        #[arg(long)]
        agent: Option<String>,
    },
    /// render the sequence and wait for it to finish
    Render {
        /// youtube, shorts (Reels, TikTok), instagram or preview [default: the sequence's own shape and size]
        #[arg(long)]
        preset: Option<String>,
        /// output file (relative to the project) [default: out.mp4, or out-part-<from>-<to>.mp4 for a part]
        #[arg(short = 'o', long = "out")]
        out: Option<String>,
        /// h264 (.mp4), h265 (.mp4, needs a graphics card that can make it), prores (.mov), gif, wav or m4a (sound only); the file gets its ending
        #[arg(long)]
        format: Option<String>,
        /// the short side in pixels, in the sequence's shape [default: the preset's size]
        #[arg(long)]
        size: Option<u32>,
        /// standard, high or small
        #[arg(long)]
        quality: Option<String>,
        /// keep the background transparent (prores and gif)
        #[arg(long)]
        alpha: bool,
        /// sequence id
        #[arg(long)]
        sequence: Option<String>,
        /// render only from this second of the video (to its end without --end)
        #[arg(long, value_name = "SEC")]
        start: Option<f64>,
        /// render only up to this second of the video
        #[arg(long, value_name = "SEC")]
        end: Option<f64>,
    },
    /// export the sequence as an OpenTimelineIO file (renders scenes first; never overwrites)
    #[command(name = "export-otio")]
    ExportOtio {
        out: PathBuf,
        /// sequence id
        #[arg(long)]
        sequence: Option<String>,
    },
    /// list jobs
    Jobs {
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// undo a run or a history entry
    Undo {
        /// run id
        #[arg(long)]
        run: Option<String>,
        /// history entry id
        #[arg(long)]
        entry: Option<String>,
        /// also revert items changed since
        #[arg(long)]
        force: bool,
        /// act as this agent instead of the human "cli" actor
        #[arg(long)]
        agent: Option<String>,
    },
    /// register the OVS MCP server with an agent (claude or codex) and install its playbook
    Connect {
        agent: String,
        /// do not ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

fn print(s: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{s}");
    let _ = out.flush();
}

fn actor_of(agent: Option<&str>) -> Value {
    match agent.filter(|a| !a.is_empty()) {
        Some(a) => json!({"kind": "agent", "name": a}),
        None => json!({"kind": "human", "name": "cli"}),
    }
}

/// `path.resolve(p)`: absolute against the working directory, `.` and `..` removed.
pub fn resolve(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn path_value(p: &Path) -> Value {
    Value::String(p.to_string_lossy().into_owned())
}

/// A JS number as JSON: whole numbers without a fraction.
fn num_value(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        json!(f as i64)
    } else {
        json!(f)
    }
}

/// `String(n)` for a JSON number (and other values as JS would print them in a template).
fn js_str(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e21 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        Value::Bool(b) => b.to_string(),
        Value::Array(_) | Value::Object(_) => v.to_string(),
    }
}

/// `Number(s)` as the CLI uses it (`NaN` for junk).
fn js_number(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

fn parse_size(s: &str) -> R<(u64, u64)> {
    let bad = || {
        CliError::Usage(format!(
            "invalid --size \"{s}\" (use WIDTHxHEIGHT, e.g. 1920x1080)"
        ))
    };
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(bad)?;
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    if !digits(w) || !digits(h) {
        return Err(bad());
    }
    Ok((w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?))
}

/// The running core, or a usage error telling the user how to start one.
async fn need_core() -> R<CoreClient> {
    if let Some(c) = CoreClient::attach().await? {
        return Ok(c);
    }
    if let CoreProbe::Stale { session, version } = probe_session(&ovs_home()).await {
        return Err(CliError::Usage(format!(
            "the running OVS core (pid {}) is version {}, but this ovs is {}; stop that core, or run `ovs new <dir>` \
             to start one of this version next to it",
            session.pid,
            version.as_deref().unwrap_or("unknown"),
            ovs_core::VERSION
        )));
    }
    Err(CliError::Usage(
        "no OVS core is running; start one with `ovs core` or `ovs new <dir>`".into(),
    ))
}

/// The running core; if none, starts a detached headless core (shared R36 helper) and waits for it.
async fn ensure_core() -> R<CoreClient> {
    if let Some(c) = CoreClient::attach().await? {
        return Ok(c);
    }
    // This very binary runs the core, so its version matches.
    start_detached_core(StartDetachedCoreOpts::default())
        .await
        .map_err(|e| CliError::Usage(e.0))?;
    CoreClient::attach().await?.ok_or_else(|| {
        CliError::Usage("could not start a headless core (is port 47811 in use?)".into())
    })
}

async fn open_sequence_id(c: &CoreClient) -> R<String> {
    let p = c.request("GET", "/api/project", None).await?;
    Ok(js_str(&p["openSequence"]))
}

fn open_url(url: &str) {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("cmd");
        c.args(["/c", "start", "", url])
            .creation_flags(ovs_media::platform::CREATE_NO_WINDOW);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    let _ = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// `JSON.stringify(s).slice(0, 40)`: cut at 40 UTF-16 units.
fn quoted40(v: &Value) -> String {
    let s = v.to_string();
    let units: Vec<u16> = s.encode_utf16().take(40).collect();
    String::from_utf16_lossy(&units)
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `a ?? b`.
fn coalesce<'a>(vals: &[&'a Value]) -> Option<&'a Value> {
    vals.iter().copied().find(|v| !v.is_null())
}

pub fn format_timeline(seq: &Value) -> String {
    let mut lines = vec![format!("{} ({})", js_str(&seq["name"]), js_str(&seq["id"]))];
    for t in seq["tracks"].as_array().into_iter().flatten() {
        let flags: String = ["muted", "locked", "solo"]
            .into_iter()
            .filter(|k| truthy(&t[*k]))
            .map(|k| format!(" ({k})"))
            .chain((t["ripple"] == false).then(|| " (stays put on cuts)".into()))
            .collect();
        lines.push(format!(
            "{} [{}] {}{flags}",
            js_str(&t["name"]),
            js_str(&t["kind"]),
            js_str(&t["id"]),
        ));
        for it in t["items"].as_array().into_iter().flatten() {
            let len = match coalesce(&[&it["duration"]]) {
                Some(d) => js_str(d),
                None if it.get("out").is_some() && it.get("in").is_some() => {
                    match (it["out"].as_f64(), it["in"].as_f64()) {
                        (Some(o), Some(i)) => js_str(&num_value(o - i)),
                        _ => "NaN".into(),
                    }
                }
                None => "?".into(),
            };
            let what = coalesce(&[&it["text"], &it["src"], &it["asset"], &it["sequence"]])
                .cloned()
                .unwrap_or(Value::String(String::new()));
            let what = if truthy(&what) {
                format!(" {}", quoted40(&what))
            } else {
                String::new()
            };
            lines.push(format!(
                "  {} {} @{} +{} v{}{}",
                js_str(&it["id"]),
                js_str(&it["type"]),
                js_str(&it["start"]),
                len,
                js_str(&it["version"]),
                what
            ));
        }
    }
    lines.join("\n")
}

/// Polls `/api/jobs/:id`, printing progress lines, until the job ends.
async fn wait_job(c: &CoreClient, id: &str, what: &str) -> R<Value> {
    let mut last: i64 = -1;
    loop {
        let job = match c
            .request(
                "GET",
                &format!("/api/jobs/{}", ovs_mcp::tools::enc(id)),
                None,
            )
            .await
        {
            Ok(j) => j,
            Err(ClientError::Core(e)) if e.status == 404 => {
                return Err(CliError::Usage(format!("job {id} disappeared")));
            }
            Err(e) => return Err(e.into()),
        };
        let pct = (job["progress"].as_f64().unwrap_or(0.0) * 100.0).floor() as i64;
        let state = job["state"].as_str().unwrap_or_default().to_string();
        if pct != last && (state == "running" || state == "done") {
            last = pct;
            print(&format!("{what} {pct}% {state}"));
        }
        if matches!(state.as_str(), "done" | "failed" | "cancelled") {
            return Ok(job);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn end_line(what: &str, job: &Value) -> String {
    let state = js_str(&job["state"]);
    match job["error"].as_str().filter(|e| !e.is_empty()) {
        Some(e) => format!("{what} {state}: {e}"),
        None => format!("{what} {state}"),
    }
}

/// Resolves when the process is asked to stop: Ctrl+C, SIGTERM (Unix), Ctrl+Break / console close (Windows).
pub async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = match signal(SignalKind::terminate()) {
            Ok(s) => s,
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
        let (mut brk, mut close, mut shut) = match (ctrl_break(), ctrl_close(), ctrl_shutdown()) {
            (Ok(a), Ok(b), Ok(c)) => (a, b, c),
            _ => {
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = brk.recv() => {}
            _ = close.recv() => {}
            _ = shut.recv() => {}
        }
    }
}

/// Resolves once stdin reaches EOF or fails to read: the parent holding the other end of the pipe closed it, or died
/// (the OS closes its end). Whatever is written to stdin is read and ignored. A plain thread, not a tokio blocking
/// task, so a read still pending at exit never holds anything up.
pub async fn stdin_eof() {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let reader = std::thread::Builder::new()
        .name("ovs-stdin-lifeline".into())
        .spawn(move || {
            let mut stdin = std::io::stdin().lock();
            let mut buf = [0u8; 512];
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = tx.send(());
        });
    match reader {
        Ok(_) => {
            let _ = rx.await;
        }
        Err(e) => {
            eprintln!("ovs core: cannot watch stdin ({e}); --exit-on-stdin-eof is ignored");
            std::future::pending::<()>().await
        }
    }
}

/// `ovs core`: runs a core until `stop` resolves or the core stops itself, then shuts it down (jobs cancelled, saves flushed, the session file
/// removed). `listening` gets the bound port.
pub async fn run_core(
    opts: CoreOpts,
    stop: impl Future<Output = ()>,
    listening: impl FnOnce(u16),
) -> R<()> {
    let home = opts.ovs_home.clone().unwrap_or_else(ovs_home);
    let core = start_core(opts)
        .await
        .map_err(|e| CliError::Usage(e.to_string()))?;
    listening(core.port);
    // Bring the Claude Code skills and the Codex guide up to date for this OVS (a PC connected before only). Only the
    // user's own OVS, the one on ~/.ovs (the desktop app passes it as OVS_HOME): an instance on another home (tests,
    // checks) leaves the user's Claude Code and Codex alone.
    let default_home = std::env::home_dir().map(|h| h.join(".ovs"));
    if default_home.is_some_and(|d| same_dir(&d, &home)) {
        tokio::task::spawn_blocking(ovs_core::claude_connect::refresh_this_pc);
    }
    // Asked to stop, or the core stopped itself (Restart core): either way shut down and exit.
    tokio::select! {
        _ = stop => {}
        _ = core.stopped() => {}
    }
    core.shutdown()
        .await
        .map_err(|e| CliError::Usage(e.to_string()))
}

/// The same folder, as Windows compares paths (slashes, case, a trailing separator).
fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        let s = s.trim_end_matches('/').to_string();
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    n(a) == n(b)
}

async fn read_ops_input(file: &Path) -> R<String> {
    if file.as_os_str() == "-" {
        return tokio::task::spawn_blocking(|| {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).map(|_| s)
        })
        .await
        .map_err(|e| CliError::Usage(e.to_string()))?
        .map_err(|e| CliError::Usage(e.to_string()));
    }
    tokio::fs::read_to_string(file).await.map_err(|e| {
        CliError::Usage(match e.kind() {
            std::io::ErrorKind::NotFound => format!(
                "ENOENT: no such file or directory, open '{}'",
                file.display()
            ),
            _ => e.to_string(),
        })
    })
}

/// Runs one command.
pub async fn run(cli: Cli) -> R<()> {
    match cli.cmd {
        Cmd::ModelsFolder { text, delete, made } => {
            let code =
                tokio::task::spawn_blocking(move || crate::models_folder::run(&text, delete, made))
                    .await
                    .map_err(|e| CliError::Usage(e.to_string()))?;
            std::process::exit(code)
        }
        Cmd::Core {
            port,
            project,
            exit_on_stdin_eof,
            ..
        } => {
            let port = match port.or_else(|| std::env::var("OVS_PORT").ok()) {
                Some(p) => Some(
                    p.trim()
                        .parse::<u16>()
                        .map_err(|_| CliError::Usage(format!("invalid --port \"{p}\"")))?,
                ),
                None => None,
            };
            let project_dir = project.as_deref().map(resolve);
            // P6 / P21 resolvers (file lookups) off the async workers.
            let opts = tokio::task::spawn_blocking(move || CoreOpts {
                port,
                project_dir,
                crash_reports: true,
                ..CoreOpts::default()
            })
            .await
            .map_err(|e| CliError::Usage(e.to_string()))?;
            let stop = async move {
                if exit_on_stdin_eof {
                    tokio::select! {
                        _ = stop_signal() => {}
                        _ = stdin_eof() => {}
                    }
                } else {
                    stop_signal().await
                }
            };
            run_core(opts, stop, |port| {
                print(&format!("ovs core listening on http://127.0.0.1:{port}"))
            })
            .await
        }
        Cmd::Mcp => ovs_mcp::serve_stdio(
            McpOpts {
                // Set by the core when it starts this server for Claude in OVS.
                in_app: std::env::var_os("OVS_MCP_IN_APP").is_some_and(|v| v == "1"),
                ..McpOpts::default()
            },
            stop_signal(),
        )
        .await
        .map_err(CliError::Usage),
        Cmd::Studio { dir, no_open, .. } => {
            let c = ensure_core().await?;
            if let Some(d) = dir {
                let body = json!({"dir": path_value(&resolve(&d))});
                c.request("POST", "/api/project/open", Some(&body)).await?;
            }
            let home = ovs_home();
            let s = tokio::task::spawn_blocking(move || read_session(&home))
                .await
                .ok()
                .flatten()
                .ok_or_else(|| CliError::Usage("no session file".into()))?;
            let url = format!("http://127.0.0.1:{}/?token={}", s.port, s.token);
            print(&url);
            if !no_open {
                open_url(&url);
            }
            Ok(())
        }
        Cmd::New {
            dir,
            name,
            fps,
            size,
        } => {
            let abs = resolve(&dir);
            let (width, height) = parse_size(&size)?;
            let f = js_number(&fps);
            if f.is_nan() || f <= 0.0 {
                return Err(CliError::Usage(format!("invalid --fps \"{fps}\"")));
            }
            let c = ensure_core().await?;
            let name = name.unwrap_or_else(|| {
                abs.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            let body = json!({"dir": path_value(&abs), "name": name, "fps": num_value(f), "width": width, "height": height});
            let r = c
                .request("POST", "/api/project/create", Some(&body))
                .await?;
            print(&format!(
                "created {} at {}",
                js_str(&r["project"]["name"]),
                js_str(&r["dir"])
            ));
            Ok(())
        }
        Cmd::Import { paths, agent } => {
            let c = need_core().await?;
            let paths: Vec<Value> = paths.iter().map(|p| path_value(&resolve(p))).collect();
            let body = json!({"paths": paths, "actor": actor_of(agent.as_deref())});
            let r = c.request("POST", "/api/import", Some(&body)).await?;
            for a in r["assets"].as_array().into_iter().flatten() {
                print(&format!(
                    "{} {} {}",
                    js_str(&a["id"]),
                    js_str(&a["kind"]),
                    js_str(&a["path"])
                ));
            }
            Ok(())
        }
        Cmd::Timeline { json, sequence } => {
            let c = need_core().await?;
            let id = match sequence {
                Some(s) => s,
                None => open_sequence_id(&c).await?,
            };
            let seq = c
                .request("GET", &format!("/api/sequence/{id}"), None)
                .await?;
            print(&if json {
                ovs_mcp::tools::pretty(&seq)
            } else {
                format_timeline(&seq)
            });
            Ok(())
        }
        Cmd::Ops {
            file,
            run,
            description,
            agent,
        } => {
            let raw = read_ops_input(&file).await?;
            let parsed: Value = serde_json::from_str(&raw)
                .map_err(|e| CliError::Usage(format!("ops are not valid JSON: {e}")))?;
            let ops = match &parsed {
                Value::Array(_) => parsed.clone(),
                other => other.get("ops").cloned().unwrap_or(Value::Null),
            };
            if !ops.is_array() {
                return Err(CliError::Usage(
                    "ops must be a JSON array (or {\"ops\": [...]})".into(),
                ));
            }
            let c = need_core().await?;
            let mut body = Map::new();
            body.insert("actor".into(), actor_of(agent.as_deref()));
            body.insert("ops".into(), ops);
            if let Some(r) = run.filter(|r| !r.is_empty()) {
                body.insert("runId".into(), Value::String(r));
            }
            if let Some(d) = description.filter(|d| !d.is_empty()) {
                body.insert("description".into(), Value::String(d));
            }
            let r = c
                .request("POST", "/api/ops", Some(&Value::Object(body)))
                .await?;
            print(&r.to_string());
            Ok(())
        }
        Cmd::Render {
            preset,
            out,
            format,
            size,
            quality,
            alpha,
            sequence,
            start,
            end,
        } => {
            let c = need_core().await?;
            let named = out.is_some();
            let out = out.unwrap_or_else(|| "out.mp4".into());
            let mut body = json!({"outFile": out});
            if let Some(p) = preset {
                body["preset"] = json!(p);
            }
            if let Some(s) = sequence.filter(|s| !s.is_empty()) {
                body["sequence"] = Value::String(s);
            }
            if let Some(f) = format {
                body["format"] = json!(f);
            }
            if let Some(s) = size {
                body["size"] = json!(s);
            }
            if let Some(q) = quality {
                body["quality"] = json!(q);
            }
            if alpha {
                body["alpha"] = json!(true);
            }
            if start.is_some() || end.is_some() {
                let p = c.request("GET", "/api/project", None).await?;
                let fps = p["project"]["fps"].as_f64().unwrap_or(30.0);
                let frame = |s: f64| (s * fps).round() as i64;
                body["range"] = json!({"in": frame(start.unwrap_or(0.0))});
                if let Some(e) = end {
                    body["range"]["out"] = json!(frame(e));
                }
                body["namePart"] = json!(!named);
            }
            let job = c.request("POST", "/api/render", Some(&body)).await?;
            print(&format!(
                "job {} {}",
                js_str(&job["id"]),
                js_str(&job["label"])
            ));
            let end = wait_job(&c, &js_str(&job["id"]), "render").await?;
            if end["state"] == "done" {
                let r = &end["result"];
                let shown = match r {
                    Value::String(s) => s.clone(),
                    Value::Null => Value::String(out).to_string(),
                    other => other.to_string(),
                };
                print(&format!("done {shown}"));
                Ok(())
            } else {
                Err(CliError::Failed(end_line("render", &end)))
            }
        }
        Cmd::ExportOtio { out, sequence } => {
            let c = need_core().await?;
            let mut body = json!({"path": path_value(&resolve(&out))});
            if let Some(s) = sequence.filter(|s| !s.is_empty()) {
                body["sequence"] = Value::String(s);
            }
            let job = c.request("POST", "/api/export-otio", Some(&body)).await?;
            print(&format!(
                "job {} {}",
                js_str(&job["id"]),
                js_str(&job["label"])
            ));
            let end = wait_job(&c, &js_str(&job["id"]), "export").await?;
            if end["state"] == "done" {
                print(&format!("done {}", js_str(&end["result"])));
                Ok(())
            } else {
                Err(CliError::Failed(end_line("export", &end)))
            }
        }
        Cmd::Jobs { json } => {
            let r = need_core().await?.request("GET", "/api/jobs", None).await?;
            let jobs = &r["jobs"];
            if json {
                print(&ovs_mcp::tools::pretty(jobs));
                return Ok(());
            }
            for j in jobs.as_array().into_iter().flatten() {
                let pct = (j["progress"].as_f64().unwrap_or(0.0) * 100.0).floor() as i64;
                print(&format!(
                    "{} {} {} {pct}% {}",
                    js_str(&j["id"]),
                    js_str(&j["kind"]),
                    js_str(&j["state"]),
                    js_str(&j["label"])
                ));
            }
            Ok(())
        }
        Cmd::Undo {
            run,
            entry,
            force,
            agent,
        } => {
            let run = run.filter(|r| !r.is_empty());
            let entry = entry.filter(|e| !e.is_empty());
            if run.is_some() == entry.is_some() {
                return Err(CliError::Usage(
                    "give exactly one of --run or --entry".into(),
                ));
            }
            let c = need_core().await?;
            let mut body = Map::new();
            match (run, entry) {
                (Some(r), _) => body.insert("runId".into(), Value::String(r)),
                (_, Some(e)) => body.insert("entryId".into(), Value::String(e)),
                _ => None,
            };
            if force {
                body.insert("force".into(), Value::Bool(true));
            }
            body.insert("actor".into(), actor_of(agent.as_deref()));
            let r = c
                .request("POST", "/api/undo", Some(&Value::Object(body)))
                .await?;
            print(&r.to_string());
            Ok(())
        }
        Cmd::Connect { agent, yes } => tokio::task::spawn_blocking(move || {
            crate::connect::run_connect(&agent, yes, &mut crate::connect::real_deps())
        })
        .await
        .map_err(|e| CliError::Usage(e.to_string()))?
        .map_err(CliError::Usage),
    }
}

/// Parses `args`, runs the command and returns the exit code (0 ok, 1 failure/usage, 2 op error).
pub async fn main_with(args: Vec<OsString>) -> i32 {
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return match e.kind() {
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion => 0,
                _ => 1,
            };
        }
    };
    match run(cli).await {
        Ok(()) => 0,
        Err(e) => {
            let (line, code) = e.report();
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "{line}");
            let _ = err.flush();
            code
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timeline_line_says_when_a_track_is_off_locked_solo_or_stays_put() {
        let seq = json!({ "id": "q", "name": "Main", "tracks": [
            { "id": "t1", "kind": "video", "name": "V1", "muted": false, "items": [] },
            { "id": "t2", "kind": "audio", "name": "A1", "muted": true, "locked": true, "solo": true, "ripple": false, "items": [] },
        ] });
        assert_eq!(
            format_timeline(&seq),
            "Main (q)\nV1 [video] t1\nA1 [audio] t2 (muted) (locked) (solo) (stays put on cuts)"
        );
    }
}
