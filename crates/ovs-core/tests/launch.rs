//! Ports of `packages/core/test/mcpLaunch.test.ts` (R33) and `spawnCore.test.ts` (R36), plus a detached launch of a
//! fake `ovs` binary.
//!
//! R33 in Rust: `ovs` is one native binary, so the MCP launch command is the absolute path of the running binary plus
//! `mcp` (no PATH lookup, no node + `bin/ovs.mjs`, no `ELECTRON_RUN_AS_NODE`). Each TS case keeps its intent against
//! that rule; the mapping is in the task report.
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ovs_core::mcp_launch::{McpLaunch, McpLaunchOpts, mcp_launch_command_with, ovs_exe};
use ovs_core::session::{Session, read_session, write_session};
use ovs_core::spawn_core::{CoreProbe, StartDetachedCoreOpts, live_session, probe_session};
use ovs_core::{
    CoreHandle, CoreOpts, SpawnSpec, core_launch_command, mcp_launch_command, start_core,
    start_detached_core,
};
use serde_json::{Value, json};

fn me() -> PathBuf {
    std::env::current_exe().unwrap()
}

// --- mcpLaunchCommand (R33) ---------------------------------------------------------------------------------

/// TS: "uses `ovs mcp` when an ovs executable is on PATH". Rust never consults PATH (another `ovs` there may be a
/// different version): with an `ovs` shim on PATH-like dirs around, the command is still the running binary.
#[test]
fn uses_the_running_ovs_binary_never_an_ovs_found_on_path() {
    let dir = Tmp::new("ovs-path-");
    std::fs::write(
        dir.path()
            .join(if cfg!(windows) { "ovs.cmd" } else { "ovs" }),
        "#!/bin/sh\n",
    )
    .unwrap();
    let l = mcp_launch_command().unwrap();
    assert_ne!(l.command, "ovs");
    assert_eq!(PathBuf::from(&l.command), me());
    assert_eq!(l.args, vec!["mcp"]);
}

/// TS: "falls back to node + the absolute path of bin/ovs.mjs". Rust: the absolute path of the binary, args `mcp`.
#[test]
fn is_the_absolute_path_of_the_running_binary_with_the_mcp_subcommand() {
    let l = mcp_launch_command().unwrap();
    assert!(Path::new(&l.command).is_absolute());
    assert_eq!(l.args, vec!["mcp"]);
    assert_eq!(
        core_launch_command(&McpLaunchOpts::default()).unwrap().args,
        vec!["core", "--headless"]
    );
}

/// TS: "the fallback bin exists in the source tree". Rust: the command exists and needs no env.
#[test]
fn the_command_exists_and_needs_no_env() {
    let l = mcp_launch_command().unwrap();
    assert!(Path::new(&l.command).is_file());
    assert!(l.env.is_none());
    let v = serde_json::to_value(&l).unwrap();
    assert_eq!(v, json!({ "command": l.command, "args": ["mcp"] }));
}

/// TS: "still finds the bin from a simulated bundle location (apps/desktop/dist/main.cjs)". Rust: the desktop shell
/// may hand over a relative path to its bundled `ovs`; it is made absolute.
#[test]
fn a_relative_binary_path_from_a_bundle_location_is_made_absolute() {
    let rel = Path::new("apps")
        .join("desktop")
        .join("resources")
        .join("ovs.exe");
    let l = mcp_launch_command_with(&McpLaunchOpts {
        exe: Some(rel.clone()),
    })
    .unwrap();
    assert!(Path::new(&l.command).is_absolute());
    assert!(Path::new(&l.command).ends_with(&rel));
}

/// TS: "OVS_CLI_BIN overrides discovery". Rust: an injected binary overrides the running one.
#[test]
fn an_injected_binary_overrides_the_running_one() {
    let other = Tmp::new("ovs-bin-");
    let exe = other.path().join("내 ovs").join("ovs.exe");
    let o = McpLaunchOpts {
        exe: Some(exe.clone()),
    };
    assert_eq!(ovs_exe(&o).unwrap(), exe);
    assert_eq!(
        mcp_launch_command_with(&o).unwrap(),
        McpLaunch {
            command: exe.to_string_lossy().into_owned(),
            args: vec!["mcp".into()],
            env: None
        }
    );
}

