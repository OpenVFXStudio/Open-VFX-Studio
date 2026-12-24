//! Port of `packages/core/test/agents.test.ts` (settings, command splitting, the agent registry, the job log, comments
//! and Send to agent over HTTP and WS), plus Review Focus 3: a fake `claude.cmd` in a folder whose path has a space
//! receives arguments with spaces, `"` and `&` intact.
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
use ovs_core::agents::split_command;
use ovs_core::events::AgentInfo;
use ovs_core::process::{Ended, SpawnSpec, Spawner, Stream, real_spawner, run_to_end, spawn_with};
use ovs_core::settings::{AgentChoice, ClaudeAuth, Settings, Talk, load_settings, save_settings};
use ovs_core::{JobSpec, JobState, Jobs};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

async fn boot(spawner: Option<Arc<dyn Spawner>>) -> (Core, PathBuf, String) {
    let core = Core::boot_with(Boot {
        spawner,
        ..Default::default()
    })
    .await;
    let (dir, seq, _) = core.with_project().await;
    (core, dir, seq)
}

async fn add_comments(core: &Core, seq: &str, n: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for i in 0..n {
        let r = core
            .post(
                "/api/comments",
                json!({ "sequence": seq, "comment": { "at": 10 * i, "text": format!("fix {i}") } }),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        ids.push(r.json()["comment"]["id"].as_str().unwrap().to_string());
    }
    ids
}

/// The user talks to an agent in its own app.
fn save_own_app(core: &Core) {
    let s = Settings {
        talk: Talk::OwnApp,
        ..Settings::default()
    };
    save_settings(core.home.path(), &s).unwrap();
}

// --- settings, splitCommand, AgentRegistry, job log ------------------------------------------------------------

#[test]
fn settings_defaults_to_claude_round_trips_through_ovs_home() {
    let home = Tmp::new("ovs-home-");
    assert_eq!(load_settings(home.path()), Settings::default());
    assert_eq!(
        serde_json::to_value(Settings::default()).unwrap(),
        json!({ "agent": "claude", "talk": "here", "customCommand": null, "autoApproveOvsTools": true, "claudeAuth": "plan", "claudeModel": null, "codexModel": null, "claudeEffort": null, "codexEffort": null, "antigravityModel": null, "antigravityEffort": null, "developerMode": false,
                "modelQuality": "balanced", "engineIdleMinutes": 15, "engineRamShare": 0.5, "recordWithoutAsking": false, "installWithoutAsking": false, "showAdultAddons": false })
    );
    let custom = Settings {
        agent: AgentChoice::Custom,
        custom_command: Some("my-agent --p {prompt}".into()),
        ..Settings::default()
    };
    save_settings(home.path(), &custom).unwrap();
    assert_eq!(load_settings(home.path()), custom);
}

#[test]
fn agent_settings_default_round_trip_and_an_old_external_choice() {
    let tmp = Tmp::new("ovs-settings-");
    let home = tmp.path();
    let d = load_settings(home);
    assert_eq!(d.agent, AgentChoice::Claude);
    assert!(d.auto_approve_ovs_tools);
    assert_eq!(
        d.claude_auth,
        ClaudeAuth::Plan,
        "Claude Code uses your Claude plan by default"
    );

    let s = Settings {
        agent: AgentChoice::Custom,
        talk: Talk::OwnApp,
        custom_command: Some("x".into()),
        auto_approve_ovs_tools: false,
        claude_auth: ClaudeAuth::ApiKey,
        developer_mode: true,
        ..Settings::default()
    };
    save_settings(home, &s).unwrap();
    assert_eq!(load_settings(home), s);
    let file = std::fs::read_to_string(home.join("settings.json")).unwrap();
    assert!(file.contains(r#""claudeAuth": "apiKey""#), "{file}");

    std::fs::write(
        home.join("settings.json"),
        r#"{"agent":"external","autoApproveOvsTools":"yes","claudeAuth":"bogus"}"#,
    )
    .unwrap();
    let parsed = load_settings(home);
    // One choice held both once; "external" meant an agent in its own app. The chat has Claude Code then, as at first.
    assert_eq!(parsed.agent, AgentChoice::Claude);
    assert_eq!(parsed.talk, Talk::OwnApp);
    assert!(
        parsed.auto_approve_ovs_tools,
        "a malformed value falls back to the default"
    );
    assert_eq!(parsed.claude_auth, ClaudeAuth::Plan);

    // Anything else that is saved today opens on the chat, with its agent and how it pays.
    for (file, agent, auth) in [
        (
            r#"{"agent":"claude","claudeAuth":"apiKey"}"#,
            AgentChoice::Claude,
            ClaudeAuth::ApiKey,
        ),
        (r#"{"agent":"codex"}"#, AgentChoice::Codex, ClaudeAuth::Plan),
        (
            r#"{"agent":"custom","customCommand":"gemini --acp"}"#,
            AgentChoice::Custom,
            ClaudeAuth::Plan,
        ),
    ] {
        std::fs::write(home.join("settings.json"), file).unwrap();
        let s = load_settings(home);
        assert_eq!(
            (s.agent, s.talk, s.claude_auth),
            (agent, Talk::Here, auth),
            "{file}"
        );
    }
}

#[test]
fn split_command_splits_on_whitespace_honoring_double_quotes() {
    assert_eq!(
        split_command(r#"run "a b" c  {prompt}"#),
        vec!["run", "a b", "c", "{prompt}"]
    );
}

#[tokio::test]
async fn agent_registry_registers_lists_unregisters_and_notifies() {
    let bus = ovs_core::EventBus::new();
    let mut rx = bus.subscribe();
    let r = ovs_core::AgentRegistry::new(Some(bus));
    r.register(AgentInfo {
        id: "a1".into(),
        client: "claude-code".into(),
        connected_at: "now".into(),
        in_app: false,
    });
    assert_eq!(
        r.list()
            .iter()
            .map(|a| a.client.as_str())
            .collect::<Vec<_>>(),
        vec!["claude-code"]
    );
    r.unregister("a1");
    r.unregister("a1"); // not registered any more: no notification
    assert!(r.list().is_empty());
    let mut n = 0;
    while let Ok(e) = rx.try_recv() {
        let v: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(v["type"], "agents");
        n += 1;
    }
    assert_eq!(n, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn job_queue_log_keeps_the_last_200_log_lines() {
    let q = Jobs::new(None);
    let j = q.add(JobSpec::new("x", "x", false, |ctx| async move {
        for i in 0..250 {
            ctx.log(format!("l{i}"));
        }
        Ok(Value::Null)
    }));
    until("the job", || q.get(&j.id).unwrap().state == JobState::Done).await;
    let log = q.get(&j.id).unwrap().log;
    assert_eq!(log.len(), 200);
    assert_eq!(log[0], "l50");
    assert_eq!(log[199], "l249");
    // A run that returns nothing leaves `result` absent (TS undefined).
    assert!(
        serde_json::to_value(q.get(&j.id).unwrap())
            .unwrap()
            .get("result")
            .is_none()
    );
}

// --- the real spawner and Review Focus 3 ------------------------------------------------------------------------

/// A fake agent named `name` in `dir`: `name.cmd` on Windows (an npm-style shim calling node), an executable shell
/// script elsewhere. It writes `{ argv, cwd }` to `<dir>/argv.json` and prints `agent ran`.
fn fake_agent(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("record.cjs"),
        "const fs = require('fs'); const path = require('path');\n\
         fs.writeFileSync(path.join(__dirname, 'argv.json'), JSON.stringify({ argv: process.argv.slice(2), cwd: process.cwd() }));\n\
         console.log('agent ran');\n",
    )
    .unwrap();
    let node = node();
    #[cfg(windows)]
    std::fs::write(
        dir.join(format!("{name}.cmd")),
        format!(
            "@echo off\r\n\"{}\" \"%~dp0record.cjs\" %*\r\n",
            node.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let f = dir.join(name);
        std::fs::write(
            &f,
            format!(
                "#!/bin/sh\nexec \"{}\" \"$(dirname \"$0\")/record.cjs\" \"$@\"\n",
                node.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn recorded(dir: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join("argv.json")).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn real_spawner_with_a_cmd_shim_delivers_args_with_spaces_quotes_and_amp_intact() {
    let tmp = Tmp::new("ovs-shim-");
    let dir = tmp.path().join("shim dir");
    fake_agent(&dir, "shim");
    let args = [
        "plain",
        "two words",
        r#"say "hi" there"#,
        "a&b",
        "x & echo pwned",
        "a^b ^& c",
        "%PATH%",
        "100% %OS% done",
        r"C:\trailing dir\",
        r"\\server\share\",
    ];
    let spec = SpawnSpec::new("shim")
        .args(args)
        .path_env(dir.as_os_str())
        .cwd(tmp.path());
    let sp = spawn_with(real_spawner(), spec).await.unwrap();
    let mut out = Vec::new();
    let end = run_to_end(sp, &CancellationToken::new(), |k, l| {
        if k == Stream::Stdout {
            out.push(l)
        }
    })
    .await
    .unwrap();
    assert_eq!(end, Ended::Exited(Some(0)));
    assert_eq!(out, vec!["agent ran"]);
    assert_eq!(recorded(&dir)["argv"], json!(args));
}

/// Review Focus 3: an argument holding a newline. cmd.exe cannot receive one intact, so on Windows Rust std (1.100)
/// refuses to start a `.cmd`/`.bat` with it (`InvalidInput`) instead of letting the line break end the command; a
/// real executable (the Unix shell script here) gets it intact.
#[tokio::test(flavor = "multi_thread")]
async fn review_focus_3_a_newline_argument_is_refused_for_a_cmd_shim_and_never_splits_the_command()
{
    let tmp = Tmp::new("ovs-shim-nl-");
    let dir = tmp.path().join("shim dir");
    fake_agent(&dir, "shim");
    let args = ["before", "line one\nline two & echo pwned"];
    let spec = SpawnSpec::new("shim")
        .args(args)
        .path_env(dir.as_os_str())
        .cwd(tmp.path());
    let r = spawn_with(real_spawner(), spec).await;
    if cfg!(windows) {
        let e = r.err().expect("a newline argument must not start a .cmd");
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e}");
        assert!(!dir.join("argv.json").exists(), "the shim never ran");
    } else {
        let sp = r.unwrap();
        let end = run_to_end(sp, &CancellationToken::new(), |_, _| {})
            .await
            .unwrap();
        assert_eq!(end, Ended::Exited(Some(0)));
        assert_eq!(recorded(&dir)["argv"], json!(args));
    }
}

/// Program lookup never searches relative PATH entries (`.`, `node_modules\.bin`, an empty entry): the background
/// agent runs with the project folder as its cwd, so such an entry would run a `claude.cmd` shipped inside a
/// downloaded project. Only absolute entries are searched.
#[test]
fn resolve_program_ignores_relative_path_entries_so_a_planted_project_file_is_never_chosen() {
    let tmp = Tmp::new("ovs-path-");
    let project = tmp.path().join("downloaded project");
    let real = tmp.path().join("real bin");
    fake_agent(&project, "claude");
    fake_agent(&project.join("node_modules").join(".bin"), "claude");
    fake_agent(&real, "claude");
    let want = ovs_core::process::resolve_program(
        std::ffi::OsStr::new("claude"),
        Some(real.as_os_str()),
        Some(&project),
    )
    .unwrap();
    assert!(want.starts_with(&real), "{}", want.display());
    let sep = if cfg!(windows) { ";" } else { ":" };
    for entries in [
        vec![".".to_string()],
        vec![String::new()],
        vec!["node_modules/.bin".to_string()],
        vec![r"node_modules\.bin".to_string()],
        vec!["./".to_string()],
    ] {
        // Relative entry first, then the real folder: the real one must win.
        let mut with_real = entries.clone();
        with_real.push(real.to_string_lossy().into_owned());
        let path = with_real.join(sep);
        let got = ovs_core::process::resolve_program(
            std::ffi::OsStr::new("claude"),
            Some(std::ffi::OsStr::new(&path)),
            Some(&project),
        )
        .unwrap();
        assert_eq!(got, want, "PATH={path:?}");
        // Only relative entries: not found (never the project's file).
        let only = entries.join(sep);
        let r = ovs_core::process::resolve_program(
            std::ffi::OsStr::new("claude"),
            Some(std::ffi::OsStr::new(&only)),
            Some(&project),
        );
        assert!(r.is_err(), "PATH={only:?} resolved to {:?}", r.unwrap());
    }
}

/// Cancelling a job whose agent is a `.cmd` shim stops the whole tree: cmd.exe and the node process it started (which
/// would otherwise keep editing through `ovs mcp`).
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_cmd_launched_agent_also_kills_its_node_grandchild() {
    let tmp = Tmp::new("ovs-kill-tree-");
    let dir = tmp.path().join("shim dir");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("hang.cjs"),
        "require('fs').writeFileSync(require('path').join(__dirname, 'pid.txt'), String(process.pid));\n\
         setInterval(() => {}, 1e9);\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("hang.cmd"),
        format!(
            "@echo off\r\n\"{}\" \"%~dp0hang.cjs\"\r\n",
            node().display()
        ),
    )
    .unwrap();
    let spec = SpawnSpec::new("hang")
        .path_env(dir.as_os_str())
        .cwd(tmp.path());
    let sp = spawn_with(real_spawner(), spec).await.unwrap();
    let cancel = CancellationToken::new();
    let run = tokio::spawn({
        let cancel = cancel.clone();
        async move { run_to_end(sp, &cancel, |_, _| {}).await }
    });
    let pid_file = dir.join("pid.txt");
    until("the grandchild pid", || {
        std::fs::read_to_string(&pid_file).is_ok_and(|s| !s.is_empty())
    })
    .await;
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(pid_alive(pid), "the node grandchild runs");
    cancel.cancel();
    let end = tokio::time::timeout(std::time::Duration::from_secs(20), run)
        .await
        .expect("run_to_end returns after cancel")
        .unwrap()
        .unwrap();
    assert_eq!(end, Ended::Cancelled);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while pid_alive(pid) && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let alive = pid_alive(pid);
    if alive {
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .output();
    }
    assert!(
        !alive,
        "the node grandchild {pid} is still running after cancel"
    );
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// Review Focus 3: `claude` resolves to `claude.cmd` (PATHEXT) in a folder with a space; the prompt argument with a
/// space, `"` and `&` reaches the program as one intact argv element (std's batch-file escaping, no shell).
#[tokio::test(flavor = "multi_thread")]
async fn review_focus_3_fake_claude_cmd_in_a_dir_with_a_space_gets_a_prompt_with_quotes_and_amp_intact()
 {
    let tmp = Tmp::new("ovs-focus3-");
    let dir = tmp.path().join("Program Files (x86)").join("fake claude");
    fake_agent(&dir, "claude");
    let work = tmp.path().join("내 영상 프로젝트");
    std::fs::create_dir_all(&work).unwrap();
    let prompt = r#"Fix the "intro" & the outro; 100% done? "quoted & spaced""#;
    let args = vec![
        "-p",
        prompt,
        "--mcp-config",
        r"C:\a b\&c\mcp.json",
        "--allowedTools",
        "mcp__ovs__*",
    ];
    let spec = SpawnSpec::new("claude")
        .args(&args)
        .path_env(dir.as_os_str())
        .cwd(&work);
    let sp = spawn_with(real_spawner(), spec).await.unwrap();
    let end = run_to_end(sp, &CancellationToken::new(), |_, _| {})
        .await
        .unwrap();
    assert_eq!(end, Ended::Exited(Some(0)));
    let got = recorded(&dir);
    eprintln!("recorded argv: {}", got["argv"]);
    assert_eq!(got["argv"], json!(args));
    assert_eq!(
        std::fs::canonicalize(got["cwd"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(&work).unwrap()
    );
}

// --- comments + send-to-agent over HTTP -------------------------------------------------------------------------

fn png_width(b: &[u8]) -> u32 {
    assert_eq!(&b[1..4], b"PNG");
    u32::from_be_bytes([b[16], b[17], b[18], b[19]])
}

/// Needs ffmpeg (OVS_FFMPEG). The frame at `at` is rendered at width 640: a comment at 42 (an empty spot) gets the
/// same PNG as `GET /api/frame?at=42&width=640`.
#[tokio::test(flavor = "multi_thread")]
async fn capture_frame_renders_api_frame_at_comment_at_width_640_into_cache_comments_id_png() {
    let (core, dir, seq) = boot(None).await;
    let r = core
        .post(
            "/api/comments",
            json!({ "sequence": seq, "comment": { "at": 42, "text": "shot" }, "captureFrame": true }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let c = r.json()["comment"].clone();
    let id = c["id"].as_str().unwrap();
    assert_eq!(c["screenshot"], format!("cache/comments/{id}.png"));
    let png = std::fs::read(dir.join("cache").join("comments").join(format!("{id}.png"))).unwrap();
    assert_eq!(png_width(&png), 640);
    let frame = core
        .get(&format!("/api/frame?sequence={seq}&at=42&width=640"))
        .await;
    assert_eq!(frame.status, 200);
    assert_eq!(frame.body, png);
    let saved = comments_of(&core, &seq);
    assert_eq!(
        saved.last().unwrap().screenshot.as_deref(),
        c["screenshot"].as_str()
    );
    let shot = core.get(&format!("/api/comments/{id}/screenshot")).await;
    assert_eq!(shot.status, 200);
    assert_eq!(shot.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(shot.body, png);
}

/// The frame at 10 shows a clip whose media file does not exist, so the render fails.
#[tokio::test(flavor = "multi_thread")]
async fn capture_frame_failure_still_creates_the_comment_screenshot_stays_null() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let add = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "m1", 0, 30)] }),
        )
        .await;
    assert_eq!(add.status, 200);
    let r = core
        .post(
            "/api/comments",
            json!({ "sequence": seq, "comment": { "at": 10, "text": "x" }, "captureFrame": true }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.json()["comment"]["screenshot"].is_null());
    let id = r.json()["comment"]["id"].as_str().unwrap().to_string();
    let shot = core.get(&format!("/api/comments/{id}/screenshot")).await;
    assert_eq!(shot.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn creates_and_lists_pending_comments() {
    let (core, _, seq) = boot(None).await;
    add_comments(&core, &seq, 2).await;
    let r = core.get("/api/comments?status=pending").await.json();
    let cs = r["comments"].as_array().unwrap();
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0]["sequence"], seq.as_str());
    assert_eq!(cs[0]["status"], "pending");
    assert_eq!(cs[0]["text"], "fix 0");
    assert_eq!(cs[0]["author"], "user");
    assert!(
        core.get("/api/comments?status=resolved").await.json()["comments"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

/// While the user talks to an agent in its own app, Send to agent goes to that connected session.
#[tokio::test(flavor = "multi_thread")]
async fn own_app_with_a_connected_agent_marks_sent_and_broadcasts_pending_edits() {
    let fake = FakeSpawner::new();
    let (core, _, seq) = boot(Some(fake.clone())).await;
    save_own_app(&core);
    let mut ws = core.events().await;
    add_comments(&core, &seq, 2).await;
    // The chat's own tools are connected as well; they are not who the user talks to there.
    core.handle().agents().register(AgentInfo {
        id: "a0".into(),
        client: "the-chat".into(),
        connected_at: "now".into(),
        in_app: true,
    });
    core.handle().agents().register(AgentInfo {
        id: "a1".into(),
        client: "claude-code".into(),
        connected_at: "now".into(),
        in_app: false,
    });
    let r = core
        .post(
            "/api/send-to-agent",
            json!({ "sequence": seq, "mode": "auto" }),
        )
        .await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json(),
        json!({ "via": "connected", "agent": "claude-code" })
    );
    assert!(fake.calls().is_empty());
    let statuses: Vec<String> = comments_of(&core, &seq)
        .iter()
        .map(|c| {
            serde_json::to_value(c.status)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(statuses, vec!["sent", "sent"]);
    let ev = ws.wait_for(|m| m["type"] == "pending_edits").await;
    assert_eq!(ev, json!({ "type": "pending_edits", "count": 2 }));
    assert!(
        core.get("/api/comments?status=pending").await.json()["comments"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mode_connected_without_an_agent_is_a_409_nothing_is_marked_sent() {
    let (core, _, seq) = boot(Some(FakeSpawner::new())).await;
    let ids = add_comments(&core, &seq, 1).await;
    let r = core
        .post(
            "/api/send-to-agent",
            json!({ "sequence": seq, "mode": "connected" }),
        )
        .await;
    assert_eq!(r.status, 409);
    assert_eq!(r.json()["error"]["code"], "NoAgent");
    assert_eq!(status_of(&core, &seq, &ids[0]), "pending");
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_sets_status_resolved_and_broadcasts_comments() {
    let (core, _, seq) = boot(None).await;
    let ids = add_comments(&core, &seq, 1).await;
    let mut ws = core.events().await;
    let r = core
        .post(
            &format!("/api/comments/{}/resolve", ids[0]),
            json!({ "resolution": "trimmed the intro" }),
        )
        .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["comment"]["status"], "resolved");
    assert_eq!(r.json()["comment"]["resolution"], "trimmed the intro");
    let c = comments_of(&core, &seq).remove(0);
    assert_eq!(c.resolution.as_deref(), Some("trimmed the intro"));
    assert_eq!(status_of(&core, &seq, &ids[0]), "resolved");
    let ev = ws.wait_for(|m| m["type"] == "comments").await;
    assert_eq!(ev, json!({ "type": "comments", "sequence": seq }));
    assert_eq!(
        core.post("/api/comments/nope/resolve", json!({ "resolution": "x" }))
            .await
            .status,
        404
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_hello_registers_an_agent_close_unregisters_both_broadcast_agents() {
    let (core, _, _) = boot(None).await;
    let mut listener = core.events().await;
    let mut mcp = core.events().await;
    use futures::SinkExt;
    mcp.ws
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({ "type": "hello", "client": "codex-mcp", "role": "agent" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    until("the agent", || core.handle().agents().list().len() == 1).await;
    assert_eq!(core.handle().agents().list()[0].client, "codex-mcp");
    listener
        .wait_for(|e| e["type"] == "agents" && e["agents"].as_array().unwrap().len() == 1)
        .await;
    let listed = core.get("/api/agents").await.json();
    assert_eq!(listed["agents"][0]["client"], "codex-mcp");
    mcp.ws.close(None).await.unwrap();
    until("no agent", || core.handle().agents().list().is_empty()).await;
    listener
        .wait_for(|e| e["type"] == "agents" && e["agents"].as_array().unwrap().is_empty())
        .await;
}

/// The chat's own `ovs mcp` says so in its hello, and is told apart from an agent in its own app.
#[tokio::test(flavor = "multi_thread")]
async fn the_chats_own_tools_are_marked_in_the_list() {
    let (core, _, _) = boot(None).await;
    let _own = hello(&core, "claude-code", Some("inApp"), "s1").await;
    let _app = hello(&core, "claude-code", Some("external"), "s2").await;
    until("both", || core.handle().agents().list().len() == 2).await;
    let listed = core.get("/api/agents").await.json();
    let marks: Vec<bool> = listed["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["inApp"] == true)
        .collect();
    assert_eq!(marks.iter().filter(|m| **m).count(), 1, "{listed}");
}

/// An agent's connection as `ovs mcp` opens it.
async fn hello(core: &Core, client: &str, side: Option<&str>, session: &str) -> Ws {
    use futures::SinkExt;
    let mut ws = core.events().await;
    ws.ws
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({ "type": "hello", "client": client, "role": "agent", "side": side, "session": session })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    ws
}

async fn begin(core: &Core, name: &str, session: &str) -> Value {
    let r = core
        .post(
            "/api/runs",
            json!({ "actor": { "kind": "agent", "name": name }, "description": "titles", "side": "external", "session": session }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

/// An agent in its own app that ends without a word (its window closed mid-run) holds neither the project nor the
/// person's own edits: its run ends, with what it did kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_leaves_without_a_word_ends_its_runs_and_lets_go() {
    let (core, _, seq) = boot(None).await;
    let mut gone = hello(&core, "claude-code", Some("external"), "s1").await;
    let _stays = hello(&core, "codex", Some("external"), "s2").await;
    until("both", || core.handle().agents().list().len() == 2).await;
    core.post(
        "/api/control/claim",
        json!({ "side": "external", "client": "claude-code" }),
    )
    .await;
    let run = begin(&core, "claude-code", "s1").await;
    assert_eq!(run["side"], "external");
    let other = begin(&core, "codex", "s2").await;
    let work = core.get("/api/agent-work").await.json();
    assert_eq!(work["editing"].as_array().unwrap().len(), 2);
    assert_eq!(work["editing"][0]["side"], "external");
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": { "kind": "agent", "name": "claude-code" }, "runId": run["id"], "ops": [
                { "op": "addTrack", "sequence": seq, "kind": "video", "name": "left behind" }] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());

    gone.ws.close(None).await.unwrap();
    let open = || {
        core.handle()
            .service()
            .agent_work()
            .editing
            .iter()
            .map(|e| e.run_id.clone())
            .collect::<Vec<_>>()
    };
    until("only the other's run", || {
        open() == vec![other["id"].as_str().unwrap().to_string()]
    })
    .await;
    // Another agent outside is still there, so the project stays with their side; what was done stays, to undo.
    assert_eq!(core.get("/api/control").await.json()["owner"], "external");
    core.post(
        &format!("/api/runs/{}/end", other["id"].as_str().unwrap()),
        json!({}),
    )
    .await;
    let u = core.post("/api/undo", json!({ "runId": run["id"] })).await;
    assert_eq!(u.json()["undone"], 1, "{}", u.text());
}

/// A connection that drops and comes back (the same session) keeps its run.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_connects_again_keeps_its_run() {
    let (core, _, _) = boot(None).await;
    let mut ws = hello(&core, "claude-code", Some("external"), "s1").await;
    until("connected", || core.handle().agents().list().len() == 1).await;
    core.post(
        "/api/control/claim",
        json!({ "side": "external", "client": "claude-code" }),
    )
    .await;
    begin(&core, "claude-code", "s1").await;
    ws.ws.close(None).await.unwrap();
    until("gone", || core.handle().agents().list().is_empty()).await;
    let mut again = hello(&core, "claude-code", Some("external"), "s1").await;
    tokio::time::sleep(std::time::Duration::from_millis(5600)).await;
    assert_eq!(core.handle().service().agent_work().editing.len(), 1);
    assert_eq!(core.get("/api/control").await.json()["owner"], "external");

    // The last one leaves for good: the project is free again.
    again.ws.close(None).await.unwrap();
    until("the run ended", || {
        core.handle().service().agent_work().editing.is_empty()
    })
    .await;
    until("free", || {
        core.handle().chat().control().owner == ovs_core::chat::Owner::None
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_studio_style_ws_hello_role_ui_or_no_role_is_not_an_agent_c1() {
    let fake = FakeSpawner::new();
    let (core, _, seq) = boot(Some(fake.clone())).await;
    save_own_app(&core);
    let ids = add_comments(&core, &seq, 1).await;
    use futures::SinkExt;
    let mut ui = core.events().await;
    ui.ws
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({ "type": "hello", "client": "studio", "role": "ui" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let mut legacy = core.events().await;
    legacy
        .ws
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({ "type": "hello", "client": "studio" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(core.handle().agents().list().is_empty());
    let r = core
        .post(
            "/api/send-to-agent",
            json!({ "sequence": seq, "mode": "auto" }),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NoAgent");
    assert_eq!(status_of(&core, &seq, &ids[0]), "pending");
    assert!(fake.calls().is_empty());
}

// --- contract cases (tests/contract/comments-agents.test.ts) ---------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn comments_validate_their_input_and_send_needs_something_pending() {
    let (core, _, seq) = boot(Some(FakeSpawner::new())).await;
    let full = core
        .post(
            "/api/comments",
            json!({ "sequence": seq, "actor": human(), "comment": {
                "at": 3, "text": "make the title bigger", "region": { "x": 0.1, "y": 0.2, "w": 0.3, "h": 0.4 }, "itemIds": ["i1"], "extra": 1
            } }),
        )
        .await
        .json()["comment"]
        .clone();
    assert_eq!(full["author"], "josh");
    assert_eq!(
        full["region"],
        json!({ "x": 0.1, "y": 0.2, "w": 0.3, "h": 0.4 })
    );
    assert_eq!(full["itemIds"], json!(["i1"]));
    assert!(
        full["drawing"].is_null() && full["screenshot"].is_null() && full["resolution"].is_null()
    );
    assert!(full.get("extra").is_none());
    assert!(full["createdAt"].as_str().unwrap().ends_with('Z'));
    let bad = core.get("/api/comments?status=bogus").await;
    assert_eq!(bad.status, 400);
    assert_eq!(
        core.post(
            "/api/comments",
            json!({ "sequence": "nope", "comment": { "at": 0, "text": "x" } })
        )
        .await
        .status,
        404
    );
    let neg = core
        .post(
            "/api/comments",
            json!({ "sequence": seq, "comment": { "at": -1 } }),
        )
        .await;
    assert_eq!(neg.status, 400);
    assert_eq!(
        neg.json()["error"]["message"],
        "comment.at: Number must be greater than or equal to 0"
    );
    let filtered = core
        .get(&format!(
            "/api/comments?sequence={}&status=pending",
            enc(&seq)
        ))
        .await
        .json();
    assert_eq!(filtered["comments"].as_array().unwrap().len(), 1);
    // Resolve everything, then nothing is pending.
    let id = full["id"].as_str().unwrap();
    core.post(
        &format!("/api/comments/{id}/resolve"),
        json!({ "resolution": "x", "actor": agent() }),
    )
    .await;
    let none = core
        .post("/api/send-to-agent", json!({ "sequence": seq }))
        .await;
    assert_eq!(none.status, 409);
    assert_eq!(none.json()["error"]["code"], "NothingPending");
    assert_eq!(
        core.post("/api/send-to-agent", json!({ "sequence": "nope" }))
            .await
            .status,
        404
    );
    assert_eq!(core.get("/api/comments/nope/screenshot").await.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_agent_without_a_command_is_400_invalid_and_leaves_comments_pending() {
    let fake = FakeSpawner::new();
    let (core, _, seq) = boot(Some(fake.clone())).await;
    let ids = add_comments(&core, &seq, 1).await;
    std::fs::write(
        core.home.path().join("settings.json"),
        json!({ "agent": "custom", "customCommand": null }).to_string(),
    )
    .unwrap();
    let r = core
        .post("/api/send-to-agent", json!({ "sequence": seq }))
        .await;
    assert_eq!(r.status, 400);
    assert_eq!(r.json()["error"]["code"], "Invalid");
    assert_eq!(status_of(&core, &seq, &ids[0]), "pending");
    assert!(fake.calls().is_empty());
}

/// The screenshot route reads only files that stay inside the project after resolving links: a junction (Windows)
/// or symlink under `cache/comments/` that points outside is refused (404), even though the path looks inside.
#[tokio::test(flavor = "multi_thread")]
async fn screenshot_route_refuses_a_link_that_points_outside_the_project() {
    let (core, dir, seq) = boot(None).await;
    let outside = core.tmp.path().join("밖 outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.png"), b"\x89PNG secret").unwrap();
    let comments = dir.join("cache").join("comments");
    std::fs::create_dir_all(&comments).unwrap();
    std::fs::write(comments.join("ok.png"), b"\x89PNG fine").unwrap();
    let link = comments.join("link");
    #[cfg(windows)]
    {
        let st = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(st.status.success(), "{st:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    assert!(link.join("secret.png").exists());
    let make = |shot: &str| json!({ "sequence": seq, "comment": { "at": 0, "text": "x", "screenshot": shot } });
    let inside = core
        .post("/api/comments", make("cache/comments/ok.png"))
        .await
        .json();
    let via_link = core
        .post("/api/comments", make("cache/comments/link/secret.png"))
        .await
        .json();
    let dotdot = core
        .post("/api/comments", make("../밖 outside/secret.png"))
        .await
        .json();
    let gone = core
        .post("/api/comments", make("cache/comments/missing.png"))
        .await
        .json();
    let get = |c: &Value| {
        format!(
            "/api/comments/{}/screenshot",
            c["comment"]["id"].as_str().unwrap()
        )
    };
    let ok = core.get(&get(&inside)).await;
    assert_eq!(ok.status, 200);
    assert_eq!(ok.body, b"\x89PNG fine");
    let refused = core.get(&get(&via_link)).await;
    assert_eq!(refused.status, 404, "{}", refused.text());
    assert!(
        refused.json()["error"]["message"]
            .as_str()
            .unwrap()
            .ends_with("has no screenshot")
    );
    assert_eq!(core.get(&get(&dotdot)).await.status, 404);
    let missing = core.get(&get(&gone)).await;
    assert_eq!(missing.status, 404);
    assert!(
        missing.json()["error"]["message"]
            .as_str()
            .unwrap()
            .ends_with("screenshot is missing")
    );
}
