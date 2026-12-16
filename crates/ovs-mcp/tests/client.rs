//! Port of `packages/mcp/test/client.test.ts` (4 cases).
use crate::common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ovs_core::process::SpawnSpec;
use ovs_core::{CoreHandle, McpLaunch};
use ovs_mcp::{ConnectOpts, CoreClient, McpOpts};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn the_mcp_server_spawns_a_detached_ovs_core_headless_and_attaches_to_it_it_never_runs_a_core_itself()
 {
    let home = Tmp::new("ovs-home-empty-"); // no session file here
    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let started: Arc<Mutex<Option<CoreHandle>>> = Arc::default();
    let rt = tokio::runtime::Handle::current();
    let (c2, s2, h2) = (calls.clone(), started.clone(), home.path().to_path_buf());
    let opts = McpOpts {
        connect: ConnectOpts {
            home: Some(home.path().to_path_buf()),
            launch: Some(McpLaunch {
                command: "ovs".into(),
                args: vec!["core".into(), "--headless".into()],
                env: None,
            }),
            interval: Some(Duration::from_millis(20)),
            // Stand-in for the detached process (the real one runs `ovs core --headless` on the default port).
            spawn: Some(Arc::new(move |spec: &SpawnSpec| {
                let mut argv = vec![spec.program.to_string_lossy().into_owned()];
                argv.extend(spec.args.iter().map(|a| a.to_string_lossy().into_owned()));
                assert!(
                    spec.env
                        .iter()
                        .any(|(k, v)| k == "OVS_HOME" && v == h2.as_os_str())
                );
                c2.lock().unwrap().push(argv);
                let (s3, h3) = (s2.clone(), h2.clone());
                rt.spawn(async move {
                    let c = core_in(&h3, None).await;
                    *s3.lock().unwrap() = Some(c);
                });
                Ok(())
            })),
            ..Default::default()
        },
        in_app: false,
    };
    let mcp = Mcp::connect("r36", opts).await;
    let r = mcp.tool("get_project", json!({})).await;
    let calls = calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    // `--port 0` follows when the default port is busy on this machine.
    assert_eq!(calls[0][1..3], ["core", "--headless"]);
    let core = started
        .lock()
        .unwrap()
        .take()
        .expect("the spawn started a core");
    // Attached to the spawned core: it answers (no project open yet).
    assert!(r.text.contains("NoProject"), "{}", r.text);
    mcp.close().await;
    core.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reopening_while_the_socket_is_still_connecting_raises_no_unhandled_error_and_ends_with_one_registration()
 {
    let home = Tmp::new("ovs-home-");
    let core = core_in(home.path(), None).await;
    let c = CoreClient::attach_home(home.path().to_path_buf())
        .await
        .unwrap()
        .unwrap();
    c.open_events("crash-test", Arc::new(|_| {}));
    // The first socket is connecting right now; replace it twice in a row.
    c.reopen_events();
    c.reopen_events();
    until("a registration", 2000, async || {
        (!core.agents().list().is_empty()).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let names: Vec<String> = core.agents().list().into_iter().map(|a| a.client).collect();
    assert_eq!(names, ["crash-test"]);
    c.close();
    core.shutdown().await.unwrap();
}

/// The TS client had a retry timer that could fire after a reopen and open a second socket (I9). Here one task owns
/// the socket, so a reconnect request while a socket is live replaces it rather than adding one.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_timer_that_fires_after_a_reopen_does_not_open_a_second_socket() {
    let home = Tmp::new("ovs-home-");
    let core = core_in(home.path(), None).await;
    let c = CoreClient::attach_home(home.path().to_path_buf())
        .await
        .unwrap()
        .unwrap();
    c.open_events("dup-test", Arc::new(|_| {}));
    until("a registration", 2000, async || {
        (!core.agents().list().is_empty()).then_some(())
    })
    .await;
    // Simulate the race: the socket is live, then a stale reconnect attempt runs (twice, and a second open_events).
    c.reopen_events();
    c.open_events("dup-test", Arc::new(|_| {}));
    c.reopen_events();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(core.agents().list().len(), 1);
    c.close();
    core.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_retries_on_the_new_core_even_when_the_events_socket_already_picked_up_the_new_session()
 {
    let home = Tmp::new("ovs-home-");
    let a = core_in(home.path(), None).await;
    let c = CoreClient::attach_home(home.path().to_path_buf())
        .await
        .unwrap()
        .unwrap();
    let old = c.target();
    a.shutdown().await.unwrap();
    let b = core_in(home.path(), None).await; // writes the new session file
    // The order seen under load: while the request to the old core is failing, the socket's reconnect timer
    // re-reads the session first, so the request's own refresh finds nothing new.
    assert!(c.refresh_session(false).await);
    let (status, body) = c.send_from(old, "GET", "/api/health", None).await.unwrap();
    assert_eq!(status, 200);
    let h: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(h["ok"], true);
    b.shutdown().await.unwrap();
}

/// A spawn hook that records each command line and starts an in-process core in its place (the stand-in for the
/// detached process: the desktop app, or `ovs core --headless`).
fn recording_spawn(
    home: &std::path::Path,
    calls: Arc<Mutex<Vec<Vec<String>>>>,
    started: Arc<Mutex<Vec<CoreHandle>>>,
) -> ovs_core::spawn_core::CoreSpawner {
    let rt = tokio::runtime::Handle::current();
    let h2 = home.to_path_buf();
    Arc::new(move |spec: &SpawnSpec| {
        let mut argv = vec![spec.program.to_string_lossy().into_owned()];
        argv.extend(spec.args.iter().map(|a| a.to_string_lossy().into_owned()));
        assert!(
            spec.env
                .iter()
                .any(|(k, v)| k == "OVS_HOME" && v == h2.as_os_str())
        );
        calls.lock().unwrap().push(argv);
        let (s3, h3) = (started.clone(), h2.clone());
        rt.spawn(async move {
            let c = core_in(&h3, None).await;
            s3.lock().unwrap().push(c);
        });
        Ok(())
    })
}

fn opts_with_spawn(home: &std::path::Path, spawn: ovs_core::spawn_core::CoreSpawner) -> McpOpts {
    McpOpts {
        connect: ConnectOpts {
            home: Some(home.to_path_buf()),
            interval: Some(Duration::from_millis(20)),
            spawn: Some(spawn),
            ..Default::default()
        },
        in_app: false,
    }
}

/// `<home>/app.json` as the desktop shell writes it on start: how to open OVS's window. `command` must exist.
fn write_app_json(home: &std::path::Path) -> String {
    let exe = home.join("Open VFX Studio.exe");
    std::fs::write(&exe, b"").unwrap();
    let command = exe.to_string_lossy().into_owned();
    std::fs::write(
        home.join("app.json"),
        serde_json::to_vec(&json!({ "command": command, "args": ["C:/내 앱/desktop"] })).unwrap(),
    )
    .unwrap();
    command
}

/// Every Claude Code session starts `ovs mcp`; with OVS closed, starting a session must not start a hidden core.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_starts_no_core() {
    let home = Tmp::new("ovs-home-quiet-");
    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let started: Arc<Mutex<Vec<CoreHandle>>> = Arc::default();
    let spawn = recording_spawn(home.path(), calls.clone(), started.clone());
    let mcp = Mcp::connect("quiet", opts_with_spawn(home.path(), spawn)).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let n = calls.lock().unwrap().len();
    mcp.close().await;
    let cores = std::mem::take(&mut *started.lock().unwrap());
    for c in cores {
        c.shutdown().await.unwrap();
    }
    assert_eq!(n, 0, "a core was started when the session started");
}

/// With OVS closed, the first tool call opens the OVS window (the app the shell recorded), not a hidden core.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_call_with_ovs_closed_opens_the_ovs_window() {
    let home = Tmp::new("ovs-home-app-");
    let app = write_app_json(home.path());
    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let started: Arc<Mutex<Vec<CoreHandle>>> = Arc::default();
    let spawn = recording_spawn(home.path(), calls.clone(), started.clone());
    let mcp = Mcp::connect("opener", opts_with_spawn(home.path(), spawn)).await;
    let r = mcp.tool("get_project", json!({})).await;
    let calls = calls.lock().unwrap().clone();
    mcp.close().await;
    let cores = std::mem::take(&mut *started.lock().unwrap());
    for c in cores {
        c.shutdown().await.unwrap();
    }
    assert_eq!(calls, vec![vec![app, "C:/내 앱/desktop".to_string()]]);
    assert!(r.text.contains("NoProject"), "{}", r.text);
}

/// The user closes OVS (its core goes away); the agent's next call opens the window again and goes to the new core.
#[tokio::test(flavor = "multi_thread")]
async fn after_ovs_closes_the_next_tool_call_opens_it_again() {
    let home = Tmp::new("ovs-home-reopen-");
    let app = write_app_json(home.path());
    let first = core_in(home.path(), None).await;
    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let started: Arc<Mutex<Vec<CoreHandle>>> = Arc::default();
    let spawn = recording_spawn(home.path(), calls.clone(), started.clone());
    let mcp = Mcp::connect("reopen", opts_with_spawn(home.path(), spawn)).await;
    let r = mcp.tool("get_project", json!({})).await;
    assert!(r.text.contains("NoProject"), "{}", r.text);
    assert!(calls.lock().unwrap().is_empty());
    first.shutdown().await.unwrap();
    let r = mcp.tool("get_project", json!({})).await;
    let calls = calls.lock().unwrap().clone();
    mcp.close().await;
    let cores = std::mem::take(&mut *started.lock().unwrap());
    for c in cores {
        c.shutdown().await.unwrap();
    }
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0][0], app);
    assert!(r.text.contains("NoProject"), "{}", r.text);
}

/// The session started while OVS was closed; when the user opens OVS, the session attaches by itself (so it hears the
/// user's review comments and Stop) without starting anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_attaches_when_ovs_opens_later() {
    let home = Tmp::new("ovs-home-later-");
    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let started: Arc<Mutex<Vec<CoreHandle>>> = Arc::default();
    let spawn = recording_spawn(home.path(), calls.clone(), started.clone());
    let mcp = Mcp::connect("later", opts_with_spawn(home.path(), spawn)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(mcp.server.client().await.is_none());
    let core = core_in(home.path(), None).await;
    let attached = until("the session attaches", 8000, async || {
        mcp.server.client().await.map(|c| c.target().port)
    })
    .await;
    assert_eq!(attached, core.port);
    assert!(calls.lock().unwrap().is_empty());
    mcp.close().await;
    core.shutdown().await.unwrap();
}
