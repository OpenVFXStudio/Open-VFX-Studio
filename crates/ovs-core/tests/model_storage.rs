//! What models, add-ons and Python take on the disk, and what stops working without one
//! (Open-VFX-Studio-dev specs/2026-12-23-0.2.0-additions-design.md §3). Small made files; every byte counted once.
use crate::common;
use crate::model_folder::NoNet;
use crate::model_move::put;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
#[cfg(unix)]
use ovs_core::jobs::JobSpec;
use ovs_core::models::folder;
use ovs_core::models::gpu::Gpu;
use serde_json::{Value, json};

fn recipe(dir: &Path, id: &str, repos: &[&str]) {
    let files: Vec<Value> = repos.iter().map(|r| json!({"repo": r})).collect();
    let r = json!({
        "id": id, "name": format!("Model {id}"), "kind": "image", "license": "MIT", "commercial": true,
        "vramGb": 1, "diskGb": 1, "python": {"packages": []}, "files": files, "inputs": [], "output": "image"
    });
    put(&dir.join(id).join("recipe.json"), r.to_string().as_bytes());
}

fn sized(p: &Path, n: usize) {
    put(p, &vec![7; n]);
}

struct Pc {
    core: Core,
    _recipes: Tmp,
}

async fn pc() -> Pc {
    let home = Tmp::new("ovs-home-");
    let h = home.path();
    let rec = Tmp::new("ovs-recipes-");
    let dir = rec.path().join("recipes");
    recipe(&dir, "one", &["org/one", "org/both"]);
    recipe(&dir, "two", &["org/two", "org/both"]);
    recipe(&dir, "three", &["org/three"]);
    for id in ["one", "two"] {
        put(
            &h.join("models/installed").join(format!("{id}.json")),
            b"{}",
        );
    }
    let hub = h.join("models/hf/hub");
    sized(&hub.join("models--org--one/snapshots/a/w.bin"), 5000);
    sized(&hub.join("models--org--two/blobs/w"), 900);
    sized(&hub.join("models--org--both/blobs/w"), 3000);
    sized(&hub.join("models--org--three/blobs/w.incomplete"), 700);
    sized(&hub.join(".locks/models--org--one/x.lock"), 1);
    sized(&h.join("models/hf/xet/log"), 10);
    let addon = json!({
        "id": "ink", "name": "Ink", "kind": "lora", "base": [], "source": "file", "weight": "ink.safetensors",
        "files": [{"path": "ink.safetensors", "sha256": "00", "bytes": 400}]
    })
    .to_string();
    put(&h.join("addons/ink/addon.json"), addon.as_bytes());
    sized(&h.join("addons/ink/ink.safetensors"), 400);
    // Python: a package in uv's cache and in two environments is one file on the disk.
    let cached = h.join("engine/cache/archive-v0/x/torch/torch.dll");
    sized(&cached, 2000);
    sized(&h.join("engine/env/Lib/engine.py"), 50);
    for env in ["left", "gone"] {
        let lib = h.join("envs").join(env).join("Lib/torch");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::hard_link(&cached, lib.join("torch.dll")).unwrap();
        sized(&lib.join(format!("{env}.pyc")), 60);
    }
    let look = json!({"id": "noir", "name": "Noir", "version": 1, "model": "one", "at": 1,
        "addons": [{"id": "ink", "strength": 1.0}]});
    put(&h.join("looks/noir/look.json"), look.to_string().as_bytes());
    let t = json!({"id": "zoom", "name": "Zoom", "version": 1, "code": "v1-pipeline.py", "models": ["one", "two"],
        "at": 1});
    put(
        &h.join("techniques/zoom/technique.json"),
        t.to_string().as_bytes(),
    );
    let s = json!({"id": "film", "name": "Film", "version": 1, "at": "2026-12-23T00:00:00Z", "needs": {"looks": [{"name": "Noir"}]}});
    put(&h.join("styles/film/style.json"), s.to_string().as_bytes());
    let models = Arc::new(crate::common::models(
        dir,
        PathBuf::from("engine"),
        h.to_path_buf(),
        FakeSpawner::new(),
        Arc::new(NoNet),
        Some(Gpu::none()),
    ));
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models),
        ..Default::default()
    })
    .await;
    Pc {
        core,
        _recipes: rec,
    }
}

