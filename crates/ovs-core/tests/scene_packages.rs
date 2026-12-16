//! install_scene_package (motion graphics 2, goal 4): an agent installs npm packages for the project's scenes with the
//! Node OVS manages. The checked libraries install at once; anything else waits for the user's yes (like models with
//! code). npm never runs install scripts, and only registry packages by name are accepted.
use crate::common;

use common::*;
use serde_json::{Value, json};
use std::sync::Arc;

fn agent() -> Value {
    json!({ "kind": "agent", "name": "claude-test" })
}

async fn boot() -> (Core, Arc<FakeSpawner>, std::path::PathBuf) {
    let spawner = FakeSpawner::new();
    let home = Tmp::new("ovs-home-pkg-");
    let runtime = ovs_core::acp_launch::AcpRuntime {
        node: Some(home.path().join("node 런타임").join("node.exe")),
        agents_dir: home.path().join("agents"),
    };
    let core = Core::boot_with(Boot {
        spawner: Some(spawner.clone()),
        agent_runtime: Some(runtime),
        home: Some(home),
        ..Default::default()
    })
    .await;
    let (dir, _, _) = core.with_project().await;
    (core, spawner, dir)
}

async fn job_end(core: &Core, id: &str) -> Value {
    for _ in 0..1000 {
        let j = core.get(&format!("/api/jobs/{id}")).await.json();
        if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
            return j;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("job {id} did not end");
}

fn norm(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checked_library_installs_at_once_with_npm_and_no_scripts() {
    let (core, spawner, dir) = boot().await;
    let r = core
        .post(
            "/api/scene-packages",
            json!({ "name": "three", "version": "0.187.0", "actor": agent() }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let job = r.json();
    let call = spawner.wait_calls(1).await.remove(0);
    assert!(call.program.ends_with("node.exe"), "{}", call.program);
    assert!(
        norm(&call.args[0]).ends_with("node_modules/npm/bin/npm-cli.js"),
        "{:?}",
        call.args
    );
    for want in [
        "install",
        "three@0.187.0",
        "--ignore-scripts",
        "--no-audit",
        "--no-fund",
        "--prefix",
    ] {
        assert!(
            call.args.iter().any(|a| a == want),
            "{want} in {:?}",
            call.args
        );
    }
    let prefix = &call.args[call.args.iter().position(|a| a == "--prefix").unwrap() + 1];
    assert_eq!(norm(prefix), norm(&dir.to_string_lossy()));
    assert_eq!(
        norm(&call.cwd.clone().unwrap().to_string_lossy()),
        norm(&dir.to_string_lossy())
    );
    // The project gets a package.json of its own, so npm never installs into a folder above it.
    let pj: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("package.json")).unwrap()).unwrap();
    assert_eq!(pj["private"], json!(true));
    call.finish(0).await;
    let j = job_end(&core, job["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
}

#[tokio::test(flavor = "multi_thread")]
async fn any_other_package_waits_for_the_users_yes() {
    let (core, spawner, _dir) = boot().await;
    let r = core
        .post(
            "/api/scene-packages",
            json!({ "name": "@scope/pretty-charts", "actor": agent() }),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");
    assert!(spawner.calls().is_empty());
    let list = core.get("/api/models/approvals").await.json();
    let a = &list["approvals"][0];
    assert_eq!(a["kind"], "scenePackage");
    assert_eq!(a["name"], "@scope/pretty-charts@latest");
    assert_eq!(a["client"], "claude-test");
    // Asking again does not ask the user twice.
    core.post(
        "/api/scene-packages",
        json!({ "name": "@scope/pretty-charts", "actor": agent() }),
    )
    .await;
    assert_eq!(
        core.get("/api/models/approvals").await.json()["approvals"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let id = a["id"].as_str().unwrap();
    let yes = core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(yes.status, 200, "{}", yes.text());
    let call = spawner.wait_calls(1).await.remove(0);
    assert!(
        call.args.iter().any(|a| a == "@scope/pretty-charts@latest"),
        "{:?}",
        call.args
    );
    call.finish(0).await;
    assert_eq!(
        job_end(&core, yes.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_installs_anything_without_being_asked() {
    let (core, spawner, _dir) = boot().await;
    let r = core
        .post("/api/scene-packages", json!({ "name": "left-pad" }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    spawner.wait_calls(1).await[0].finish(0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_registry_packages_by_name_and_version() {
    let (core, spawner, _dir) = boot().await;
    for (name, version) in [
        ("../evil", None),
        ("file:../x", None),
        ("Three", None),
        ("three", Some("git+https://example.com/x.git")),
        ("three", Some("https://example.com/x.tgz")),
        ("three", Some("file:../x")),
        ("three", Some("1.0.0 --global")),
        ("three", Some("npm:other@1")),
    ] {
        let r = core
            .post(
                "/api/scene-packages",
                json!({ "name": name, "version": version, "actor": agent() }),
            )
            .await;
        assert_eq!(r.status, 400, "{name} {version:?}: {}", r.text());
    }
    assert!(spawner.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_install_says_what_npm_said() {
    let (core, spawner, _dir) = boot().await;
    let r = core
        .post(
            "/api/scene-packages",
            json!({ "name": "d3", "actor": agent() }),
        )
        .await;
    let call = spawner.wait_calls(1).await.remove(0);
    call.write_stderr("npm error 404 Not Found - GET https://registry.npmjs.org/d3\n")
        .await;
    call.finish(1).await;
    let j = job_end(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed");
    assert!(
        j["error"].as_str().unwrap().contains("404 Not Found"),
        "{j}"
    );
}

/// Review minor: the yes installs into the project the agent asked for, even when the user has opened another since.
#[tokio::test(flavor = "multi_thread")]
async fn a_yes_installs_into_the_project_that_asked() {
    let (core, spawner, asked_in) = boot().await;
    let r = core
        .post(
            "/api/scene-packages",
            json!({ "name": "pretty-charts", "actor": agent() }),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let (other, _, _) = core.with_project().await;
    assert_ne!(
        norm(&other.to_string_lossy()),
        norm(&asked_in.to_string_lossy())
    );
    let id = core.get("/api/models/approvals").await.json()["approvals"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let yes = core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(yes.status, 200, "{}", yes.text());
    let call = spawner.wait_calls(1).await.remove(0);
    let prefix = &call.args[call.args.iter().position(|a| a == "--prefix").unwrap() + 1];
    assert_eq!(norm(prefix), norm(&asked_in.to_string_lossy()));
    call.finish(0).await;
}
