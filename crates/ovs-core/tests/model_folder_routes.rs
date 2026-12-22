//! Moving the folder with the models over HTTP (`/api/models/folder…`): who may, when not, and a drive that is not there.
use crate::common;
use crate::model_folder::core_at;
use crate::model_move::{files, home};

use std::time::Duration;

use common::*;
use ovs_core::models::folder;
use ovs_core::{JobSpec, JobState};
use serde_json::{Value, json};

const LONG: Duration = Duration::from_secs(30);

async fn moved(core: &Core, to: &std::path::Path) -> Value {
    let r = core
        .post("/api/models/folder/move", json!({ "folder": to }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let jobs = core.handle().service().jobs().clone();
    jobs.ended(std::slice::from_ref(&id), LONG).await;
    json!(jobs.get(&id).unwrap())
}

#[tokio::test]
async fn the_move_is_a_job_the_person_alone_starts() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let mut core = core_at(h, FakeSpawner::new()).await;
    let all = [
        "look",
        "move",
        "use",
        "again",
        "usual",
        "old/delete",
        "old/keep",
        "copy/delete",
    ];
    for p in all {
        let r = core
            .post(
                &format!("/api/models/folder/{p}"),
                json!({"folder": t.path(), "actor": agent()}),
            )
            .await;
        assert_eq!(r.status, 403, "{p}: {}", r.text());
        // Its own request that does not say who sends it: the connection does.
        let bearer = format!("Bearer {}", core.token);
        let r = core
            .raw(
                "POST",
                &format!("/api/models/folder/{p}"),
                &[("authorization", &bearer), ("x-ovs-agent", "a1")],
                Some(&json!({"folder": t.path()})),
            )
            .await;
        assert_eq!(r.status, 403, "{p}: {}", r.text());
    }
    // A job that uses a model, waiting or running: not now.
    let jobs = core.handle().service().jobs().clone();
    let (go, wait) = tokio::sync::oneshot::channel::<()>();
    let j = jobs.add(JobSpec::new(
        "generate",
        "Make a picture",
        false,
        move |_| async move {
            let _ = wait.await;
            Ok(json!({}))
        },
    ));
    let r = core
        .post("/api/models/folder/move", json!({ "folder": t.path() }))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "ModelsInUse");
    assert_eq!(r.json()["error"]["job"], json!(j.id));
    go.send(()).unwrap();
    jobs.ended(std::slice::from_ref(&j.id), LONG).await;

    let done = moved(&core, t.path()).await;
    assert_eq!(done["state"], json!(JobState::Done), "{done}");
    let s = core.get("/api/models/folder").await.json();
    assert_eq!(s["usual"], false, "{s}");
    assert_eq!(s["left"]["state"], "old", "{s}");
    let d = core
        .post("/api/models/folder/old/delete", json!({"actor": human()}))
        .await;
    assert_eq!(d.json()["files"], 7, "{}", d.text());
    let s = core.get("/api/models/folder").await.json();
    assert!(s["left"].is_null() && s["there"] == true, "{s}");
    core.close().await;
}

#[tokio::test]
async fn an_old_folder_that_is_away_is_said_and_kept_in_mind() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let mut core = core_at(h, FakeSpawner::new()).await;
    let left = async |core: &Core| core.get("/api/models/folder").await.json()["left"].clone();
    for d in ["one", "two"] {
        assert_eq!(moved(&core, &t.path().join(d)).await["state"], "done");
        assert_eq!(left(&core).await["there"], true);
        if d == "one" {
            core.post("/api/models/folder/old/delete", json!({})).await;
        }
    }
    std::fs::rename(t.path().join("one"), t.path().join("away")).unwrap();
    assert_eq!(left(&core).await["there"], false);
    let d = core.post("/api/models/folder/old/delete", json!({})).await;
    assert_eq!(
        (d.json()["away"].clone(), d.json()["files"].clone()),
        (json!(true), json!(0))
    );
    assert_eq!(left(&core).await["state"], "old");
    // The person can also say that it does not matter any more.
    core.post("/api/models/folder/old/keep", json!({})).await;
    assert!(left(&core).await.is_null());
    core.close().await;
}

#[tokio::test]
async fn another_ovs_on_the_same_home_is_seen() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let other = ovs_core::crash::begin_session(h.path()).unwrap();
    let mut core = core_at(h, FakeSpawner::new()).await;
    let r = core
        .post("/api/models/folder/move", json!({ "folder": t.path() }))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "OtherOvs");
    other.end();
    assert_eq!(moved(&core, t.path()).await["state"], "done");
    core.close().await;
}

#[tokio::test]
async fn a_drive_that_is_not_there_can_be_looked_for_or_left() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let mut core = core_at(h, FakeSpawner::new()).await;
    assert_eq!(moved(&core, t.path()).await["state"], "done");
    core.post("/api/models/folder/old/keep", json!({})).await;
    let to = folder::place(core.home.path()).folder().unwrap().to_owned();
    let away = t.path().join("away");
    std::fs::rename(&to, &away).unwrap();
    let r = core.get("/api/models/folder").await.json();
    assert_eq!(r["there"], false, "{r}");
    assert_eq!(r["folder"], json!(to));
    let r = core.post("/api/models/folder/again", json!({})).await;
    assert_eq!(r.json()["there"], false, "{}", r.text());
    std::fs::rename(&away, &to).unwrap();
    let r = core.post("/api/models/folder/again", json!({})).await;
    assert_eq!(r.json()["there"], true, "{}", r.text());
    // There again: going back is a move, not a click.
    let r = core.post("/api/models/folder/usual", json!({})).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "FolderIsThere");
    std::fs::rename(&to, &away).unwrap();
    let r = core.post("/api/models/folder/usual", json!({})).await;
    assert_eq!(r.json()["there"], true, "{}", r.text());
    assert_eq!(r.json()["usual"], true);
    assert_eq!(
        files(&away).len(),
        8,
        "the drive's files and mark are untouched"
    );
    core.close().await;
}
