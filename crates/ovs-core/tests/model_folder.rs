//! Where the downloaded models are (Open-VFX-Studio-dev specs/2026-12-23-0.2.0-additions-design.md §3): in the OVS home or
//! in a folder the person chose; what uses them while they are not there, or being moved. Small made files in a
//! temporary home; no engine, download or graphics card.
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
use ovs_core::models::{Paths, folder};
use ovs_core::process::{SpawnSpec, Spawner, spawn_with};
use serde_json::{Value, json};

/// The note in the home and the mark in the folder, as a finished move leaves them.
pub fn note(home: &Path, folder: &Path, id: &str) {
    std::fs::write(
        home.join("models-folder.json"),
        json!({ "folder": folder, "id": id }).to_string(),
    )
    .unwrap();
}
pub fn mark(folder: &Path, home: &Path, id: &str) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(
        folder.join("ovs-models.json"),
        json!({ "id": id, "home": home }).to_string(),
    )
    .unwrap();
}

/// A core on `home` whose engine is `spawner`.
pub async fn core_at(home: Tmp, spawner: Arc<dyn Spawner>) -> Core {
    let models = Arc::new(crate::common::models(
        repo_root().join("recipes"),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        spawner,
        Arc::new(NoNet),
        Some(ovs_core::models::gpu::Gpu::none()),
    ));
    Core::boot_with(Boot {
        home: Some(home),
        models: Some(models),
        ..Default::default()
    })
    .await
}

pub struct NoNet;
impl ovs_core::agent_install::Fetch for NoNet {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(format!("no internet: {url}")))
    }
}

/// What needs the models, each with a body that would be taken.
fn uses() -> Vec<(&'static str, String, Option<Value>)> {
    vec![
        (
            "POST",
            "/api/models/whisper-turbo/install".into(),
            Some(json!({"actor": human()})),
        ),
        (
            "POST",
            "/api/generate".into(),
            Some(json!({"model": "whisper-turbo", "inputs": {}, "actor": human()})),
        ),
        ("DELETE", "/api/models/whisper-turbo".into(), None),
        ("DELETE", "/api/addons/some-lora".into(), None),
        (
            "POST",
            "/api/addons/install".into(),
            Some(json!({"repo": "a/b", "family": "sdxl", "actor": human()})),
        ),
    ]
}

#[tokio::test]
async fn nothing_starts_or_changes_a_model_whose_folder_is_not_there() {
    let home = Tmp::new("ovs-home-");
    let gone = home
        .path()
        .join("다른 드라이브")
        .join("Open VFX Studio models");
    note(home.path(), &gone, "a1");
    let sp = FakeSpawner::new();
    let mut core = core_at(home, sp.clone()).await;
    for (method, path, body) in uses() {
        let r = core.api(method, &path, body).await;
        assert_eq!(r.status, 409, "{method} {path}: {}", r.text());
        assert_eq!(
            r.json()["error"]["code"],
            "ModelsAway",
            "{path}: {}",
            r.text()
        );
        assert_eq!(r.json()["error"]["folder"], json!(gone));
        assert_eq!(r.json()["error"]["settings"], "models");
    }
    // The list still opens, says nothing is installed, and nothing was made at the missing place or the usual one.
    let r = core.api("GET", "/api/models", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!gone.exists());
    assert!(!core.home.path().join("models").join("hf").exists());
    assert!(sp.calls().is_empty());
    core.close().await;
}

#[tokio::test]
async fn nothing_starts_or_changes_a_model_while_another_ovs_moves_them() {
    let home = Tmp::new("ovs-home-");
    let moving = folder::alone(home.path()).unwrap().unwrap();
    let mut core = core_at(home, FakeSpawner::new()).await;
    for (method, path, body) in uses() {
        let r = core.api(method, &path, body).await;
        assert_eq!(r.status, 409, "{method} {path}: {}", r.text());
        assert_eq!(
            r.json()["error"]["code"],
            "ModelsMoving",
            "{path}: {}",
            r.text()
        );
    }
    drop(moving);
    let r = core.api("DELETE", "/api/models/whisper-turbo", None).await;
    assert_ne!(r.json()["error"]["code"], "ModelsMoving", "{}", r.text());
    core.close().await;
}

#[tokio::test]
async fn a_process_of_the_engine_goes_to_where_the_models_are_and_keeps_them_there() {
    let t = Tmp::new("ovs-home-");
    let home = t.path();
    let paths = Paths {
        home: home.to_path_buf(),
    };
    // Made before the move: an engine keeps what it was started with, to start again later.
    let spec = paths.apply_env(SpawnSpec::new("python").args(["-m", "ovs_engine"]));
    let to = home.join("moved");
    note(home, &to, "a1");
    mark(&to, home, "a1");

    struct Seen(std::sync::Mutex<Option<PathBuf>>, Arc<FakeSpawner>);
    impl Spawner for Seen {
        fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<ovs_core::process::Spawned> {
            let hf = spec.env.iter().find(|(k, _)| k == "HF_HOME").unwrap();
            *self.0.lock().unwrap() = Some(PathBuf::from(&hf.1));
            self.1.spawn(spec)
        }
    }
    let fake = FakeSpawner::new();
    let seen = Arc::new(Seen(Default::default(), fake.clone()));
    let sp = spawn_with(seen.clone(), spec.clone()).await.unwrap();
    assert_eq!(*seen.0.lock().unwrap(), Some(to.join("hf")));
    assert!(folder::alone(home).unwrap().is_none());
    drop(sp);
    let moving = folder::alone(home).unwrap().unwrap();
    let e = spawn_with(seen.clone(), spec).await.err().unwrap();
    assert!(e.to_string().contains("being moved"), "{e}");
    assert_eq!(fake.calls().len(), 1);
    drop(moving);
}
