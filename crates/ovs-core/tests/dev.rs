//! Developer mode (spec: Open-VFX-Studio-dev specs/2026-12-07-developer-mode-design.md): a setting that tells agents the
//! user is developing OVS itself, plus developer tools.
use crate::common;

use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn developer_mode_is_off_until_switched_on() {
    let core = Core::boot().await;
    assert_eq!(
        core.get("/api/settings").await.json()["developerMode"],
        false
    );
    assert_eq!(
        core.get("/api/dev/info").await.json()["developerMode"],
        false
    );
    let r = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "developerMode": true })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        core.get("/api/settings").await.json()["developerMode"],
        true
    );
    let info = core.get("/api/dev/info").await.json();
    assert_eq!(info["developerMode"], true);
    assert!(info["version"].is_string(), "{info}");
    // Tests run from the repository: its folder is the source.
    let src = info["sourceDir"].as_str().unwrap().to_string();
    assert!(
        std::path::Path::new(&src).join("CONTRIBUTING.md").is_file(),
        "{src}"
    );
    core.with_project().await;
    assert_eq!(core.get("/api/status").await.json()["developerMode"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_is_refused_unless_developer_mode_is_on() {
    let core = Core::boot().await;
    let r = core.post("/api/dev/restart", json!({})).await;
    assert_eq!(r.status, 409, "{}", r.text());
    core.api(
        "PUT",
        "/api/settings",
        Some(json!({ "developerMode": true })),
    )
    .await;
    let r = core.post("/api/dev/restart", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    // The core stops serving (the desktop shell then starts the new build).
    let mut stopped = false;
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if tokio::net::TcpStream::connect(("127.0.0.1", core.port))
            .await
            .is_err()
        {
            stopped = true;
            break;
        }
    }
    assert!(stopped, "the core is still serving");
}

#[test]
fn the_guidance_names_the_source_or_says_there_is_none() {
    let with = ovs_core::dev::agent_guidance(Some(std::path::Path::new("C:/src/내 OVS")));
    assert!(with.contains("developing OVS itself"), "{with}");
    assert!(with.contains("C:/src/내 OVS"), "{with}");
    assert!(with.contains("CONTRIBUTING.md"), "{with}");
    let without = ovs_core::dev::agent_guidance(None);
    assert!(without.contains("not on this computer"), "{without}");
}