/// The sizes once measured anew.
async fn sizes(core: &Core) -> Value {
    core.get("/api/models/storage?again=1").await;
    for _ in 0..500 {
        let v = core.get("/api/models/storage").await.json();
        if v["measuring"] == false {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("never measured");
}

fn row<'a>(v: &'a Value, kind: &str, id: &str) -> &'a Value {
    v["sizes"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == kind && r["id"] == id)
        .unwrap_or_else(|| panic!("no {kind} {id} in {v}"))
}

#[tokio::test]
async fn every_byte_is_counted_once_and_the_largest_comes_first() {
    let mut p = pc().await;
    let v = sizes(&p.core).await;
    let rows = v["sizes"]["rows"].as_array().unwrap();
    let bytes: Vec<u64> = rows.iter().map(|r| r["bytes"].as_u64().unwrap()).collect();
    assert!(bytes.is_sorted_by(|a, b| a >= b), "{bytes:?}");
    assert_eq!(row(&v, "model", "one")["bytes"], 5000);
    assert_eq!(row(&v, "model", "two")["bytes"], 900);
    let both = row(&v, "shared", "org/both");
    assert_eq!(both["bytes"], 3000);
    assert_eq!(both["by"], json!(["Model one", "Model two"]));
    assert_eq!(both["remove"], false);
    let three = row(&v, "leftFiles", "org/three");
    assert_eq!(
        (&three["bytes"], &three["by"]),
        (&json!(700), &json!(["Model three"]))
    );
    assert!(row(&v, "addon", "ink")["bytes"].as_u64().unwrap() > 400);
    assert_eq!(row(&v, "python", "python")["bytes"], 2050);
    assert_eq!(row(&v, "leftPython", "gone")["bytes"], 60);
    assert_eq!(row(&v, "other", "other")["bytes"], 11);
    assert_eq!(v["sizes"]["total"], json!(bytes.iter().sum::<u64>()));
    assert_eq!(v["sizes"]["python"], 2050 + 120);
    assert!(v["free"].as_u64().unwrap() > 0);
    p.core.close().await;
}

/// A large file OVS 0.2.0 installed lies in the store beside the repositories: it is the model's all the same.
#[tokio::test]
async fn a_file_in_the_shared_store_counts_with_the_model_that_links_to_it() {
    let mut p = pc().await;
    let hub = p.core.home.path().join("models/hf/hub");
    let stored = |repo: &str, bytes: &[u8]| {
        crate::model_move::in_store(&hub, repo, "a/large.bin", bytes).map(|_| ())
    };
    let (own, both, left) = (vec![1; 20_000], vec![2; 700], vec![3; 50]);
    if stored("models--org--one", &own).is_err() {
        eprintln!("skipped: Windows makes links only with developer mode or as administrator");
        return p.core.close().await;
    }
    stored("models--org--two", &both).unwrap();
    // Two repositories have a link to this one: it counts once, for the first.
    std::fs::remove_dir_all(hub.join("models--org--one/snapshots/a")).unwrap();
    stored("models--org--one", &both).unwrap();
    stored("models--org--gone", &left).unwrap();
    std::fs::remove_dir_all(hub.join("models--org--gone")).unwrap();
    let v = sizes(&p.core).await;
    assert_eq!(row(&v, "model", "one")["bytes"], 20_000 + 700);
    assert_eq!(row(&v, "model", "two")["bytes"], 900);
    // What no model links to, and the store's own lists: 6 bytes for each file, 1 for the mark.
    assert_eq!(row(&v, "other", "other")["bytes"], 11 + 50 + 3 * 6 + 1);
    let rows = v["sizes"]["rows"].as_array().unwrap();
    let all: u64 = rows.iter().map(|r| r["bytes"].as_u64().unwrap()).sum();
    assert_eq!(v["sizes"]["total"], json!(all));
    p.core.close().await;
}