/// TS: "under Electron runs execPath as node via ELECTRON_RUN_AS_NODE". Rust: the native binary needs no such env,
/// even when it ships inside the Electron app.
#[test]
fn never_sets_electron_run_as_node_even_for_a_binary_inside_the_electron_app() {
    let l = mcp_launch_command_with(&McpLaunchOpts {
        exe: Some(PathBuf::from(
            "/Applications/OVS.app/Contents/Resources/ovs",
        )),
    })
    .unwrap();
    assert!(l.env.is_none());
    assert!(
        !serde_json::to_string(&l)
            .unwrap()
            .contains("ELECTRON_RUN_AS_NODE")
    );
}

// --- startDetachedCore (R36) --------------------------------------------------------------------------------

/// The core a stand-in started. Its session file is there, and so seen, a moment before the stand-in has the handle.
async fn handle_of(started: &Mutex<Option<CoreHandle>>) -> CoreHandle {
    for _ in 0..1500 {
        if let Some(h) = started.lock().unwrap().take() {
            return h;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the core did not start");
}

#[tokio::test(flavor = "multi_thread")]
async fn spawns_ovs_core_headless_and_resolves_once_the_core_is_live() {
    let home = Tmp::new("ovs home 홈 ");
    let calls: Arc<Mutex<Vec<SpawnSpec>>> = Arc::default();
    let started: Arc<Mutex<Option<CoreHandle>>> = Arc::default();
    let (c2, s2, h2) = (calls.clone(), started.clone(), home.path().to_path_buf());
    let rt = tokio::runtime::Handle::current();
    let session = start_detached_core(StartDetachedCoreOpts {
        // The default port may be busy on this machine; these cases are about the command, not the port.
        port_free: Some(|_| true),
        home: Some(home.path().to_path_buf()),
        // Stand-in for the detached process: a core that comes up a little later.
        spawn: Some(Arc::new(move |spec: &SpawnSpec| {
            c2.lock().unwrap().push(spec.clone());
            let (s3, h3) = (s2.clone(), h2.clone());
            rt.spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let h = start_core(CoreOpts {
                    port: Some(0),
                    ovs_home: Some(h3),
                    ..Default::default()
                })
                .await
                .unwrap();
                *s3.lock().unwrap() = Some(h);
            });
            Ok(())
        })),
        interval: Duration::from_millis(10),
        ..Default::default()
    })
    .await
    .unwrap();
    let h = handle_of(&started).await;
    assert_eq!(session.port, h.port);
    assert_eq!(session.token, h.token);
    assert_eq!(session.version.as_deref(), Some(ovs_core::VERSION));
    assert_eq!(read_session(home.path()), Some(session.clone()));
    assert_eq!(probe_session(home.path()).await, CoreProbe::Live(session));
    let calls = calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    let l = core_launch_command(&McpLaunchOpts::default()).unwrap();
    assert_eq!(calls[0].program.to_string_lossy(), l.command);
    assert_eq!(calls[0].args, vec!["core", "--headless"]);
    assert_eq!(l.args[l.args.len() - 2..], ["core", "--headless"]);
    assert!(
        calls[0]
            .env
            .iter()
            .any(|(k, v)| k == "OVS_HOME" && Path::new(v) == home.path())
    );
    assert_eq!(
        calls[0].cwd.as_deref(),
        Some(home.path()),
        "in OVS's folder, not in the one of whoever asked"
    );
    h.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn times_out_with_a_clear_error_when_no_core_comes_up() {
    let home = Tmp::new("ovs-home-");
    let e = start_detached_core(StartDetachedCoreOpts {
        // The default port may be busy on this machine; these cases are about the command, not the port.
        port_free: Some(|_| true),
        home: Some(home.path().to_path_buf()),
        spawn: Some(Arc::new(|_: &SpawnSpec| Ok(()))),
        timeout: Duration::from_millis(100),
        interval: Duration::from_millis(10),
        ..Default::default()
    })
    .await
    .unwrap_err();
    assert!(
        e.to_string()
            .starts_with("could not start a headless OVS core ("),
        "{e}"
    );
    assert!(
        e.to_string()
            .ends_with("core --headless); is port 47811 in use?")
    );
}

/// A fake `ovs` (a `.cmd` shim on Windows, a shell script elsewhere, both running node) in a folder whose path has a
/// space: it records its argv, writes `<OVS_HOME>/session.json` and answers `/api/health` with its token and this
/// build's version.
fn fake_ovs(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("fake-core.cjs"),
        r#"const fs = require('fs'); const path = require('path'); const http = require('http');
const home = process.env.OVS_HOME;
fs.writeFileSync(path.join(__dirname, 'argv.json'), JSON.stringify(process.argv.slice(2)));
const srv = http.createServer((req, res) => {
  if (req.url === '/quit') { res.end('bye'); srv.close(); process.exit(0); }
  const ok = req.url === '/api/health' && req.headers.authorization === 'Bearer fake-token';
  res.writeHead(ok ? 200 : 401, { 'content-type': 'application/json' });
  res.end(JSON.stringify({ ok, version: '__OVS_VERSION__' }));
});
srv.listen(0, '127.0.0.1', () => {
  fs.mkdirSync(home, { recursive: true });
  fs.writeFileSync(path.join(home, 'session.json'), JSON.stringify({ port: srv.address().port, token: 'fake-token', pid: process.pid }));
});
setTimeout(() => process.exit(0), 30000);
"#
        .replace("__OVS_VERSION__", ovs_core::VERSION),
    )
    .unwrap();
    let node = node();
    #[cfg(windows)]
    {
        let f = dir.join("ovs.cmd");
        std::fs::write(
            &f,
            format!(
                "@echo off\r\n\"{}\" \"%~dp0fake-core.cjs\" %*\r\n",
                node.display()
            ),
        )
        .unwrap();
        f
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let f = dir.join("ovs");
        std::fs::write(
            &f,
            format!(
                "#!/bin/sh\nexec \"{}\" \"$(dirname \"$0\")/fake-core.cjs\" \"$@\"\n",
                node.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        f
    }
}

/// R36 with the real detached spawn: the fake binary starts in its own process group with no stdio, keeps running
/// after the call returned (nothing holds or kills it), and its session is returned once `/api/health` answers.
#[tokio::test(flavor = "multi_thread")]
async fn starts_a_fake_ovs_binary_detached_and_returns_its_live_session() {
    let tmp = Tmp::new("ovs-detached-");
    let bin = tmp.path().join("fake ovs bin");
    let exe = fake_ovs(&bin);
    let home = tmp.path().join("ovs home & 홈");
    let launch = core_launch_command(&McpLaunchOpts { exe: Some(exe) }).unwrap();
    let session = start_detached_core(StartDetachedCoreOpts {
        // The default port may be busy on this machine; these cases are about the command, not the port.
        port_free: Some(|_| true),
        home: Some(home.clone()),
        launch: Some(launch),
        timeout: Duration::from_secs(20),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(session.token, "fake-token");
    assert_ne!(session.pid, std::process::id());
    let argv: Vec<String> =
        serde_json::from_str(&std::fs::read_to_string(bin.join("argv.json")).unwrap()).unwrap();
    assert_eq!(argv, vec!["core", "--headless"]);
    // Still alive a moment later: the spawn kept no handle that could kill it.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(live_session(&home).await, Some(session.clone()));
    let bye = http(session.port, "GET", "/quit", &[], None).await;
    assert_eq!(bye.status, 200);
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

/// Version check: a live core that reports another version (or none: older than the field) is `Stale`, never
/// `live_session`; `start_detached_core` leaves it running and starts this build's core next to it with `--port 0`,
/// which takes over `session.json`.
#[tokio::test(flavor = "multi_thread")]
async fn a_core_of_another_version_is_never_reused_and_a_new_core_starts_next_to_it() {
    assert_eq!(
        probe_session(Tmp::new("ovs-nothing-").path()).await,
        CoreProbe::None
    );
    for (health, version) in [
        (
            json!({ "ok": true, "version": "0.0.0-old" }),
            Some("0.0.0-old"),
        ),
        (json!({ "ok": true, "pid": 4242, "project": null }), None),
    ] {
        let home = Tmp::new("ovs-stale-");
        let old = Session {
            port: fake_health_server(health).await,
            token: "old".into(),
            pid: 4242,
            version: version.map(str::to_string),
        };
        write_session(home.path(), &old).unwrap();
        assert_eq!(
            probe_session(home.path()).await,
            CoreProbe::Stale {
                session: old.clone(),
                version: version.map(str::to_string)
            }
        );
        assert_eq!(live_session(home.path()).await, None);

        let calls: Arc<Mutex<Vec<SpawnSpec>>> = Arc::default();
        let started: Arc<Mutex<Option<CoreHandle>>> = Arc::default();
        let (c2, s2, h2) = (calls.clone(), started.clone(), home.path().to_path_buf());
        let rt = tokio::runtime::Handle::current();
        let session = start_detached_core(StartDetachedCoreOpts {
            home: Some(home.path().to_path_buf()),
            spawn: Some(Arc::new(move |spec: &SpawnSpec| {
                c2.lock().unwrap().push(spec.clone());
                let (s3, h3) = (s2.clone(), h2.clone());
                rt.spawn(async move {
                    let h = start_core(CoreOpts {
                        port: Some(0),
                        ovs_home: Some(h3),
                        ..Default::default()
                    })
                    .await
                    .unwrap();
                    *s3.lock().unwrap() = Some(h);
                });
                Ok(())
            })),
            interval: Duration::from_millis(10),
            ..Default::default()
        })
        .await
        .unwrap();
        let h = handle_of(&started).await;
        assert_eq!(session.port, h.port);
        assert_ne!(session.port, old.port);
        assert_eq!(
            calls.lock().unwrap()[0].args,
            vec!["core", "--headless", "--port", "0"]
        );
        assert_eq!(probe_session(home.path()).await, CoreProbe::Live(session));
        h.shutdown().await.unwrap();
    }
}

/// Something with no session file holds the default port (an old core left running, another program): the new core
/// starts on a free port instead of failing with "is port 47811 in use?" (found testing as a new user: an orphaned
/// TypeScript-era core stopped `ovs studio` and the MCP tools).
#[tokio::test(flavor = "multi_thread")]
async fn a_busy_default_port_starts_the_core_on_a_free_port() {
    // May fail when something already holds it: either way the port is busy for the rest of the test.
    let _hold = std::net::TcpListener::bind(("127.0.0.1", ovs_core::DEFAULT_PORT));
    assert!(std::net::TcpListener::bind(("127.0.0.1", ovs_core::DEFAULT_PORT)).is_err());
    let home = Tmp::new("ovs-busy-port-");
    let calls: Arc<Mutex<Vec<SpawnSpec>>> = Arc::default();
    let started: Arc<Mutex<Option<CoreHandle>>> = Arc::default();
    let (c2, s2, h2) = (calls.clone(), started.clone(), home.path().to_path_buf());
    let rt = tokio::runtime::Handle::current();
    let session = start_detached_core(StartDetachedCoreOpts {
        home: Some(home.path().to_path_buf()),
        spawn: Some(Arc::new(move |spec: &SpawnSpec| {
            c2.lock().unwrap().push(spec.clone());
            let (s3, h3) = (s2.clone(), h2.clone());
            rt.spawn(async move {
                let h = start_core(CoreOpts {
                    port: Some(0),
                    ovs_home: Some(h3),
                    ..Default::default()
                })
                .await
                .unwrap();
                *s3.lock().unwrap() = Some(h);
            });
            Ok(())
        })),
        interval: Duration::from_millis(10),
        ..Default::default()
    })
    .await
    .unwrap();
    let h = handle_of(&started).await;
    assert_eq!(session.port, h.port);
    let args = calls.lock().unwrap()[0].args.clone();
    h.shutdown().await.unwrap();
    assert_eq!(args, vec!["core", "--headless", "--port", "0"]);
}
