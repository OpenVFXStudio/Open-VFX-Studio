//! install_scene_package (motion graphics 2, goal 4): an agent installs npm packages for the project's scenes with the
//! Node OVS manages. The five libraries OVS ships need no install; anything else waits for the user's yes (like models
//! with code), who sees the exact version, who published it and how many packages come along. Only registry packages by
//! name are accepted. What the script given to Node does is in scripts/scene-packages.test.ts.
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
    let node = home.path().join("node 런타임").join("node.exe");
    let core = Core::boot_with(Boot {
        spawner: Some(spawner.clone()),
        node: Some(node),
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

/// Answers the look at npm (the `n`th spawn) as the script does: the exact version, its publisher, what comes along.
async fn looked(spawner: &FakeSpawner, n: usize, version: &str) -> Arc<FakeCall> {
    let call = spawner.wait_calls(n).await.remove(n - 1);
    assert!(call.args.iter().any(|a| a == "look"), "{:?}", call.args);
    call.write_stdout(&format!(
        "{}\n",
        json!({ "version": version, "publisher": "goodboy", "along": 11 })
    ))
    .await;
    call.finish(0).await;
    call
}

/// Asks for `body` as an agent while npm says the package is at `version`.
async fn ask(core: &Core, spawner: &FakeSpawner, body: Value, version: &str) -> Resp {
    let n = spawner.calls().len() + 1;
    let (r, _) = tokio::join!(
        core.post("/api/scene-packages", body),
        looked(spawner, n, version)
    );
    r
}

/// The libraries OVS ships come from OVS: asking for one installs nothing from npm.
#[tokio::test(flavor = "multi_thread")]
async fn a_shipped_library_comes_from_ovs() {
    let (core, spawner, dir) = boot().await;
    for (name, _) in ovs_core::scene_packages::SHIPPED {
        let r = core
            .post(
                "/api/scene-packages",
                json!({ "name": name, "actor": agent() }),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(r.json()["shipped"], true, "{}", r.text());
        assert!(r.json()["version"].is_string(), "{}", r.text());
    }
    assert!(spawner.calls().is_empty());
    assert!(!dir.join("package.json").exists());
    // Its own copy (for three's add-ons, or another version) is a package from npm like any other: the user is asked.
    let body = json!({ "name": "three", "version": "0.187.0", "actor": agent() });
    let r = ask(&core, &spawner, body, "0.187.0").await;
    assert_eq!(r.status, 409, "{}", r.text());
}

/// With "install without asking" on, the version npm named installs at once, and nobody is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_package_installs_at_once_when_the_user_lets_agents_install() {
    let (core, spawner, _) = boot().await;
    let_agents_install(&core).await;
    let body = json!({ "name": "pretty-charts", "actor": agent() });
    let r = ask(&core, &spawner, body, "2.3.4").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["kind"], "install-scene-package", "{}", r.text());
    let list = core.get("/api/models/approvals").await.json();
    assert_eq!(list["approvals"], json!([]));
    let call = spawner.wait_calls(2).await.remove(1);
    let args = &call.args;
    assert!(args.iter().any(|a| a == "pretty-charts@2.3.4"), "{args:?}");
}

/// Only the user turns it on: an agent's request is refused.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_does_not_let_itself_install() {
    let (core, _, _) = boot().await;
    let body = json!({ "installWithoutAsking": true, "actor": agent() });
    let r = core.api("PUT", "/api/settings", Some(body)).await;
    assert_eq!(r.status, 403, "{}", r.text());
    let now = core.get("/api/settings").await.json();
    assert_eq!(now["installWithoutAsking"], false);
}