#[tokio::test]
async fn each_row_says_what_stops_working_without_it() {
    let mut p = pc().await;
    let v = sizes(&p.core).await;
    assert_eq!(
        row(&v, "model", "one")["usedBy"],
        json!({"looks": ["Noir"], "techniques": ["Zoom"], "styles": ["Film"]})
    );
    assert_eq!(
        row(&v, "model", "two")["usedBy"],
        json!({"looks": [], "techniques": ["Zoom"], "styles": []})
    );
    assert_eq!(
        row(&v, "addon", "ink")["usedBy"],
        json!({"looks": ["Noir"], "techniques": [], "styles": ["Film"]})
    );
    p.core.close().await;
}

/// Removing one deletes it for good: the question must not promise a new download.
#[tokio::test]
async fn what_cannot_be_downloaded_again_says_where_it_came_from() {
    let mut p = pc().await;
    let home = p.core.home.path().to_path_buf();
    let models = home.join("models");
    let made = |id: &str, family: bool| {
        let mut r = json!({
            "id": id, "name": id, "kind": "image", "license": "MIT", "commercial": true, "vramGb": 1, "diskGb": 1,
            "python": {"packages": []}, "files": [], "inputs": [], "output": "image", "source": "agent"
        });
        if family {
            r["family"] = json!(id);
        }
        r.to_string()
    };
    let mine = models.join("agent/mine/working/recipe.json");
    put(&mine, made("mine", false).as_bytes());
    let kin = models.join("recipes/kin/recipe.json");
    put(&kin, made("kin", true).as_bytes());
    for id in ["mine", "kin"] {
        put(&models.join(format!("installed/{id}.json")), b"{}");
    }
    let hub = home.join("addons/web");
    let addon = json!({
        "id": "web", "name": "Web", "kind": "lora", "base": [], "source": "huggingface", "repo": "o/web",
        "weight": "w.safetensors", "files": [{"path": "w.safetensors", "sha256": "00", "bytes": 4}]
    });
    put(&hub.join("addon.json"), addon.to_string().as_bytes());
    sized(&hub.join("w.safetensors"), 4);
    let v = sizes(&p.core).await;
    for id in ["mine", "kin"] {
        assert_eq!(row(&v, "model", id)["from"], "agent", "{id}");
    }
    assert_eq!(row(&v, "addon", "ink")["from"], "file");
    for (kind, id) in [("model", "one"), ("addon", "web")] {
        assert_eq!(row(&v, kind, id).get("from"), None, "{id}");
    }
    p.core.close().await;
}

#[tokio::test]
async fn only_what_no_model_uses_can_be_cleared() {
    let mut p = pc().await;
    let h = p.core.home.path().to_path_buf();
    let clear = |b: Value| p.core.post("/api/models/storage/clear", b);
    for (id, python) in [
        ("org/one", false),
        ("org/both", false),
        ("nobody/x", false),
        ("../../x", false),
        ("..", true),
        (".", true),
    ] {
        let r = clear(json!({"id": id, "python": python})).await;
        assert_eq!(r.status, 404, "{id}: {}", r.text());
    }
    let r = clear(json!({"id": "org/three", "actor": agent()})).await;
    assert_eq!(r.status, 403);
    assert_eq!(clear(json!({"id": "org/three"})).await.status, 200);
    assert_eq!(
        clear(json!({"id": "gone", "python": true})).await.status,
        200
    );
    let hub = h.join("models/hf/hub");
    assert!(!hub.join("models--org--three").exists() && !h.join("envs/gone").exists());
    assert!(hub.join("models--org--one").exists() && hub.join("models--org--both").exists());
    assert!(h.join("envs/left/Lib/torch/torch.dll").is_file());
    assert!(
        h.join("engine/cache/archive-v0/x/torch/torch.dll")
            .is_file()
    );
    p.core.close().await;
}

