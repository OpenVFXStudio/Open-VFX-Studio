//! Port of `packages/cli/test/cli.test.ts` (9 cases; 7 ported, 2 adapted, see the report) against the built `ovs`
//! binary, plus P40 / P38 (a CLI that auto-starts a detached core exits and closes its pipes; the core lives on), the
//! graceful `ovs core` shutdown, and Review Focus 3 through the binary.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ovs_core::session::read_session;
use ovs_core::{CoreHandle, CoreOpts, start_core};
use ovs_mcp::CoreClient;
use serde_json::{Value, json};

const OVS: &str = env!("CARGO_BIN_EXE_ovs");

struct Tmp(PathBuf);

impl Tmp {
    /// The name has a space and Korean (Review Focus 2).
    fn new(prefix: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!(
            "{prefix}{} 내 폴더-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Run {
    code: Option<i32>,
    out: String,
    err: String,
}

#[derive(Default)]
struct Opt<'a> {
    stdin: Option<&'a str>,
    env: Vec<(&'a str, String)>,
    cwd: Option<&'a Path>,
}

/// Runs `ovs <args>` with `OVS_HOME=<home>` and piped stdio (off the async workers).
async fn ovs(home: &Path, args: &[&str], o: Opt<'_>) -> Run {
    let mut cmd = Command::new(OVS);
    cmd.args(args)
        .env("OVS_HOME", home)
        .env("OVS_SECRETS", "memory")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in &o.env {
        cmd.env(k, v);
    }
    if let Some(d) = o.cwd {
        cmd.current_dir(d);
    }
    let stdin = o.stdin.unwrap_or_default().to_string();
    tokio::task::spawn_blocking(move || {
        let mut child = cmd.spawn().unwrap();
        let mut i = child.stdin.take().unwrap();
        let _ = i.write_all(stdin.as_bytes());
        drop(i);
        let out = child.wait_with_output().unwrap();
        Run {
            code: out.status.code(),
            out: String::from_utf8_lossy(&out.stdout).into_owned(),
            err: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    })
    .await
    .unwrap()
}

async fn ok(home: &Path, args: &[&str], o: Opt<'_>) -> Run {
    let r = ovs(home, args, o).await;
    assert_eq!(r.code, Some(0), "ovs {args:?}\n{}{}", r.out, r.err);
    r
}

struct World {
    home: Tmp,
    root: Tmp,
    core: Option<CoreHandle>,
    client: CoreClient,
}

impl World {
    async fn new() -> World {
        let home = Tmp::new("ovs-home-");
        let root = Tmp::new("ovs-cli-");
        let h = home.path().to_path_buf();
        let opts = tokio::task::spawn_blocking(move || CoreOpts {
            port: Some(0),
            ovs_home: Some(h),
            ..CoreOpts::default()
        })
        .await
        .unwrap();
        let core = start_core(opts).await.unwrap();
        let client = CoreClient::attach_home(home.path().to_path_buf())
            .await
            .unwrap()
            .unwrap();
        World {
            home,
            root,
            core: Some(core),
            client,
        }
    }
    fn proj(&self) -> PathBuf {
        self.root.path().join("my proj")
    }
    fn h(&self) -> &Path {
        self.home.path()
    }
    async fn api(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        self.client
            .request(method, path, body.as_ref())
            .await
            .unwrap()
    }
    async fn timeline(&self) -> Value {
        serde_json::from_str(
            &ok(self.h(), &["timeline", "--json"], Opt::default())
                .await
                .out,
        )
        .unwrap()
    }
    /// `ovs new <proj>` (attaching to this core).
    async fn with_project(&self) {
        let p = self.proj();
        ok(
            self.h(),
            &[
                "new",
                p.to_str().unwrap(),
                "--name",
                "Demo",
                "--fps",
                "24",
                "--size",
                "1280x720",
            ],
            Opt::default(),
        )
        .await;
    }
    async fn close(mut self) {
        if let Some(c) = self.core.take() {
            c.shutdown().await.unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn new_creates_a_project_and_timeline_json_shows_3_tracks() {
    let w = World::new().await;
    let p = w.proj();
    let r = ok(
        w.h(),
        &[
            "new",
            p.to_str().unwrap(),
            "--name",
            "Demo",
            "--fps",
            "24",
            "--size",
            "1280x720",
        ],
        Opt::default(),
    )
    .await;
    assert_eq!(r.out, format!("created Demo at {}\n", p.display()));
    let pj: Value =
        serde_json::from_str(&std::fs::read_to_string(p.join("project.json")).unwrap()).unwrap();
    assert_eq!(
        (&pj["name"], &pj["fps"], &pj["width"], &pj["height"]),
        (&json!("Demo"), &json!(24), &json!(1280), &json!(720))
    );
    let seq = w.timeline().await;
    assert_eq!(seq["tracks"].as_array().unwrap().len(), 3);
    let human = ok(w.h(), &["timeline"], Opt::default()).await;
    assert!(human.out.contains("V1"), "{}", human.out);
    assert!(
        human
            .out
            .starts_with(&format!("Main ({})\n", seq["id"].as_str().unwrap())),
        "{}",
        human.out
    );
    // bad --size / --fps: exit 1, nothing created
    let bad = ovs(
        w.h(),
        &[
            "new",
            w.root.path().join("x").to_str().unwrap(),
            "--size",
            "big",
        ],
        Opt::default(),
    )
    .await;
    assert_eq!(bad.code, Some(1));
    assert!(bad.err.contains("invalid --size"), "{}", bad.err);
    assert_eq!(
        ovs(
            w.h(),
            &[
                "new",
                w.root.path().join("y").to_str().unwrap(),
                "--fps",
                "0"
            ],
            Opt::default()
        )
        .await
        .code,
        Some(1)
    );
    w.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ops_applies_a_file_stdin_records_actor_and_exits_2_with_stale_version_on_a_stale_op() {
    let w = World::new().await;
    w.with_project().await;
    let tl = w.timeline().await;
    let cc = tl["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "caption")
        .unwrap()["id"]
        .clone();
    let ops = json!([{"op": "addItem", "sequence": tl["id"], "track": cc, "item": {"type": "caption", "start": 0, "duration": 30, "text": "hi", "style": "default"}}]);
    let file = w.root.path().join("ops 파일.json");
    std::fs::write(&file, ops.to_string()).unwrap();
    let r = ok(
        w.h(),
        &["ops", file.to_str().unwrap(), "--agent", "claude"],
        Opt::default(),
    )
    .await;
    let printed: Value = serde_json::from_str(r.out.trim()).unwrap();
    assert!(printed["touched"].is_object());
    let seq = w.timeline().await;
    let items = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "caption")
        .unwrap()["items"]
        .clone();
    assert_eq!(items.as_array().unwrap().len(), 1);
    let id = items[0]["id"].as_str().unwrap();
    let stale = ovs(w.h(), &["ops", "-"], Opt { stdin: Some(&json!([{"op": "moveItem", "sequence": tl["id"], "item": id, "start": 5, "expect": 99}]).to_string()), ..Opt::default() }).await;
    assert_eq!(stale.code, Some(2));
    assert!(
        stale.err.starts_with("StaleVersion: ") && stale.err.ends_with(&format!(" (item {id})\n")),
        "{}",
        stale.err
    );
    let h = w.api("GET", "/api/history", None).await;
    assert!(h.to_string().contains("\"claude\""));
    w.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_reverts_a_run_jobs_lists_bad_usage_exits_1() {
    let w = World::new().await;
    w.with_project().await;
    let tl = w.timeline().await;
    let cc = tl["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "caption")
        .unwrap()
        .clone();
    let count = |tl: &Value| tl["tracks"][2]["items"].as_array().unwrap().len();
    let before = count(&tl);
    let run = w
        .api(
            "POST",
            "/api/runs",
            Some(json!({"actor": {"kind": "human", "name": "cli"}, "description": "r"})),
        )
        .await;
    let run_id = run["id"].as_str().unwrap();
    let op = json!([{"op": "addItem", "sequence": tl["id"], "track": cc["id"], "item": {"type": "caption", "start": 100, "duration": 10, "text": "x", "style": "default"}}]);
    ok(
        w.h(),
        &["ops", "-", "--run", run_id],
        Opt {
            stdin: Some(&op.to_string()),
            ..Opt::default()
        },
    )
    .await;
    assert_eq!(count(&w.timeline().await), before + 1);
    let u = ok(w.h(), &["undo", "--run", run_id], Opt::default()).await;
    assert_eq!(
        serde_json::from_str::<Value>(u.out.trim()).unwrap(),
        json!({"undone": 1, "conflicts": []})
    );
    assert_eq!(count(&w.timeline().await), before);
    ok(w.h(), &["jobs"], Opt::default()).await;
    let junk = ovs(
        w.h(),
        &["ops", "-"],
        Opt {
            stdin: Some("not json"),
            ..Opt::default()
        },
    )
    .await;
    assert_eq!(junk.code, Some(1));
    assert!(
        junk.err.starts_with("error: ops are not valid JSON"),
        "{}",
        junk.err
    );
    assert_eq!(ovs(w.h(), &["undo"], Opt::default()).await.code, Some(1));
    assert_eq!(
        ovs(w.h(), &["frobnicate"], Opt::default()).await.code,
        Some(1)
    );
    assert_eq!(ovs(w.h(), &["import"], Opt::default()).await.code, Some(1));
    // No core in this home: exit 1 with the hint.
    let empty = Tmp::new("ovs-empty-home-");
    let none = ovs(empty.path(), &["timeline"], Opt::default()).await;
    assert_eq!(none.code, Some(1));
    assert_eq!(
        none.err,
        "error: no OVS core is running; start one with `ovs core` or `ovs new <dir>`\n"
    );
    w.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn render_waits_for_the_job_and_prints_progress_exit_0_on_done() {
    let w = World::new().await;
    w.with_project().await;
    let tl = w.timeline().await;
    let cc = tl["tracks"][2]["id"].clone();
    let op = json!([{"op": "addItem", "sequence": tl["id"], "track": cc, "item": {"type": "caption", "start": 0, "duration": 24, "text": "hi", "style": "default"}}]);
    ok(
        w.h(),
        &["ops", "-"],
        Opt {
            stdin: Some(&op.to_string()),
            ..Opt::default()
        },
    )
    .await;
    let out = w.proj().join("out.mp4");
    let r = ok(
        w.h(),
        &["render", "--preset", "youtube", "-o", out.to_str().unwrap()],
        Opt::default(),
    )
    .await;
    let lines: Vec<&str> = r.out.trim().lines().collect();
    assert!(
        lines[0].starts_with("job ") && lines[0].contains(" Render "),
        "{}",
        r.out
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("render ") && l.contains("% ")),
        "{}",
        r.out
    );
    assert!(lines.last().unwrap().starts_with("done {"), "{}", r.out);
    assert!(out.is_file());

    // Only a part, in seconds; a name nobody chose says so, a chosen one is kept.
    let r = ok(
        w.h(),
        &["render", "--start", "0.25", "--end", "0.5"],
        Opt::default(),
    )
    .await;
    assert!(r.out.contains("(youtube, 0.25s-0.5s)"), "{}", r.out);
    assert!(
        w.proj().join("out-part-0.25s-0.5s.mp4").is_file(),
        "{}",
        r.out
    );
    ok(
        w.h(),
        &["render", "--start", "0.5", "-o", "end.mp4"],
        Opt::default(),
    )
    .await;
    assert!(w.proj().join("end.mp4").is_file());
    let late = ovs(w.h(), &["render", "--start", "60"], Opt::default()).await;
    assert_ne!(late.code, Some(0));
    assert!(late.err.contains("after the video's end"), "{}", late.err);
    w.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn export_otio_waits_prints_progress_exit_0_second_run_writes_2_unknown_sequence_exits_2() {
    let w = World::new().await;
    w.with_project().await;
    let out = w.proj().join("cut.otio");
    let r = ok(
        w.h(),
        &["export-otio", out.to_str().unwrap()],
        Opt::default(),
    )
    .await;
    assert!(
        r.out
            .lines()
            .any(|l| l.starts_with("export ") && l.contains("% ")),
        "{}",
        r.out
    );
    assert_eq!(
        r.out.trim().lines().last().unwrap(),
        format!("done {}", out.display())
    );
    let otio: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(otio["OTIO_SCHEMA"], "Timeline.1");
    ok(
        w.h(),
        &["export-otio", out.to_str().unwrap()],
        Opt::default(),
    )
    .await;
    assert!(w.proj().join("cut-2.otio").is_file());
    let nope = ovs(
        w.h(),
        &["export-otio", out.to_str().unwrap(), "--sequence", "nope"],
        Opt::default(),
    )
    .await;
    assert_eq!(nope.code, Some(2), "{}", nope.err);
    w.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn studio_browser_prints_the_url_with_token() {
    let w = World::new().await;
    let r = ok(w.h(), &["studio", "--browser", "--no-open"], Opt::default()).await;
    let c = w.core.as_ref().unwrap();
    assert!(
        r.out
            .contains(&format!("http://127.0.0.1:{}/?token={}", c.port, c.token)),
        "{}",
        r.out
    );
    w.close().await;
}

/// Adapted from "ovs studio (desktop launcher) passes the resolved project dir …": there is no desktop launcher until
/// plan 5 (P7), so the resolved dir goes to the core (`POST /api/project/open`) and the URL is printed.
#[tokio::test(flavor = "multi_thread")]
async fn studio_opens_the_resolved_project_dir_in_the_core_and_prints_the_url() {
    let w = World::new().await;
    w.with_project().await;
    // Open another project by a path relative to the working directory.
    let other = w.root.path().join("둘째 proj");
    w.api(
        "POST",
        "/api/project/create",
        Some(json!({"dir": other.to_string_lossy(), "name": "Second"})),
    )
    .await;
    w.api(
        "POST",
        "/api/project/open",
        Some(json!({"dir": w.proj().to_string_lossy()})),
    )
    .await;
    let r = ok(
        w.h(),
        &["studio", "./둘째 proj", "--no-open"],
        Opt {
            cwd: Some(w.root.path()),
            ..Opt::default()
        },
    )
    .await;
    assert!(r.out.starts_with("http://127.0.0.1:"), "{}", r.out);
    let p = w.api("GET", "/api/project", None).await;
    assert_eq!(p["project"]["name"], "Second");
    w.close().await;
}

fn kill_pid(pid: u32) {
    if cfg!(windows) {
        let _ = Command::new("taskkill")
            .args(["/pid", &pid.to_string(), "/t", "/f"])
            .output();
    } else {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn core_headless_starts_writes_the_session_file_and_stops_on_kill() {
    let h2 = Tmp::new("ovs-home2-");
    let mut p = Command::new(OVS)
        .args(["core", "--headless", "--port", "0"])
        .env("OVS_HOME", h2.path())
        .env("OVS_SECRETS", "memory")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let sf = h2.path().join("session.json");
    let t0 = Instant::now();
    while !sf.exists() && t0.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(sf.exists());
    let s = read_session(h2.path()).unwrap();
    assert_eq!(s.pid, p.id());
    let mut line = String::new();
    let mut out = p.stdout.take().unwrap();
    let mut buf = [0u8; 128];
    let n = out.read(&mut buf).unwrap();
    line.push_str(&String::from_utf8_lossy(&buf[..n]));
    assert_eq!(
        line,
        format!("ovs core listening on http://127.0.0.1:{}\n", s.port)
    );
    p.kill().unwrap();
    p.wait().unwrap();
}

/// `ovs core` stops on its signal (Ctrl+C / SIGTERM; here the same future) by shutting the core down: the session
/// file is removed and the port is closed.
#[tokio::test(flavor = "multi_thread")]
async fn core_stops_gracefully_on_its_signal_and_removes_the_session_file() {
    let home = Tmp::new("ovs-home-");
    let h = home.path().to_path_buf();
    let opts = tokio::task::spawn_blocking(move || CoreOpts {
        port: Some(0),
        ovs_home: Some(h),
        ..CoreOpts::default()
    })
    .await
    .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let (ptx, prx) = tokio::sync::oneshot::channel::<u16>();
    let run = tokio::spawn(ovs::cli::run_core(
        opts,
        async {
            let _ = rx.await;
        },
        move |p| {
            let _ = ptx.send(p);
        },
    ));
    let port = prx.await.unwrap();
    let sf = home.path().join("session.json");
    assert!(sf.exists());
    assert!(
        CoreClient::attach_home(home.path().to_path_buf())
            .await
            .unwrap()
            .is_some()
    );
    tx.send(()).unwrap();
    run.await.unwrap().unwrap();
    assert!(!sf.exists());
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
}

/// The same through the binary and a real SIGTERM (Unix only: Windows has no signal a test can send to a console
/// process without FFI; there the in-process case above covers the shutdown path).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn core_sigterm_removes_the_session_file() {
    let h2 = Tmp::new("ovs-home2-");
    let mut p = Command::new(OVS)
        .args(["core", "--headless", "--port", "0"])
        .env("OVS_HOME", h2.path())
        .env("OVS_SECRETS", "memory")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let sf = h2.path().join("session.json");
    let t0 = Instant::now();
    while !sf.exists() && t0.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(sf.exists());
    Command::new("kill")
        .args(["-TERM", &p.id().to_string()])
        .status()
        .unwrap();
    let st = p.wait().unwrap();
    assert_eq!(st.code(), Some(0));
    assert!(!sf.exists());
}

/// Spawns `ovs core --headless --port 0 [extra]` with a stdin pipe and waits for its session file.
async fn core_with_stdin_pipe(home: &Path, extra: &[&str]) -> std::process::Child {
    let p = Command::new(OVS)
        .args(["core", "--headless", "--port", "0"])
        .args(extra)
        .env("OVS_HOME", home)
        .env("OVS_SECRETS", "memory")
        .env_remove("OVS_PORT")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let sf = home.join("session.json");
    let t0 = Instant::now();
    while !sf.exists() && t0.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(sf.exists(), "the core wrote its session file");
    assert_eq!(read_session(home).unwrap().pid, p.id());
    p
}

/// Waits up to `limit` for the child to exit.
async fn exit_within(
    p: &mut std::process::Child,
    limit: Duration,
) -> Option<std::process::ExitStatus> {
    let t0 = Instant::now();
    loop {
        if let Some(st) = p.try_wait().unwrap() {
            return Some(st);
        }
        if t0.elapsed() >= limit {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The parent lifeline: with `--exit-on-stdin-eof`, closing the core's stdin (what the OS does when the parent dies)
/// shuts it down gracefully: exit 0, session file removed, port closed. Bytes written before the EOF are ignored.
#[tokio::test(flavor = "multi_thread")]
async fn core_with_the_lifeline_shuts_down_when_stdin_closes() {
    let home = Tmp::new("ovs-lifeline-");
    let mut p = core_with_stdin_pipe(home.path(), &["--exit-on-stdin-eof"]).await;
    let port = read_session(home.path()).unwrap().port;
    let mut stdin = p.stdin.take().unwrap();
    stdin.write_all(b"ignored\n").unwrap();
    stdin.flush().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        p.try_wait().unwrap().is_none(),
        "input alone does not stop the core"
    );
    drop(stdin);
    let st = exit_within(&mut p, Duration::from_secs(10)).await;
    if st.is_none() {
        let _ = p.kill();
    }
    assert_eq!(st.expect("the core exits on stdin EOF").code(), Some(0));
    assert!(!home.path().join("session.json").exists());
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
}

/// Developer mode's Restart core: the core stops serving and its process exits (session file removed), so the desktop
/// shell, which watches the process, starts the new build. Before, the process stayed alive waiting for a signal.
#[tokio::test(flavor = "multi_thread")]
async fn core_restart_in_developer_mode_ends_the_process() {
    let home = Tmp::new("ovs-dev-restart-");
    let mut p = core_with_stdin_pipe(home.path(), &[]).await;
    let c = CoreClient::attach_home(home.path().to_path_buf())
        .await
        .unwrap()
        .expect("the core is up");
    c.request(
        "PUT",
        "/api/settings",
        Some(&json!({ "developerMode": true })),
    )
    .await
    .unwrap();
    c.request("POST", "/api/dev/restart", Some(&json!({})))
        .await
        .unwrap();
    let st = exit_within(&mut p, Duration::from_secs(10)).await;
    if st.is_none() {
        let _ = p.kill();
    }
    assert_eq!(st.expect("the core process exits").code(), Some(0));
    assert!(!home.path().join("session.json").exists());
}

/// Without the flag nothing changes: stdin EOF is ignored and the core keeps serving.
#[tokio::test(flavor = "multi_thread")]
async fn core_without_the_lifeline_ignores_stdin_eof() {
    let home = Tmp::new("ovs-no-lifeline-");
    let mut p = core_with_stdin_pipe(home.path(), &[]).await;
    drop(p.stdin.take());
    let st = exit_within(&mut p, Duration::from_millis(1500)).await;
    let alive = st.is_none();
    let attached = CoreClient::attach_home(home.path().to_path_buf())
        .await
        .unwrap()
        .is_some();
    p.kill().unwrap();
    p.wait().unwrap();
    assert!(
        alive,
        "the core exited on stdin EOF without --exit-on-stdin-eof: {st:?}"
    );
    assert!(attached);
}

/// A stand-in for a core of another version: answers every request with 200 and `body` (its `/api/health`).
async fn fake_health_server(body: Value) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = l.local_addr().unwrap().port();
    let body = body.to_string();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let res = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = c.write_all(res.as_bytes()).await;
            });
        }
    });
    port
}

/// A live core whose `/api/health` reports another version (or none: older than the field) is never reused: the
/// client does not attach, and commands that need a core say why instead of driving it.
#[tokio::test(flavor = "multi_thread")]
async fn a_core_of_another_version_is_not_reused() {
    for (health, shown) in [
        (json!({ "ok": true, "version": "0.0.0-old" }), "0.0.0-old"),
        (json!({ "ok": true, "pid": 1, "project": null }), "unknown"),
    ] {
        let home = Tmp::new("ovs-stale-");
        let port = fake_health_server(health).await;
        let s = ovs_core::session::Session {
            port,
            token: "t".into(),
            pid: 4242,
            version: None,
        };
        ovs_core::session::write_session(home.path(), &s).unwrap();
        assert!(
            CoreClient::attach_home(home.path().to_path_buf())
                .await
                .unwrap()
                .is_none()
        );
        let r = ovs(home.path(), &["timeline"], Opt::default()).await;
        assert_eq!(r.code, Some(1));
        assert_eq!(
            r.err,
            format!(
                "error: the running OVS core (pid 4242) is version {shown}, but this ovs is {}; stop that core, or \
                 run `ovs new <dir>` to start one of this version next to it\n",
                ovs_core::VERSION
            )
        );
    }
}

/// P40 + P38: `ovs new` with no core running starts a detached headless core (`start_detached_core`). Run with piped
/// stdout/stderr, the reader must see EOF as soon as the CLI exits (the detached core must not hold the pipes), and
/// the core must keep answering after the CLI is gone. `OVS_PORT=0` (inherited by the core) keeps the test off 47811.
#[tokio::test(flavor = "multi_thread")]
async fn p40_new_auto_starts_a_detached_core_the_reader_sees_eof_and_the_core_outlives_the_cli() {
    let home = Tmp::new("ovs-home-p40 ");
    let root = Tmp::new("ovs-p40-");
    let proj = root.path().join("새 프로젝트");
    let (h, pr) = (home.path().to_path_buf(), proj.clone());
    let (code, out, err, exited_at, eof_at, t0) = tokio::task::spawn_blocking(move || {
        let t0 = Instant::now();
        let mut child = Command::new(OVS)
            .args(["new", pr.to_str().unwrap(), "--name", "P40"])
            .env("OVS_HOME", &h)
            .env("OVS_SECRETS", "memory")
            .env("OVS_PORT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (mut so, mut se) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let reader = std::thread::spawn(move || {
            let (mut a, mut b) = (String::new(), String::new());
            so.read_to_string(&mut a).unwrap();
            se.read_to_string(&mut b).unwrap();
            (a, b, Instant::now())
        });
        let status = child.wait().unwrap();
        let exited_at = Instant::now();
        // Wait for EOF at most 10 s; a leaked handle would keep the pipe open as long as the core runs.
        let t = Instant::now();
        while !reader.is_finished() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        if !reader.is_finished()
            && let Some(s) = read_session(&h)
        {
            kill_pid(s.pid); // do not leave the core (and the pipes it holds) behind
        }
        assert!(reader.is_finished(), "no EOF on the CLI's stdout/stderr 10 s after it exited: the detached core holds the pipes");
        let (out, err, eof_at) = reader.join().unwrap();
        (status.code(), out, err, exited_at, eof_at, t0)
    })
    .await
    .unwrap();
    let s = read_session(home.path()).expect("the detached core wrote its session file");
    let cleanup = scopeguard(s.pid);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out, format!("created P40 at {}\n", proj.display()));
    let lag = eof_at.saturating_duration_since(exited_at);
    println!(
        "P40: CLI exited after {:?}; EOF {:?} after exit",
        exited_at - t0,
        lag
    );
    assert!(
        lag < Duration::from_secs(2),
        "EOF came {lag:?} after the CLI exited"
    );
    assert!(exited_at - t0 < Duration::from_secs(20));
    // P38: the core started by the CLI is still alive and answering after the CLI process exited.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let c = CoreClient::attach_home(home.path().to_path_buf())
        .await
        .unwrap()
        .expect("the core still answers /api/health");
    let h = c.request("GET", "/api/health", None).await.unwrap();
    assert_eq!(h["ok"], true);
    let p = c.request("GET", "/api/project", None).await.unwrap();
    assert_eq!(p["project"]["name"], "P40");
    println!(
        "P38: core pid {} on port {} answers /api/health after the CLI exited",
        s.pid, s.port
    );
    drop(cleanup);
}

/// Kills the detached core when dropped (also when an assertion fails).
struct KillOnDrop(u32);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        kill_pid(self.0);
    }
}
fn scopeguard(pid: u32) -> KillOnDrop {
    KillOnDrop(pid)
}

/// `ovs connect claude --yes` with a `claude.cmd` on PATH that is not Anthropic's, in a folder with a space: it is not run.
/// OVS writes itself into Claude Code's own config in the user's home (with a space) instead.
#[tokio::test(flavor = "multi_thread")]
async fn connect_claude_never_runs_a_claude_that_is_not_anthropics() {
    // ASCII only: cmd.exe reads a .cmd file in the OEM code page, so a Korean log path inside it would be mangled.
    let root = Tmp(std::env::temp_dir().join(format!(
        "ovs connect {}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    )));
    std::fs::create_dir_all(root.path()).unwrap();
    let bin = root.path().join("fake bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = root.path().join("argv.json");
    let body = format!(
        "node -e \"require('fs').writeFileSync(process.argv[1], JSON.stringify(process.argv.slice(2)))\" \"{}\"",
        log.display()
    );
    if cfg!(windows) {
        std::fs::write(
            bin.join("claude.cmd"),
            format!("@echo off\r\n{body} %*\r\n"),
        )
        .unwrap();
    } else {
        std::fs::write(bin.join("claude"), format!("#!/bin/sh\n{body} \"$@\"\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(bin.join("claude"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
    }
    let user = root.path().join("user home");
    std::fs::create_dir_all(&user).unwrap();
    let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap()
    .to_string_lossy()
    .into_owned();
    let env = vec![
        ("PATH", path),
        ("USERPROFILE", user.to_string_lossy().into_owned()),
        ("HOME", user.to_string_lossy().into_owned()),
    ];
    let home = Tmp::new("ovs-home-");
    let r = ok(
        home.path(),
        &["connect", "claude", "--yes"],
        Opt {
            env,
            ..Opt::default()
        },
    )
    .await;
    assert!(!log.exists(), "the fake was run");
    let exe = std::path::absolute(OVS).unwrap();
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(user.join(".claude.json")).unwrap()).unwrap();
    let server = &config["mcpServers"]["ovs"];
    assert_eq!(server["command"], exe.to_str().unwrap());
    assert_eq!(server["args"], serde_json::json!(["mcp"]));
    let skill = user
        .join(".claude")
        .join("skills")
        .join("ovs-editor")
        .join("SKILL.md");
    assert!(skill.is_file());
    assert!(
        r.out.contains("(no claude CLI found that OVS can check)"),
        "{}",
        r.out
    );
    assert!(
        r.out.contains(&format!(
            "Registered the ovs MCP server with Claude Code and installed {}",
            skill.display()
        )),
        "{}",
        r.out
    );
    // Declined on stdin: nothing changes.
    let user2 = root.path().join("user two");
    std::fs::create_dir_all(&user2).unwrap();
    let env2 = vec![
        ("USERPROFILE", user2.to_string_lossy().into_owned()),
        ("HOME", user2.to_string_lossy().into_owned()),
    ];
    let n = ok(
        home.path(),
        &["connect", "claude"],
        Opt {
            env: env2,
            stdin: Some("n\n"),
            ..Opt::default()
        },
    )
    .await;
    assert!(
        n.out.contains("Proceed? [y/N] Cancelled; nothing changed."),
        "{}",
        n.out
    );
    assert!(!user2.join(".claude").exists());
}

/// What the uninstaller runs: the folders with their size in a UTF-16 file, and deleting them.
#[tokio::test]
async fn models_folder_answers_the_uninstaller() {
    let home = Tmp::new("ovs-home-");
    let text = home.path().join("answer.txt");
    let at = text.to_string_lossy().into_owned();
    let read = || {
        let b = std::fs::read(&text).unwrap();
        let units: Vec<u16> = b
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).unwrap()
    };
    let r = ovs(
        home.path(),
        &["models-folder", "--text", &at],
        Opt::default(),
    )
    .await;
    assert_eq!((r.code, read()), (Some(3), String::new()), "{}", r.err);

    let weights = home.path().join("models/hf/hub/models--a--b/blobs/w");
    std::fs::create_dir_all(weights.parent().unwrap()).unwrap();
    std::fs::write(&weights, vec![1; 1000]).unwrap();
    let mine = home.path().join("settings.json");
    std::fs::write(&mine, "{}").unwrap();
    // What an agent made is a question of its own.
    let made = home.path().join("models/agent/my-model/recipe.json");
    std::fs::create_dir_all(made.parent().unwrap()).unwrap();
    std::fs::write(&made, "{}").unwrap();
    // So is an add-on from the person's own file.
    let ink = home.path().join("addons/ink/addon.json");
    std::fs::create_dir_all(ink.parent().unwrap()).unwrap();
    let addon = serde_json::json!({"id": "ink", "name": "내 잉크", "source": "file"});
    std::fs::write(&ink, addon.to_string()).unwrap();
    let r = ovs(
        home.path(),
        &["models-folder", "--text", &at],
        Opt::default(),
    )
    .await;
    assert_eq!(r.code, Some(0), "{}", r.err);
    let models = home.path().join("models");
    assert_eq!(read(), format!("{} (0.0 GB)", models.display()));
    assert!(weights.exists(), "asking deletes nothing");

    let args = ["models-folder", "--text", &at, "--delete"];
    let r = ovs(home.path(), &args, Opt::default()).await;
    assert_eq!((r.code, read()), (Some(0), String::new()), "{}", r.err);
    assert!(!weights.exists() && made.exists() && ink.exists());
    let args = ["models-folder", "--text", &at, "--made"];
    let r = ovs(home.path(), &args, Opt::default()).await;
    assert_eq!(
        (r.code, read().as_str()),
        (Some(0), "my-model\r\n내 잉크"),
        "{}",
        r.err
    );
    assert!(made.exists(), "asking deletes nothing");
    let args = ["models-folder", "--text", &at, "--made", "--delete"];
    let r = ovs(home.path(), &args, Opt::default()).await;
    assert_eq!((r.code, read()), (Some(0), String::new()), "{}", r.err);
    assert!(!models.exists() && !ink.exists());
    assert!(mine.exists());
    let args = ["models-folder", "--text", &at, "--made"];
    let r = ovs(home.path(), &args, Opt::default()).await;
    assert_eq!(r.code, Some(3), "{}", r.err);

    // On a drive that is not connected: named, nothing asked.
    let gone = home.path().join("E").join("ovs-models");
    let note = serde_json::json!({"folder": gone, "id": "a1"}).to_string();
    std::fs::write(home.path().join("models-folder.json"), note).unwrap();
    let r = ovs(
        home.path(),
        &["models-folder", "--text", &at],
        Opt::default(),
    )
    .await;
    assert_eq!(
        (r.code, read()),
        (Some(4), gone.display().to_string()),
        "{}",
        r.err
    );
}