/// The versions named are those OVS's own build has.
#[test]
fn the_shipped_versions_are_the_built_ones() {
    let modules = repo_root().join("packages/scene/node_modules");
    let names: Vec<&str> = ovs_core::scene_packages::SHIPPED
        .iter()
        .map(|x| x.0)
        .collect();
    assert_eq!(names, ovs_render::scene::SCENE_LIBS);
    for (name, version) in ovs_core::scene_packages::SHIPPED {
        let p = std::fs::read_to_string(modules.join(name).join("package.json")).unwrap();
        let p: Value = serde_json::from_str(&p).unwrap();
        assert_eq!(p["version"], version, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn any_other_package_waits_for_the_users_yes() {
    let (core, spawner, dir) = boot().await;
    let body = json!({ "name": "@scope/pretty-charts", "actor": agent() });
    let r = ask(&core, &spawner, body.clone(), "2.3.4").await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");
    let look = spawner.calls().remove(0);
    assert!(look.program.ends_with("node.exe"), "{}", look.program);
    assert!(
        look.args
            .iter()
            .any(|a| norm(a).ends_with("node_modules/npm")),
        "{:?}",
        look.args
    );
    // Looked up in an empty folder, never in the project.
    let project = norm(&dir.to_string_lossy());
    assert!(!look.args.iter().any(|a| norm(a) == project));
    assert!(!dir.join("package.json").exists());

    // The question names the exact version, who published it and how many packages come along.
    let list = core.get("/api/models/approvals").await.json();
    let a = &list["approvals"][0];
    assert_eq!(a["kind"], "scenePackage");
    assert_eq!(a["name"], "@scope/pretty-charts 2.3.4");
    assert_eq!(a["client"], "claude-test");
    assert_eq!(a["package"], json!({ "publisher": "goodboy", "along": 11 }));
    // Asking again does not ask the user twice.
    ask(&core, &spawner, body, "2.3.4").await;
    let list = core.get("/api/models/approvals").await.json();
    assert_eq!(list["approvals"].as_array().unwrap().len(), 1);

    let id = a["id"].as_str().unwrap();
    let yes = core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(yes.status, 200, "{}", yes.text());
    let call = spawner.wait_calls(3).await.remove(2);
    for want in [
        "install",
        "@scope/pretty-charts@2.3.4",
        "https://registry.npmjs.org/",
    ] {
        assert!(
            call.args.iter().any(|a| a == want),
            "{want} in {:?}",
            call.args
        );
    }
    assert!(
        call.args.iter().any(|a| norm(a) == project),
        "{:?}",
        call.args
    );
    // Node stands in an empty folder of its own, gone afterwards: npm starts programs it finds where Node stands.
    let cwd = call.cwd.clone().unwrap();
    assert!(
        !norm(&cwd.to_string_lossy()).starts_with(&project),
        "{cwd:?}"
    );
    assert_eq!(std::fs::read_dir(&cwd).unwrap().count(), 0);
    // The project gets a package.json of its own.
    let pj = std::fs::read_to_string(dir.join("package.json")).unwrap();
    let pj: Value = serde_json::from_str(&pj).unwrap();
    assert_eq!(pj["private"], json!(true));
    call.finish(0).await;
    assert_eq!(
        job_end(&core, yes.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    assert!(!cwd.exists());
}

/// A package npm does not have is the agent's mistake: the user is not asked about it.
#[tokio::test(flavor = "multi_thread")]
async fn a_package_npm_does_not_have_is_not_asked_about() {
    let (core, spawner, _dir) = boot().await;
    let (r, _) = tokio::join!(
        core.post(
            "/api/scene-packages",
            json!({ "name": "no-such-thing", "actor": agent() }),
        ),
        async {
            let call = spawner.wait_calls(1).await.remove(0);
            call.write_stderr("npm has no package no-such-thing@latest\n")
                .await;
            call.finish(1).await;
        }
    );
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("npm has no package"), "{}", r.text());
    let list = core.get("/api/models/approvals").await.json();
    assert_eq!(list["approvals"], json!([]));
}

/// The user's own install asks nobody; it too installs the exact version it looked up.
#[tokio::test(flavor = "multi_thread")]
async fn the_user_installs_anything_without_being_asked() {
    let (core, spawner, _dir) = boot().await;
    let r = core
        .post("/api/scene-packages", json!({ "name": "left-pad" }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    looked(&spawner, 1, "1.3.0").await;
    let call = spawner.wait_calls(2).await.remove(1);
    assert!(
        call.args.iter().any(|a| a == "left-pad@1.3.0"),
        "{:?}",
        call.args
    );
    call.write_stderr("connect ECONNREFUSED\n").await;
    call.finish(1).await;
    let j = job_end(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed");
    assert!(j["error"].as_str().unwrap().contains("ECONNREFUSED"), "{j}");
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

/// Review minor: the yes installs into the project the agent asked for, even when the user has opened another since.
#[tokio::test(flavor = "multi_thread")]
async fn a_yes_installs_into_the_project_that_asked() {
    let (core, spawner, asked_in) = boot().await;
    let body = json!({ "name": "pretty-charts", "actor": agent() });
    let r = ask(&core, &spawner, body, "1.0.0").await;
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
    let call = spawner.wait_calls(2).await.remove(1);
    let at = norm(&asked_in.to_string_lossy());
    assert!(call.args.iter().any(|a| norm(a) == at), "{:?}", call.args);
    call.finish(0).await;
}