/// A model whose recipe OVS cannot read (made by an agent on another home, or damaged) still uses its files; and one
/// folder has several names.
#[tokio::test]
async fn files_of_a_model_ovs_knows_too_little_about_are_not_left_over() {
    let mut p = pc().await;
    let h = p.core.home.path().to_path_buf();
    let clear = |b: Value| p.core.post("/api/models/storage/clear", b);
    let mut same = vec!["org--one"];
    if cfg!(windows) {
        same.push("ORG/One");
    }
    for id in same {
        let r = clear(json!({"id": id})).await;
        assert_eq!(r.status, 404, "{id}: {}", r.text());
    }
    let three = h.join("models/hf/hub/models--org--three/blobs/w.incomplete");
    put(&h.join("models/installed/unknown.json"), b"{}");
    assert_eq!(
        row(&sizes(&p.core).await, "leftFiles", "org/three")["remove"],
        false
    );
    assert_eq!(clear(json!({"id": "org/three"})).await.status, 404);
    assert!(three.is_file());
    std::fs::remove_file(h.join("models/installed/unknown.json")).unwrap();
    assert_eq!(
        row(&sizes(&p.core).await, "leftFiles", "org/three")["remove"],
        true
    );
    assert_eq!(clear(json!({"id": "org/three"})).await.status, 200);
    p.core.close().await;
}

/// The Hugging Face library of 0.2.0 kept large files beside the repositories, in `hub/blobs`, with links to them in
/// each: a removed model left all its gigabytes there.
#[cfg(unix)]
#[tokio::test]
async fn removing_a_model_takes_its_files_out_of_the_shared_store() {
    let mut p = pc().await;
    let h = p.core.home.path().to_path_buf();
    let hub = h.join("models/hf/hub");
    let name = |c: &str| c.repeat(64);
    let stored = |c: &str| hub.join("blobs").join(c.repeat(2)).join(name(c));
    let refs = |c: &str| stored(c).with_extension("refs");
    for (c, repos) in [("a", &["one"][..]), ("b", &["one", "two"]), ("c", &["two"])] {
        sized(&stored(c), 100);
        sized(&refs(c), 5);
        for repo in repos {
            let blobs = hub.join(format!("models--org--{repo}/blobs"));
            std::fs::create_dir_all(&blobs).unwrap();
            let to = format!("../../blobs/{}/{}", c.repeat(2), name(c));
            std::os::unix::fs::symlink(to, blobs.join(format!("etag-{c}"))).unwrap();
        }
    }
    let mine = h.join("mine.bin");
    sized(&mine, 9);
    std::os::unix::fs::symlink(&mine, hub.join("models--org--one/blobs/mine")).unwrap();
    let r = p.core.api("DELETE", "/api/models/one", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!hub.join("models--org--one").exists());
    assert!(
        !stored("a").exists() && !refs("a").exists(),
        "still on the disk"
    );
    assert!(
        stored("b").is_file() && refs("b").is_file(),
        "the other model's is gone"
    );
    assert!(stored("c").is_file());
    assert!(mine.is_file(), "a file outside the store is gone");
    p.core.close().await;
}

/// What OVS 0.2.0 left in the store when it removed a model has no link any more. It goes with the next model that is
/// removed, but not while something may be downloading, here or in another OVS, nor when a link cannot be read.
#[cfg(unix)]
#[tokio::test]
async fn what_no_link_leads_to_leaves_the_shared_store_with_the_next_removed_model() {
    use std::os::unix::fs::PermissionsExt;
    let mut p = pc().await;
    let h = p.core.home.path().to_path_buf();
    let hub = h.join("models/hf/hub");
    let stored = |repo: &str, bytes: &[u8]| {
        crate::model_move::in_store(&hub, repo, "a/deep/w.bin", bytes).unwrap()
    };
    let used = stored("models--org--three", b"used");
    let left = stored("models--org--gone", b"left");
    std::fs::remove_dir_all(hub.join("models--org--gone")).unwrap();
    // A link of a snapshot alone keeps a file too; one that leads nowhere keeps nothing.
    let direct = stored("models--org--direct", b"direct");
    let snapshot = hub.join("models--org--direct/snapshots/a/deep/w.bin");
    std::fs::remove_dir_all(hub.join("models--org--direct/blobs")).unwrap();
    std::fs::remove_file(&snapshot).unwrap();
    std::os::unix::fs::symlink(&direct, &snapshot).unwrap();
    std::os::unix::fs::symlink("nowhere", snapshot.with_file_name("lost")).unwrap();
    let mine = hub.join("blobs/ab/mine.txt");
    sized(&mine, 3);
    let all = [&used, &left, &direct, &mine];
    let marker = h.join("models/installed/one.json");
    let remove = async || {
        put(&marker, b"{}");
        let r = p.core.api("DELETE", "/api/models/one", None).await;
        assert_eq!(r.status, 200, "{}", r.text());
    };

    let jobs = p.core.handle().service().jobs().clone();
    let (end, ended) = tokio::sync::oneshot::channel::<()>();
    let spec = JobSpec::new("install-model", "Install X (1 GB)", false, |_| async move {
        let _ = ended.await;
        Ok(json!({}))
    });
    let job = jobs.add(spec).id;
    remove().await;
    assert!(
        all.iter().all(|f| f.is_file()),
        "while a model is installed"
    );
    end.send(()).unwrap();
    crate::models::job_done(&p.core, &job).await;

    let shut = hub.join("models--org--three/snapshots/a");
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    remove().await;
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(all.iter().all(|f| f.is_file()), "a folder cannot be read");

    remove().await;
    assert!(!left.exists(), "still on the disk");
    assert!(!left.with_extension("refs").exists() && !left.with_extension("lock").exists());
    assert!(used.is_file() && used.with_extension("refs").is_file());
    assert!(direct.is_file() && mine.is_file());
    p.core.close().await;
}

/// Removing one model leaves the files another one uses, however its recipe writes the repository's name; and all of
/// them while a model is installed whose recipe is not known.
#[tokio::test]
async fn removing_a_model_takes_no_files_that_may_be_anothers() {
    let mut p = pc().await;
    let h = p.core.home.path().to_path_buf();
    let hub = h.join("models/hf/hub");
    let remove = async |id: &str| {
        let r = p
            .core
            .api("DELETE", &format!("/api/models/{id}"), None)
            .await;
        assert_eq!(r.status, 200, "{id}: {}", r.text());
    };
    let name = if cfg!(windows) { "ORG/One" } else { "org/one" };
    recipe(p._recipes.path().join("recipes").as_path(), "four", &[name]);
    put(&h.join("models/installed/four.json"), b"{}");
    remove("one").await;
    assert!(hub.join("models--org--one").exists() && hub.join("models--org--both").exists());
    let unknown = h.join("models/installed/unknown.json");
    put(&unknown, b"{}");
    remove("two").await;
    assert!(hub.join("models--org--two").exists() && hub.join("models--org--both").exists());
    std::fs::remove_file(unknown).unwrap();
    remove("four").await;
    assert!(!hub.join("models--org--one").exists());
    p.core.close().await;
}

fn room_of(free: f64) -> ovs_core::models::sysinfo::SystemInfo {
    ovs_core::models::sysinfo::SystemInfo {
        os: crate::common::nvidia_pc().os.to_string(),
        gpu: Gpu::none(),
        ram_gb: 32.0,
        free_disk_gb: free,
    }
}

/// Where the models are and where their Python goes may be two drives: each is asked for its own part.
#[tokio::test]
async fn an_install_that_does_not_fit_is_refused_with_what_is_short() {
    use ovs_core::models::storage::room;
    let home = Tmp::new("ovs-home-");
    let m = crate::common::models(
        PathBuf::from("recipes"),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        FakeSpawner::new(),
        Arc::new(NoNet),
        Some(Gpu::none()),
    );
    m.set_system_for_tests(Some(room_of(20.0)));
    room(&m, "Paint", 10.0, 5.0).await.expect("it fits");
    let e = room(&m, "Paint", 15.0, 5.0).await.expect_err("22 GB of 20");
    let v = serde_json::to_value(e.body()).unwrap();
    assert_eq!(v["error"]["code"], "NotEnoughDisk");
    assert_eq!(v["error"]["needGb"], 20.0);
    assert_eq!(v["error"]["freeGb"], 20.0);
    assert_eq!(v["error"]["python"], false);
    assert_eq!(v["error"]["settings"], "models", "moving the models helps");

    // Moved: the Python part no longer counts against the models' drive, but against the home's.
    let there = home.path().join("elsewhere");
    crate::model_folder::note(home.path(), &there, "a1");
    crate::model_folder::mark(&there, home.path(), "a1");
    room(&m, "Paint", 15.0, 0.001).await.expect("it fits now");
    let e = room(&m, "Paint", 1.0, 900_000.0).await.expect_err("Python");
    let v = serde_json::to_value(e.body()).unwrap();
    assert_eq!(v["error"]["python"], true);
    assert_eq!(v["error"]["needGb"], 900_000.0);
    assert!(
        v["error"]["settings"].is_null(),
        "moving does not help: {v}"
    );
}

/// What agents are told while no model can run.
#[tokio::test]
async fn the_status_says_that_the_models_are_away() {
    let home = Tmp::new("ovs-home-");
    let h = home.path().to_path_buf();
    let core = crate::model_folder::core_at(home, FakeSpawner::new()).await;
    let v = core.api("GET", "/api/status", None).await.json();
    assert!(v["modelsFolder"].is_null(), "nothing to say: {v}");
    let gone = h.join("gone");
    crate::model_folder::note(&h, &gone, "a1");
    let v = core.api("GET", "/api/status", None).await.json();
    assert_eq!(v["modelsFolder"]["state"], "ModelsAway");
    let l = core.api("GET", "/api/models", None).await.json();
    assert_eq!(l["storage"]["there"], false);
    assert_eq!(l["storage"]["folder"], json!(gone));
}

/// Without their drive the notes that say what is installed cannot be read: nothing is left over because of that.
#[tokio::test]
async fn nothing_counts_as_left_over_while_the_drive_is_away() {
    let mut p = pc().await;
    let h = p.core.home.path().to_path_buf();
    let clear = |b: Value| p.core.post("/api/models/storage/clear", b);
    crate::model_folder::note(&h, &h.join("gone"), "a1");
    let v = sizes(&p.core).await;
    let rows = v["sizes"]["rows"].as_array().unwrap();
    assert!(rows.iter().all(|r| r["remove"] == false), "{rows:?}");
    assert_eq!(v["sizes"]["total"], 2050 + 120);
    let r = clear(json!({"id": "gone", "python": true})).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].clone()),
        (409, json!("ModelsAway"))
    );
    assert!(h.join("envs/gone/Lib/torch/gone.pyc").is_file());
    p.core.close().await;
}

#[tokio::test]
async fn nothing_is_cleared_while_another_ovs_uses_the_models() {
    let mut p = pc().await;
    let h = p.core.home.path().to_path_buf();
    let used = folder::use_in(&h).unwrap();
    let clear = |b: Value| p.core.post("/api/models/storage/clear", b);
    let r = clear(json!({"id": "org/three"})).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].clone()),
        (409, json!("ModelsInUse"))
    );
    drop(used);
    let moving = folder::alone(&h).unwrap().unwrap();
    let r = clear(json!({"id": "org/three"})).await;
    assert_eq!(r.json()["error"]["code"], "ModelsMoving");
    drop(moving);
    assert_eq!(clear(json!({"id": "org/three"})).await.status, 200);
    p.core.close().await;
}

#[test]
fn removing_the_program_finds_and_deletes_the_models_wherever_they_are() {
    use ovs_core::models::folder_remove::{delete_all, delete_made, found, made};
    let t = crate::model_move::home();
    let h = t.path();
    assert_eq!(found(h).len(), 1);
    assert_eq!(found(h)[0].0, h.join("models"));
    let to = h.join("다른 곳");
    crate::model_move::moved(h, &to);
    // Moved, the old folder not deleted yet: both are named.
    let at: Vec<PathBuf> = found(h).into_iter().map(|x| x.0).collect();
    assert_eq!(at, [to.clone(), h.join("models")]);
    put(&to.join("mine.txt"), b"mine");
    put(&h.join("models/hf/hub/models--org--name/note.txt"), b"mine");
    put(&h.join("projects/film/project.json"), b"{}");
    let d = delete_all(h).unwrap().expect("nobody uses them");
    assert_eq!(std::fs::read(to.join("mine.txt")).unwrap(), b"mine");
    assert_eq!(
        crate::model_move::files(&to)
            .into_keys()
            .collect::<Vec<_>>(),
        ["mine.txt"]
    );
    let left = crate::model_move::files(h);
    let left: Vec<&String> = left.keys().filter(|k| !k.starts_with("다른 곳")).collect();
    assert!(left.iter().any(|k| *k == "projects/film/project.json"));
    assert!(
        left.iter().any(|k| k.ends_with("note.txt")),
        "a file that came later stays: {left:?}"
    );
    assert!(d.kept.iter().any(|p| p.ends_with("note.txt")), "{d:?}");
    assert!(
        !left.iter().any(|k| k.ends_with(".safetensors")),
        "{left:?}"
    );
    assert!(!h.join("envs").exists());
    assert!(h.join("models/recipes/name/recipe.json").is_file());

    // What an agent made is not a download: it stays. Its Python can be made again.
    let t = crate::model_move::home();
    let h = t.path();
    let agents = [
        "models/agent/mine/recipe.json",
        "models/families/mine/family.py",
        "models/guides/mine.json",
        "models/guides/mine.md",
        "models/recipes/name/recipe.json",
    ];
    for f in agents {
        put(&h.join(f), b"made");
    }
    for f in ["speed.json", "sound-speed.json"] {
        put(&h.join("models").join(f), b"{}");
    }
    assert_eq!(made(h), ["mine"], "a guide is two files");
    assert!(delete_all(h).unwrap().unwrap().kept.is_empty());
    let left: Vec<String> = crate::model_move::files(h)
        .into_keys()
        .filter(|k| k != "models.lock")
        .collect();
    assert_eq!(left, agents);
    assert!(delete_made(h).unwrap().unwrap().is_empty());
    assert!(!h.join("models").exists());

    // An add-on from the person's own file is no download either: its own question names it.
    let t = crate::model_move::home();
    let h = t.path();
    let to = h.join("drive");
    crate::model_move::moved(h, &to);
    let mine = json!({"id": "mine", "name": "내 잉크", "source": "file"});
    put(
        &to.join("addons/mine/addon.json"),
        mine.to_string().as_bytes(),
    );
    put(&to.join("addons/mine/mine.safetensors"), &[1; 9]);
    // It does not say where it is from.
    put(&to.join("addons/odd/addon.json"), b"{}");
    let d = delete_all(h).unwrap().unwrap();
    assert!(d.kept.is_empty(), "{d:?}");
    let now = |p: &Path| -> Vec<String> { crate::model_move::files(p).into_keys().collect() };
    let mark = "ovs-models.json";
    assert_eq!(
        now(&to),
        [
            "addons/mine/addon.json",
            "addons/mine/mine.safetensors",
            "addons/odd/addon.json",
            mark
        ]
    );
    assert!(folder::use_in(h).is_ok(), "OVS set up again still has them");
    assert!(found(h).is_empty());
    assert_eq!(made(h), ["odd", "내 잉크"]);
    assert!(delete_made(h).unwrap().unwrap().is_empty());
    assert!(!to.exists() && made(h).is_empty());

    // In use: nothing goes.
    let t = crate::model_move::home();
    let before = crate::model_move::files(t.path());
    let used = ovs_core::models::folder::use_in(t.path()).unwrap();
    assert!(delete_all(t.path()).unwrap().is_none());
    drop(used);
    let after = |h: &Path| {
        let mut f = crate::model_move::files(h);
        f.retain(|k, _| k != "models.lock");
        f
    };
    assert_eq!(after(t.path()), before);

    // On a drive that is away: nothing goes, in the home neither.
    let away = crate::model_move::home();
    crate::model_move::moved(away.path(), &away.path().join("e"));
    std::fs::rename(away.path().join("e"), away.path().join("off")).unwrap();
    let before = after(away.path());
    assert_eq!(delete_all(away.path()).unwrap().unwrap().files, 0);
    assert_eq!(after(away.path()), before);

    // Never through a link: what it leads to is not ours.
    #[cfg(windows)]
    {
        let away = Tmp::new("ovs-away-");
        put(&away.path().join("hub/theirs"), b"theirs");
        std::fs::remove_dir_all(t.path().join("models/hf")).unwrap();
        crate::model_move::junction(away.path(), &t.path().join("models/hf"));
        delete_all(t.path()).unwrap();
        assert_eq!(
            std::fs::read(away.path().join("hub/theirs")).unwrap(),
            b"theirs"
        );
    }
}
