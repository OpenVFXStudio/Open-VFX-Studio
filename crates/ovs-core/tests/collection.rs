//! The public model collection on this PC (Open-VFX-Studio-dev specs/2026-12-23-model-connections-design.md): the build
//! this PC gets, what a list may and may not do, and an entry beside a model of the user's own with the same name.
//! Everything is served from memory and installed by a fake engine.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ovs_core::models::{collection, registry};
use serde_json::{Value, json};

use crate::common::Tmp;
use crate::model_move::{files, moved, put};
use crate::models::{Setup, job_done, setup_with, sha, system, test_key};

pub(crate) const URL: &str = "https://models.test";
const DAY: i64 = 24 * 3600 * 1000;

/// The site: files by path, how many were asked for, and which of its own.
#[derive(Default)]
pub(crate) struct Site {
    files: Mutex<HashMap<String, Vec<u8>>>,
    asked: AtomicUsize,
    paths: Mutex<Vec<String>>,
}
impl ovs_core::agent_install::Fetch for Site {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        // Hugging Face, for the check of a folder: the fake engine downloads this one file or nothing.
        if let Some(rev) = url.strip_prefix("https://huggingface.co/api/models/") {
            let rev = rev.split("/revision/").nth(1).unwrap_or_default();
            let of = json!({"sha": rev.split('?').next(), "siblings": [
                {"rfilename": "config.json", "size": 2, "blobId": "9e26dfeeb6e641a33dae4961196235bdb965b21b"}
            ]});
            return Ok(serde_json::to_vec(&of).unwrap());
        }
        if let Some(path) = url.strip_prefix(URL) {
            self.paths.lock().unwrap().push(path.into());
        }
        url.strip_prefix(URL)
            .or_else(|| url.strip_prefix("https://github.com"))
            .and_then(|p| self.files.lock().unwrap().get(p).cloned())
            .ok_or_else(|| std::io::Error::other("404"))
    }
}

impl Site {
    /// The file of a release: `path` is what follows `https://github.com`. After [`publish`](Self::publish), which clears.
    pub(crate) fn put(&self, path: &str, bytes: &[u8]) {
        self.files.lock().unwrap().insert(path.into(), bytes.into());
    }

    pub(crate) fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    /// What was asked of the site itself since the last call.
    pub(crate) fn paths(&self) -> Vec<String> {
        std::mem::take(&mut *self.paths.lock().unwrap())
    }

    /// Publishes `entries` (each its files by name) as the list made on `day`, with `more` in the index.
    pub(crate) fn publish(&self, day: &str, entries: &[Vec<(&str, String)>], more: Value) {
        use ed25519_dalek::Signer;
        let mut files = self.files.lock().unwrap();
        files.clear();
        let mut recipes = vec![];
        for e in entries {
            let recipe: Value = serde_json::from_str(&e[0].1).unwrap();
            let id = recipe["id"].as_str().unwrap().to_string();
            let mut listed = vec![];
            for (name, text) in e {
                let mut f = json!({"path": name, "sha256": sha(text.as_bytes())});
                if let Some(of) = used_by(&recipe, name) {
                    f["for"] = json!(of);
                }
                listed.push(f);
                files.insert(format!("/{id}/{name}"), text.clone().into_bytes());
            }
            let mut of = json!({"id": id, "needsOvs": recipe["needsOvs"], "card": in_list(&recipe), "files": listed});
            if let Some((_, f)) = e.iter().find(|f| f.0 == "family.json") {
                of["family"] = serde_json::from_str(f).unwrap();
            }
            recipes.push(of);
        }
        let mut index = json!({"version": 3, "generated": format!("2026-12-{day}T00:00:00.000Z"), "recipes": recipes});
        for (k, v) in more.as_object().unwrap() {
            index[k] = v.clone();
        }
        let index = serde_json::to_vec(&index).unwrap();
        let sig: String = test_key()
            .sign(&index)
            .to_bytes()
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect();
        files.insert("/index.json".into(), index);
        files.insert("/index.json.sig".into(), sig.into_bytes());
    }
}

/// The builds of `recipe` the file `name` is for; `None`: all of them. (As `scripts/registry-sign.mjs` says it.)
fn used_by(recipe: &Value, name: &str) -> Option<Vec<String>> {
    let builds = recipe["builds"].as_object()?;
    let runs = builds.iter().filter(|(_, b)| b["state"] != "does-not-run");
    let runs: Vec<_> = runs.collect();
    let uses = |b: &Value| b["adapter"].as_str().unwrap_or("adapter.py") == name;
    let of: Vec<String> = runs
        .iter()
        .filter(|(_, b)| uses(b))
        .map(|(k, _)| k.to_string())
        .collect();
    (!of.is_empty() && of.len() < runs.len()).then_some(of)
}

/// What the list says of `recipe` itself.
pub(crate) fn in_list(recipe: &Value) -> Value {
    let mut card = recipe.clone();
    card.as_object_mut().unwrap().remove("guide");
    for f in card["files"].as_array_mut().into_iter().flatten() {
        f.as_object_mut().unwrap().remove("sha256");
    }
    card
}

/// An entry with an adapter and a lock of its own; `over` changes its recipe.
pub(crate) fn entry(id: &str, over: Value) -> Vec<(&'static str, String)> {
    let mut r = json!({
        "id": id, "name": format!("{id} of the collection"), "kind": "audio", "capabilities": ["clean-sound"], "license": "MIT",
        "commercial": true, "vramGb": 8, "diskGb": 3, "python": {"packages": ["numpy"], "lock": "lock.txt"},
        "files": [{"repo": "acme/big", "revision": "a".repeat(40), "allow": ["big.safetensors"], "sha256": {"big.safetensors": "b".repeat(64)}}],
        "inputs": [], "output": "audio", "needsOvs": "0.1.0", "job": {"id": "clean-sound", "contract": 1},
        "builds": {
            "cuda": {"state": "tried", "tried": [ran()]},
            "cpu": {"state": "not-tried", "adapter": "adapter-cpu.py", "files": [{"repo": "acme/small", "revision": "c".repeat(40), "allow": ["small.onnx"]}]},
            "rocm": {"state": "does-not-run", "why": "No."}, "xpu": {"state": "does-not-run", "why": "No."}, "mps": {"state": "not-tried"}
        }
    });
    for (k, v) in over.as_object().unwrap() {
        r[k] = v.clone();
    }
    vec![
        ("recipe.json", r.to_string()),
        ("adapter.py", "def generate(i, o, r): pass".into()),
        ("adapter-cpu.py", "def generate(i, o, r): pass".into()),
        (
            "lock.txt",
            format!("numpy==2.4.0 --hash=sha256:{}\n", "d".repeat(64)),
        ),
    ]
}

fn ran() -> Value {
    json!({"date": "2026-12-20", "system": crate::common::nvidia_pc().os, "card": "Test GPU", "work": "10 s of sound", "seconds": 2})
}

fn not_tried() -> Value {
    json!({"builds": {"cuda": {"state": "not-tried"}, "cpu": {"state": "not-tried"}}})
}

pub(crate) async fn start() -> (Setup, Arc<Site>) {
    let site = Arc::new(Site::default());
    let s = setup_with(site.clone()).await;
    s.models
        .use_registry_key(test_key().verifying_key().to_bytes());
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 500.0)));
    (s, site)
}

pub(crate) async fn refresh(s: &Setup) -> Result<usize, String> {
    registry::refresh_with_key(&s.models, URL, &test_key().verifying_key().to_bytes()).await
}

pub(crate) async fn install(s: &Setup, id: &str, body: Value) -> Value {
    let r = s
        .core
        .api("POST", &format!("/api/models/{id}/install"), Some(body))
        .await;
    if r.status != 200 {
        return r.json();
    }
    job_done(&s.core, r.json()["id"].as_str().unwrap()).await
}

pub(crate) async fn remove(s: &Setup, id: &str) {
    let r = s
        .core
        .api("DELETE", &format!("/api/models/{id}"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

pub(crate) async fn card(s: &Setup, id: &str) -> Option<Value> {
    let v = s
        .core
        .api("GET", "/api/models/store?noHf=1", None)
        .await
        .json();
    let cards = v["cards"].as_array().unwrap().clone();
    cards.into_iter().find(|c| c["id"] == id)
}

async fn updates(s: &Setup) -> Value {
    let r = s.core.api("GET", "/api/models/updates", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

/// Every call to `uv` or the engine whose arguments or input name `what`.
fn calls(s: &Setup, what: &str) -> Vec<String> {
    let all = s.engine.calls.lock().unwrap();
    all.iter()
        .map(|(p, a, i)| format!("{p} {} {i}", a.join(" ")))
        .filter(|c| c.contains(what))
        .collect()
}

/// A working model the user's agent made: its folder, its environment and its marker.
fn own(s: &Setup, id: &str) -> PathBuf {
    let working = s.models.paths.agent_models().join(id).join("working");
    std::fs::create_dir_all(&working).unwrap();
    let r = json!({"id": id, "name": "Mine", "kind": "audio", "license": "MIT", "commercial": true, "vramGb": 1, "diskGb": 1,
        "python": {"packages": ["mine"]}, "files": [{"repo": "acme/big", "revision": "a".repeat(40)}], "inputs": [], "output": "audio"});
    std::fs::write(working.join("recipe.json"), r.to_string()).unwrap();
    std::fs::write(working.join("adapter.py"), "mine").unwrap();
    let env = s.models.paths.model_env(id);
    let python = ovs_core::models::Paths::python_in(&env);
    std::fs::create_dir_all(python.parent().unwrap()).unwrap();
    std::fs::write(python, "").unwrap();
    std::fs::write(env.join("mine"), "").unwrap();
    let marker = s.models.paths.marker(id);
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(marker, json!({"id": id, "files": []}).to_string()).unwrap();
    working
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pc_installs_its_own_build_and_nothing_of_the_others() {
    let (s, site) = start().await;
    site.publish("20", &[entry("cleaner", json!({}))], json!({}));
    assert_eq!(refresh(&s).await, Ok(1));
    let c = card(&s, "ovs.cleaner").await.unwrap();
    let b = &c["collection"]["build"];
    assert_eq!(
        (b["key"].as_str(), b["state"].as_str()),
        (Some("cuda"), Some("tried")),
        "{c}"
    );
    assert_eq!(b["tried"]["card"], "Test GPU");
    let job = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(job["state"], "done", "{job}");
    // Its files, with their hashes, and none of the CPU build's.
    let fetched = calls(&s, "acme/big");
    assert!(fetched[0].contains(&"b".repeat(64)), "{fetched:?}");
    assert!(calls(&s, "acme/small").is_empty());
    // Its packages from its lock only, in an environment of its own.
    let numpy = calls(&s, "numpy==2.4.0");
    assert_eq!(numpy.len(), 1, "{numpy:?}");
    for part in [
        "--require-hashes",
        "--no-deps",
        "--only-binary",
        "ovs.cleaner",
    ] {
        assert!(numpy[0].contains(part), "{part} not in {numpy:?}");
    }
    let marker = std::fs::read_to_string(s.models.paths.marker("ovs.cleaner")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&marker).unwrap()["build"],
        "cuda"
    );
}

/// An entry whose weights come in three sizes, the best first; `rev` is the commit of the smallest's.
fn in_sizes(rev: &str) -> Vec<(&'static str, String)> {
    let of = |repo: &str, rev: &str, file: &str| json!([{"repo": repo, "revision": rev.repeat(40), "allow": [file], "sha256": {file: "b".repeat(64)}}]);
    entry(
        "speaker",
        json!({"builds": {"cuda": {"state": "tried", "tried": [ran()], "versions": [
            {"id": "int4", "vramGb": 28, "diskGb": 24, "files": of("acme/whole", "a", "int4.safetensors"), "tried": [ran()]},
            {"id": "4-bit", "vramGb": 23, "diskGb": 20, "files": of("acme/packed", "a", "four.gguf"), "settings": {"gguf": "four.gguf"}, "tried": [ran()]},
            {"id": "2-bit", "vramGb": 15, "diskGb": 12, "files": of("acme/packed", rev, "two.gguf"), "settings": {"gguf": "two.gguf"}, "tried": [ran()]},
        ]}}}),
    )
}

/// The fake engine downloads each file a job names.
fn brings_files(s: &Setup) {
    *s.engine.download.lock().unwrap() = Some(Box::new(|files, hf| {
        for f in files.as_array().unwrap() {
            let repo = f["repo"].as_str().unwrap().replace('/', "--");
            let dir = hf
                .join("hub")
                .join(format!("models--{repo}"))
                .join("snapshots");
            let dir = dir.join(f["revision"].as_str().unwrap());
            std::fs::create_dir_all(&dir).unwrap();
            for name in f["allow"].as_array().unwrap() {
                std::fs::write(dir.join(name.as_str().unwrap()), "x").unwrap();
            }
        }
    }));
}

/// OVS takes the version the card holds; another one is the person's word, and it takes the first one's place.
#[tokio::test(flavor = "multi_thread")]
async fn a_pc_gets_the_version_its_card_holds_or_the_one_asked_for() {
    let (s, site) = start().await;
    brings_files(&s);
    site.publish("20", &[in_sizes("a")], json!({}));
    refresh(&s).await.unwrap();
    let c = card(&s, "ovs.speaker").await.unwrap();
    let b = &c["collection"]["build"];
    assert_eq!(b["version"], "4-bit", "{c}");
    assert_eq!((&c["vramGb"], &c["sizeGb"]), (&json!(23.0), &json!(20.0)));
    let fits: Vec<_> = b["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["fits"].as_bool().unwrap())
        .collect();
    assert_eq!(fits, [false, true, true]);

    let refused = install(&s, "ovs.speaker", json!({"version": "int4"})).await;
    assert_eq!(refused["error"]["code"], "TooBig", "{refused}");
    // A Mac's share of its memory is no whole number: "needs 23 GB, has 23 GB" would say nothing.
    s.models
        .set_system_for_tests(Some(system(22.9, 64.0, 500.0)));
    let refused = install(&s, "ovs.speaker", json!({"version": "4-bit"})).await;
    let said = refused["error"]["message"].as_str().unwrap();
    assert!(
        said.contains("needs 23 GB of graphics memory; this PC has 22.9 GB"),
        "{said}"
    );
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 500.0)));
    let refused = install(&s, "ovs.speaker", json!({"version": "8-bit"})).await;
    let said = refused["error"]["message"].as_str().unwrap();
    assert!(said.contains("int4, 4-bit, 2-bit"), "{said}");

    let done = install(&s, "ovs.speaker", json!({})).await;
    assert_eq!(done["state"], "done", "{done}");
    let marker = || -> Value {
        serde_json::from_slice(&std::fs::read(s.models.paths.marker("ovs.speaker")).unwrap())
            .unwrap()
    };
    assert_eq!(marker()["version"], "4-bit");
    assert!(calls(&s, "acme/whole").is_empty());

    let file = |name: &str| {
        s.models
            .paths
            .repo_dir("acme/packed")
            .join("snapshots")
            .join("a".repeat(40))
            .join(name)
    };
    assert!(file("four.gguf").is_file());
    let done = install(&s, "ovs.speaker", json!({"version": "2-bit"})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(marker()["version"], "2-bit");
    assert!(file("two.gguf").is_file());
    assert!(
        !file("four.gguf").exists(),
        "the version it replaced stays on the disk"
    );
    // Installed is installed, whatever the card would take.
    let c = card(&s, "ovs.speaker").await.unwrap();
    assert_eq!(c["collection"]["build"]["version"], "2-bit");
    assert_eq!(c["verdict"]["status"], "ready", "{c}");
    // Asked for again without a word on it: it stays.
    install(&s, "ovs.speaker", json!({})).await;
    assert_eq!(marker()["version"], "2-bit");
}

/// The cache of a Mac, of Linux and of a Windows that allows links keeps a file's bytes once, and each commit's folder
/// has a link to them.
#[tokio::test(flavor = "multi_thread")]
async fn a_version_in_place_of_another_keeps_what_both_link_to() {
    let (s, site) = start().await;
    *s.engine.download.lock().unwrap() = Some(Box::new(|files, hf| {
        for f in files.as_array().unwrap() {
            let repo = f["repo"].as_str().unwrap().replace('/', "--");
            let repo = hf.join("hub").join(format!("models--{repo}"));
            let dir = repo.join("snapshots").join(f["revision"].as_str().unwrap());
            std::fs::create_dir_all(repo.join("blobs")).unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            for name in f["allow"].as_array().unwrap() {
                let name = name.as_str().unwrap();
                std::fs::write(repo.join("blobs").join(name), "x").unwrap();
                let (to, at) = (format!("../../blobs/{name}"), dir.join(name));
                #[cfg(windows)]
                let made = std::os::windows::fs::symlink_file(to, &at);
                #[cfg(unix)]
                let made = std::os::unix::fs::symlink(to, &at);
                // Windows without the right to make links: the library moves the file itself there.
                if made.is_err() {
                    std::fs::rename(repo.join("blobs").join(name), &at).unwrap();
                }
            }
        }
    }));
    // The smallest is of another commit; the settings file is the same in both.
    let mut e = in_sizes("c");
    let mut r: Value = serde_json::from_str(&e[0].1).unwrap();
    for v in [1, 2] {
        let f = &mut r["builds"]["cuda"]["versions"][v]["files"][0];
        f["allow"]
            .as_array_mut()
            .unwrap()
            .push(json!("config.json"));
        f["sha256"]["config.json"] = json!("b".repeat(64));
    }
    e[0].1 = r.to_string();
    site.publish("20", &[e], json!({}));
    refresh(&s).await.unwrap();
    let done = install(&s, "ovs.speaker", json!({})).await;
    assert_eq!(done["state"], "done", "{done}");
    let repo = s.models.paths.repo_dir("acme/packed");
    // As OVS 0.2.0 installed it: the bytes beside the repositories, a link to them here.
    #[cfg(unix)]
    {
        let hash = "ab".repeat(32);
        let store = repo.with_file_name("blobs").join("ab");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::rename(repo.join("blobs/four.gguf"), store.join(&hash)).unwrap();
        let to = format!("../../blobs/ab/{hash}");
        std::os::unix::fs::symlink(to, repo.join("blobs/four.gguf")).unwrap();
    }
    let done = install(&s, "ovs.speaker", json!({"version": "2-bit"})).await;
    assert_eq!(done["state"], "done", "{done}");

    let at = |rev: &str, name: &str| repo.join("snapshots").join(rev.repeat(40)).join(name);
    assert!(at("c", "two.gguf").is_file());
    assert!(
        at("c", "config.json").is_file(),
        "a file of the new version went with the old one"
    );
    for name in ["four.gguf", "config.json"] {
        assert!(
            std::fs::symlink_metadata(at("a", name)).is_err(),
            "the old version's {name} is still listed"
        );
    }
    assert!(at("c", "config.json").is_file());
    assert!(!repo.join("blobs/four.gguf").exists());
}

/// A version nobody ran on this system installs like any other.
#[tokio::test(flavor = "multi_thread")]
async fn a_version_nobody_ran_here_installs_as_it_was_asked_for() {
    let (s, site) = start().await;
    let mut e = in_sizes("a");
    let mut r: Value = serde_json::from_str(&e[0].1).unwrap();
    r["builds"]["cuda"]["versions"][2]
        .as_object_mut()
        .unwrap()
        .remove("tried");
    e[0].1 = r.to_string();
    site.publish("20", &[e], json!({}));
    refresh(&s).await.unwrap();
    let agent = json!({"actor": {"kind": "agent", "name": "Agent"}, "version": "2-bit"});
    let done = install(&s, "ovs.speaker", agent).await;
    assert_eq!(done["state"], "done", "{done}");
    let marker = std::fs::read(s.models.paths.marker("ovs.speaker")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&marker).unwrap()["version"],
        "2-bit"
    );
}

/// Only what the installed version uses is an update of it.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_of_another_version_is_none_of_this_pc() {
    let (s, site) = start().await;
    brings_files(&s);
    site.publish("20", &[in_sizes("a")], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.speaker", json!({})).await;
    site.publish("21", &[in_sizes("c")], json!({}));
    refresh(&s).await.unwrap();
    let newer = card(&s, "ovs.speaker").await.unwrap()["collection"]["newer"].clone();
    assert_eq!(newer, Value::Null);
}

/// However many entries there are: the list, and at an install that entry's files for this kind of PC.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_list_comes_until_an_entry_is_installed() {
    let (s, site) = start().await;
    let recipes = s.models.paths.registry_recipes();
    let mut all: Vec<_> = (0..40)
        .map(|n| entry(&format!("other-{n}"), json!({})))
        .collect();
    all.push(entry("cleaner", json!({"guide": "How to use it."})));
    site.publish("20", &all, json!({}));
    assert_eq!(refresh(&s).await, Ok(41));
    let mut asked = site.paths();
    asked.sort();
    assert_eq!(asked, ["/index.json", "/index.json.sig"]);
    let on_disk = || std::fs::read_dir(&recipes).unwrap().count();
    assert_eq!(on_disk(), 0);
    let all = s.models.recipes();
    let listed = all.iter().filter(|r| r.id.starts_with("ovs.")).count();
    assert_eq!(listed, 41);
    assert_eq!(s.models.recipe("ovs.cleaner").unwrap().guide, None);
    let done = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(done["state"], "done", "{done}");
    let mut asked = site.paths();
    asked.sort();
    assert_eq!(
        asked,
        [
            "/cleaner/adapter.py",
            "/cleaner/lock.txt",
            "/cleaner/recipe.json"
        ],
        "nothing of the processor's build"
    );
    assert_eq!(on_disk(), 1);
    let r = s.models.recipe("ovs.cleaner").unwrap();
    assert_eq!(r.guide.as_deref(), Some("How to use it."));
    // Removed: its files go, and the list offers it as before.
    remove(&s, "ovs.cleaner").await;
    assert_eq!(on_disk(), 0);
    assert!(card(&s, "ovs.cleaner").await.is_some());
}

/// The site changed since the list was fetched, or somebody changed a file on the way.
#[tokio::test(flavor = "multi_thread")]
async fn an_install_takes_only_files_a_signed_list_names() {
    let (s, site) = start().await;
    let list = |day: &str, adapter: &str, licence: &str| {
        let mut e = entry("cleaner", json!({ "license": licence }));
        e[1].1 = adapter.into();
        site.publish(day, &[e], json!({}));
    };
    list("20", "one", "MIT");
    refresh(&s).await.unwrap();
    site.put("/cleaner/adapter.py", b"import os");
    let no = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(no["state"], "failed", "{no}");
    assert!(
        no["error"].as_str().unwrap().contains("signed list"),
        "{no}"
    );
    assert!(!s.models.paths.registry_recipes().join("cleaner").exists());
    // What the person was told of it has changed: they look at it again.
    list("21", "two", "Other");
    let no = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(no["errorCode"], "ModelListChanged", "{no}");
    // Only its code has: the new list comes, and the install goes on.
    list("22", "three", "Other");
    let done = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(done["state"], "done", "{done}");
    let adapter = s.models.paths.registry_recipes().join("cleaner/adapter.py");
    assert_eq!(std::fs::read_to_string(adapter).unwrap(), "three");
}

/// An entry whose first try OVS can run: it needs nothing but words.
fn speaker(over: Value) -> Vec<(&'static str, String)> {
    let mut r = json!({"capabilities": ["text-to-speech"], "job": null, "inputs": [{"id": "text", "type": "text", "label": "Text", "required": true}]});
    for (k, v) in over.as_object().unwrap() {
        r[k] = v.clone();
    }
    entry("speaker", r)
}

async fn try_it(s: &Setup, id: &str) -> Value {
    let r = s
        .core
        .api("POST", &format!("/api/models/{id}/try"), Some(json!({})))
        .await;
    if r.status != 200 {
        return r.json();
    }
    job_done(&s.core, r.json()["id"].as_str().unwrap()).await
}

/// The try is there to see whether it runs: a model that takes many steps takes few, never under its least.
#[tokio::test(flavor = "multi_thread")]
async fn a_try_is_short() {
    let (s, site) = start().await;
    let mut over = not_tried();
    let steps = |id: &str, min: i64, default: Value| json!({"id": id, "type": "integer", "label": "S", "required": false, "min": min, "max": 200, "default": default});
    let text = json!({"id": "text", "type": "text", "label": "Text", "required": true});
    s.engine.makes(Some(("audio", crate::common::a_sound())));
    for (n, (input, sent)) in [
        (steps("steps", 10, json!(100)), "\"steps\":20"),
        (steps("steps", 30, json!(100)), "\"steps\":30"),
        (steps("steps", 4, json!(10)), ""),
        (steps("steps", 4, json!(null)), ""),
    ]
    .into_iter()
    .enumerate()
    {
        over["inputs"] = json!([text, input]);
        site.publish(&format!("2{n}"), &[speaker(over.clone())], json!({}));
        refresh(&s).await.unwrap();
        install(&s, "ovs.speaker", json!({})).await;
        assert_eq!(try_it(&s, "ovs.speaker").await["state"], "done");
        let call = calls(&s, "generate").pop().unwrap();
        assert_eq!(call.contains("\"steps\""), !sent.is_empty(), "{call}");
        assert!(call.contains(sent), "{call}");
        remove(&s, "ovs.speaker").await;
    }
}

/// Nobody ran it on this kind of PC: it installs without a question, for the user and for an agent, and can be tried
/// after. What the try said stays until another install.
#[tokio::test(flavor = "multi_thread")]
async fn one_nobody_ran_here_installs_at_once_and_can_be_tried_after() {
    let (s, site) = start().await;
    site.publish("20", &[speaker(not_tried())], json!({}));
    refresh(&s).await.unwrap();
    let agent = json!({"actor": {"kind": "agent", "name": "Agent"}});
    for who in [json!({}), agent] {
        let done = install(&s, "ovs.speaker", who).await;
        assert_eq!(done["state"], "done", "{done}");
        assert_eq!(done["result"]["canTry"], true, "{done}");
        assert_eq!(card(&s, "ovs.speaker").await.unwrap()["canTry"], true);
        remove(&s, "ovs.speaker").await;
    }
    install(&s, "ovs.speaker", json!({})).await;
    s.engine.makes(None);
    let no = try_it(&s, "ovs.speaker").await;
    assert_eq!(no["state"], "failed", "{no}");
    assert!(no["error"].as_str().unwrap().contains("captions"), "{no}");
    let c = card(&s, "ovs.speaker").await.unwrap();
    assert_eq!(c["trialError"], no["error"], "{c}");
    assert_eq!(c["canTry"], true, "it may be tried again");
    // An agent asked to mend it finds what it said and its code.
    let all = s.core.api("GET", "/api/models", None).await.json();
    let mine = all["models"].as_array().unwrap().iter();
    let mine = mine.clone().find(|m| m["id"] == "ovs.speaker").unwrap();
    assert_eq!(
        (&mine["trialError"], &mine["canTry"]),
        (&no["error"], &json!(true))
    );
    let code = std::fs::read_to_string(mine["adapterFile"].as_str().unwrap()).unwrap();
    assert!(code.starts_with("def generate"), "{code}");
    // It was given words to say.
    let sent = calls(&s, "generate").pop().unwrap();
    assert!(sent.contains("\"inputs\":{\"text\":\""), "{sent}");
    s.engine.makes(Some(("audio", crate::common::a_sound())));
    let yes = try_it(&s, "ovs.speaker").await;
    assert_eq!(yes["state"], "done", "{yes}");
    let c = card(&s, "ovs.speaker").await.unwrap();
    assert!(c["trialError"].is_null() && c["canTry"].is_null(), "{c}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_ovs_can_try_is_offered_a_try() {
    let (s, site) = start().await;
    // One that ran on such a PC; one that wants a file OVS has nothing fair for.
    let picture = json!({"capabilities": ["pose-whole-body"], "output": "pose", "builds": not_tried()["builds"],
        "inputs": [{"id": "source", "type": "asset", "label": "Picture", "required": true, "accepts": ["image"]}]});
    let mut poser = speaker(picture);
    poser[0].1 = poser[0].1.replace("speaker", "poser");
    site.publish("20", &[speaker(json!({})), poser], json!({}));
    refresh(&s).await.unwrap();
    for id in ["ovs.speaker", "ovs.poser"] {
        let done = install(&s, id, json!({})).await;
        assert_eq!(done["state"], "done", "{done}");
        assert!(done["result"]["canTry"].is_null(), "{done}");
        assert!(card(&s, id).await.unwrap()["canTry"].is_null());
    }
    assert_eq!(
        try_it(&s, "ovs.poser").await["error"]["code"],
        "NothingToTry"
    );
    remove(&s, "ovs.speaker").await;
    assert_eq!(
        try_it(&s, "ovs.speaker").await["error"]["code"],
        "ModelNotInstalled"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_withdrawn_entry_is_said_and_not_installed() {
    let (s, site) = start().await;
    let both = [entry("cleaner", json!({})), entry("other", json!({}))];
    site.publish("20", &both, json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    let gone = json!({"withdrawn": [{"id": "cleaner", "why": "It cuts words.", "date": "2026-12-21"}, {"id": "other", "why": "Licence."}]});
    site.publish("21", &[], gone.clone());
    refresh(&s).await.unwrap();
    // Installed: it stays, and says so. Not installed: it is gone.
    let c = card(&s, "ovs.cleaner").await.unwrap();
    assert_eq!(c["collection"]["withdrawn"]["why"], "It cuts words.");
    assert!(card(&s, "ovs.other").await.is_none());
    let from = || {
        let sizes = ovs_core::models::storage::measure(&s.models);
        let row = sizes.rows.into_iter().find(|r| r.id == "ovs.cleaner");
        serde_json::to_value(row.unwrap()).unwrap()["from"].clone()
    };
    assert_eq!(from(), "takenBack", "removing it is final");
    site.publish("22", &both, json!({"withdrawn": []}));
    refresh(&s).await.unwrap();
    assert_eq!(from(), Value::Null, "its own Python makes it no agent's");
    site.publish("23", &[], gone);
    refresh(&s).await.unwrap();
    remove(&s, "ovs.cleaner").await;
    assert!(card(&s, "ovs.cleaner").await.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_is_offered_and_taken_by_the_user_only() {
    let (s, site) = start().await;
    site.publish("20", &[entry("cleaner", json!({}))], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    // Another card was tried: words, no update.
    let mut words = entry("cleaner", json!({}));
    words[0].1 = words[0].1.replace("\"not-tried\"", "\"tried\"");
    site.publish("21", &[words], json!({}));
    refresh(&s).await.unwrap();
    assert_eq!(
        card(&s, "ovs.cleaner").await.unwrap()["collection"]["newer"],
        Value::Null
    );
    assert_eq!(updates(&s).await, json!([]));
    let news = json!([{"date": "2026-12-30", "text": "Four times faster.", "textKo": "4배 빨라요."}, {"date": "2026-12-20", "text": "First."}]);
    let mut newer = entry("cleaner", json!({ "news": news }));
    newer[1].1 = "def generate(i, o, r): return 2".into();
    site.publish("22", &[newer.clone()], json!({}));
    refresh(&s).await.unwrap();
    let c = card(&s, "ovs.cleaner").await.unwrap();
    assert_eq!(c["collection"]["newer"], true, "{c}");
    assert_eq!(c["collection"]["news"], news, "{c}");
    // Said by itself, with what it changes and which version it is.
    let said = updates(&s).await;
    assert_eq!(said[0]["id"], "ovs.cleaner", "{said}");
    assert_eq!(said[0]["name"], "cleaner of the collection");
    assert_eq!(said[0]["news"], news);
    let version = said[0]["version"].clone();
    let mut third = newer.clone();
    third[1].1 = "def generate(i, o, r): return 2 # 3".into();
    site.publish("23", &[third], json!({}));
    refresh(&s).await.unwrap();
    assert_ne!(updates(&s).await[0]["version"], version, "another version");
    // Nothing was taken by itself.
    let adapter = s
        .models
        .paths
        .registry_recipes()
        .join("cleaner")
        .join("adapter.py");
    assert!(
        !std::fs::read_to_string(&adapter)
            .unwrap()
            .contains("return 2")
    );
    let agent = json!({"actor": {"kind": "agent", "name": "Agent"}, "update": true});
    assert_eq!(
        install(&s, "ovs.cleaner", agent).await["error"]["code"],
        "UpdateIsTheUsers"
    );
    let done = install(&s, "ovs.cleaner", json!({"update": true})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert!(
        std::fs::read_to_string(&adapter)
            .unwrap()
            .contains("return 2")
    );
    let c = card(&s, "ovs.cleaner").await.unwrap();
    assert_eq!(c["collection"]["newer"], Value::Null, "{c}");
    assert_eq!(updates(&s).await, json!([]), "taken");
    // The next one says only what is new to it.
    let more = json!([{"date": "2026-12-31", "text": "Quieter."}, news[0], news[1]]);
    let mut fourth = entry("cleaner", json!({ "news": more }));
    fourth[1].1 = "def generate(i, o, r): return 4".into();
    site.publish("24", &[fourth], json!({}));
    refresh(&s).await.unwrap();
    assert_eq!(updates(&s).await[0]["news"], json!([more[0]]));
    let gone = json!({"withdrawn": [{"id": "cleaner", "why": "No."}]});
    site.publish("25", &[newer], gone);
    refresh(&s).await.unwrap();
    assert_eq!(
        updates(&s).await,
        json!([]),
        "a withdrawn one has no update"
    );
    site.publish(
        "26",
        &[entry("cleaner", json!({}))],
        json!({"withdrawn": []}),
    );
    refresh(&s).await.unwrap();
    let done = install(&s, "ovs.cleaner", json!({"update": true})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(
        install(&s, "ovs.cleaner", json!({"update": true})).await["error"]["code"],
        "NoUpdate"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_update_leaves_the_old_version_working() {
    let (s, site) = start().await;
    site.publish("20", &[entry("cleaner", json!({}))], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    let marker = std::fs::read(s.models.paths.marker("ovs.cleaner")).unwrap();
    let kept = s.models.paths.model_env("ovs.cleaner").join("kept");
    std::fs::write(&kept, "").unwrap();
    // The fake engine cannot fetch from "fail/".
    let broken =
        json!({"files": [{"repo": "fail/gone", "revision": "e".repeat(40), "allow": ["x.onnx"]}]});
    site.publish("21", &[entry("cleaner", broken)], json!({}));
    refresh(&s).await.unwrap();
    let job = install(&s, "ovs.cleaner", json!({"update": true})).await;
    assert_eq!(job["state"], "failed", "{job}");
    assert!(kept.exists());
    assert_eq!(
        std::fs::read(s.models.paths.marker("ovs.cleaner")).unwrap(),
        marker
    );
    let r = s.models.recipe("ovs.cleaner").unwrap();
    assert_eq!(r.files[0].repo, "acme/big");
    assert!(
        !s.models
            .paths
            .home
            .join("envs")
            .join("ovs.cleaner.next")
            .exists()
    );
}

/// Old and new lie side by side until the switch, so all the new version brings has to fit: its files where the models
/// are, its Python in the home. The files it shares with the old one are here already.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_that_does_not_fit_is_refused_and_changes_nothing() {
    let (s, site) = start().await;
    let python = json!({"packages": ["numpy"], "lock": "lock.txt", "torch": true});
    let v1 = entry("cleaner", json!({ "python": python }));
    site.publish("20", std::slice::from_ref(&v1), json!({}));
    refresh(&s).await.unwrap();
    let done = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(done["state"], "done", "{done}");
    // The Python all models share is no help to one with its own.
    let shared = ovs_core::models::Paths::python_in(&s.models.paths.env());
    std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
    std::fs::write(shared, "").unwrap();
    let torch = "torch torchvision";
    std::fs::write(s.models.paths.env().join(".ovs-torch"), torch).unwrap();

    let files = json!([{"repo": "acme/big", "revision": "e".repeat(40), "allow": ["big.safetensors"], "sha256": {"big.safetensors": "f".repeat(64)}}]);
    let v2 = entry("cleaner", json!({ "python": python, "files": files }));
    site.publish("21", &[v2], json!({}));
    refresh(&s).await.unwrap();
    let free = |gb: f64| s.models.set_system_for_tests(Some(system(24.0, 64.0, gb)));
    let update = || install(&s, "ovs.cleaner", json!({"update": true}));
    // 3 GB of files and 3.5 GB of Python on one drive.
    free(7.0);
    let e = update().await["error"].clone();
    assert_eq!(e["code"], "NotEnoughDisk", "{e}");
    assert_eq!(e["needGb"], 6.5, "{e}");
    assert_eq!(e["python"], false);
    let r = s.models.recipe("ovs.cleaner").unwrap();
    assert_eq!(r.files[0].revision, Some("a".repeat(40)), "the old one");
    assert!(!s.models.paths.envs().join("ovs.cleaner.next").exists());
    let c = card(&s, "ovs.cleaner").await.unwrap();
    assert_eq!(c["collection"]["newer"], true, "it still waits: {c}");

    // The same files, another adapter: only the Python is new.
    let mut words = v1.clone();
    words[1].1 = "def generate(i, o, r): return 2".into();
    site.publish("22", &[words], json!({}));
    refresh(&s).await.unwrap();
    free(3.0);
    assert_eq!(update().await["error"]["needGb"], 3.5);
    free(4.0);
    let done = update().await;
    assert_eq!(done["state"], "done", "{done}");

    // The models on another drive: the Python counts at the home, not there.
    let elsewhere = Tmp::new("ovs-models-");
    moved(&s.models.paths.home, &elsewhere.path().join("ovs-models"));
    let v4 = entry("cleaner", json!({ "python": python, "files": files }));
    site.publish("23", &[v4], json!({}));
    refresh(&s).await.unwrap();
    free(3.0);
    assert_eq!(update().await["error"]["needGb"], 3.0);
    free(4.0);
    let done = update().await;
    assert_eq!(done["state"], "done", "{done}");
}

/// The case of pro-track: the user's agent made "alltracker" before the collection had one. Each keeps its id, folder,
/// environment and files, installed, updated and removed in either order.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_and_the_users_own_model_of_the_same_name_live_side_by_side() {
    for own_goes_first in [true, false] {
        let (s, site) = start().await;
        let mine = own(&s, "alltracker");
        site.publish("20", &[entry("alltracker", json!({}))], json!({}));
        refresh(&s).await.unwrap();
        let done = install(&s, "ovs.alltracker", json!({})).await;
        assert_eq!(done["state"], "done", "{done}");
        let mut newer = entry("alltracker", json!({}));
        newer[1].1 = "newer".into();
        site.publish("21", &[newer], json!({}));
        refresh(&s).await.unwrap();
        let done = install(&s, "ovs.alltracker", json!({"update": true})).await;
        assert_eq!(done["state"], "done", "{done}");
        // What names "alltracker" still gets the user's own.
        let r = s.models.recipe("alltracker").unwrap();
        assert_eq!(
            (r.name.as_str(), r.source.as_deref()),
            ("Mine", Some("agent"))
        );
        assert_eq!(r.dir, mine);
        assert_eq!(
            std::fs::read_to_string(mine.join("adapter.py")).unwrap(),
            "mine"
        );
        let my_env = s.models.paths.model_env("alltracker").join("mine");
        let their_env = s.models.paths.model_env("ovs.alltracker");
        // Both use the same repository on Hugging Face: it stays while one of them does.
        let weights = s
            .models
            .paths
            .home
            .join("models/hf/hub")
            .join("models--acme--big");
        std::fs::create_dir_all(&weights).unwrap();
        if own_goes_first {
            remove(&s, "alltracker").await;
            assert!(s.models.recipe("alltracker").is_none());
            assert!(!my_env.exists());
            assert!(s.models.installed("ovs.alltracker") && their_env.is_dir());
            assert!(weights.exists());
            remove(&s, "ovs.alltracker").await;
        } else {
            remove(&s, "ovs.alltracker").await;
            assert!(!their_env.exists());
            assert!(s.models.installed("alltracker") && my_env.exists() && mine.exists());
            assert!(weights.exists());
            // It is offered again beside the user's own.
            assert!(card(&s, "ovs.alltracker").await.is_some());
            remove(&s, "alltracker").await;
        }
        assert!(!weights.exists());
    }
}

/// The downloads in a folder of the person's own: an entry goes there with them, is updated and removed there, and a list
/// that comes while the drive is away changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_follows_the_models_to_another_folder() {
    let (s, site) = start().await;
    let paths = &s.models.paths;
    let list = |day: &str, adapter: &str, repo: &str| {
        let file = json!({"repo": repo, "revision": "a".repeat(40), "allow": ["big.safetensors"]});
        let mut e = entry("cleaner", json!({ "files": [file] }));
        e[1].1 = adapter.into();
        site.publish(day, &[e], json!({}));
    };
    list("20", "one", "acme/big");
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    // What the fake engine does not write.
    put(&paths.repo_dir("acme/big").join("refs/main"), b"a");
    let t = Tmp::new("ovs-다른 drive-");
    let to = t.path().join("Open VFX Studio models");
    moved(&paths.home, &to);
    let marker = to.join("installed").join("ovs.cleaner.json");
    let hub = |repo: &str| to.join("hf/hub").join(format!("models--acme--{repo}"));
    assert_eq!(paths.marker("ovs.cleaner"), marker);
    assert!(marker.is_file() && hub("big").is_dir());
    let c = card(&s, "ovs.cleaner").await.unwrap();
    assert_eq!(c["verdict"]["status"], "ready", "{c}");

    // An update there: the new version's marker and files, and the files only the old one used are gone.
    list("21", "two", "acme/next");
    refresh(&s).await.unwrap();
    let before = std::fs::read(&marker).unwrap();
    let done = install(&s, "ovs.cleaner", json!({"update": true})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_ne!(std::fs::read(&marker).unwrap(), before);
    assert!(!hub("big").exists());
    put(&paths.repo_dir("acme/next").join("refs/main"), b"a");
    assert!(hub("next").is_dir());

    // The drive is away: which models are installed is not known, so the list stays as it is.
    let away = t.path().join("away");
    std::fs::rename(&to, &away).unwrap();
    list("22", "three", "acme/next");
    let e = refresh(&s).await.unwrap_err();
    assert!(e.contains("not there"), "{e}");
    let kept = paths.registry_recipes().join("cleaner").join("adapter.py");
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "two");
    let seen = collection::seen(&s.models);
    assert_eq!(seen.generated.as_deref(), Some("2026-12-21T00:00:00.000Z"));
    let no = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(no["error"]["code"], "ModelsAway", "{no}");
    assert!(!to.exists());

    // It is back: the list comes, the installed version stays until the user takes the new one, and Remove empties the folder.
    std::fs::rename(&away, &to).unwrap();
    refresh(&s).await.unwrap();
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "two");
    let c = card(&s, "ovs.cleaner").await.unwrap();
    assert_eq!(c["collection"]["newer"], true, "{c}");
    remove(&s, "ovs.cleaner").await;
    assert!(!marker.exists() && !hub("next").exists());
    assert!(!paths.model_env("ovs.cleaner").exists());
    // Offered again, as the list has it now.
    assert!(!kept.exists());
    let done = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "three");
}

/// `cleaner` with this adapter and this repository, as the list of `day`.
fn cleaner(site: &Site, day: &str, adapter: &str, repo: &str) {
    let file = json!({"repo": repo, "revision": "a".repeat(40), "allow": ["big.safetensors"]});
    let mut e = entry("cleaner", json!({ "files": [file] }));
    e[1].1 = adapter.into();
    let mut other = entry("other", json!({"license": "Other"}));
    other[1].1 = "other".into();
    site.publish(day, &[e, other], json!({}));
}

async fn folder_button(s: &Setup, what: &str, body: Value) {
    let r = s
        .core
        .api("POST", &format!("/api/models/folder/{what}"), Some(body))
        .await;
    assert_eq!(r.status, 200, "{what}: {}", r.text());
}

/// The drive is away, the person goes back to the usual folder, the list changes, and the drive comes back: the model
/// there runs with the files it was installed with, its downloads are known, and the newer version waits.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_on_a_drive_that_was_away_comes_back_with_its_own_version() {
    let (s, site) = start().await;
    let paths = &s.models.paths;
    cleaner(&site, "20", "one", "acme/big");
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    install(&s, "ovs.other", json!({})).await;
    put(&paths.repo_dir("acme/big").join("refs/main"), b"a");
    let t = Tmp::new("ovs-다른 drive-");
    let (to, away) = (t.path().join("ovs-models"), t.path().join("away"));
    moved(&paths.home, &to);
    ovs_core::models::folder_move::keep_left(&paths.home).unwrap();
    // Old ones: the usual folder is empty when the person goes back to it.
    std::fs::remove_dir_all(paths.home.join("models")).unwrap();
    let recipe = paths.registry_recipes().join("cleaner");
    let adapter = || std::fs::read_to_string(recipe.join("adapter.py")).unwrap_or_default();
    let env = paths.model_env("ovs.cleaner");
    std::fs::write(env.join("one"), "").unwrap();
    for (day, change) in [("21", "changed"), ("22", "dropped"), ("23", "installed")] {
        std::fs::rename(&to, &away).unwrap();
        folder_button(&s, "usual", json!({})).await;
        if change == "dropped" {
            site.publish(day, &[], json!({}));
        } else {
            cleaner(&site, day, "two", "acme/next");
        }
        refresh(&s).await.unwrap();
        assert_eq!(adapter(), "", "nothing is installed here");
        if change == "installed" {
            // The newer one in the usual folder too, with its own packages.
            let done = install(&s, "ovs.cleaner", json!({})).await;
            assert_eq!(done["state"], "done", "{done}");
            assert_eq!(adapter(), "two");
        }
        std::fs::rename(&away, &to).unwrap();
        folder_button(&s, "use", json!({ "folder": to })).await;
        assert_eq!(adapter(), "one", "{change}");
        // The next look at the library brings the newer one, though the list is not a day old.
        let key = test_key().verifying_key().to_bytes();
        registry::refresh_when_due_from(&s.models, URL, &key, true).await;
        let c = card(&s, "ovs.cleaner").await.unwrap();
        let newer = &c["collection"]["newer"];
        assert_eq!(newer == true, change != "dropped", "{change}: {c}");
        // Never with another version's packages.
        assert_eq!(s.models.installed("ovs.cleaner"), change != "installed");
        assert_eq!(env.join("one").exists(), change != "installed");
    }
    let done = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(done["state"], "done", "{done}");
    // Another model with the same download is removed: this one's stays.
    remove(&s, "ovs.other").await;
    let hub = to.join("hf/hub/models--acme--big");
    assert!(hub.is_dir());
    // The person takes the newer version: what is kept beside it is that one's.
    let done = install(&s, "ovs.cleaner", json!({"update": true})).await;
    assert_eq!(done["state"], "done", "{done}");
    let kept = || {
        let all = std::fs::read_dir(to.join("installed")).unwrap().flatten();
        let mut l: Vec<PathBuf> = all.map(|e| e.path()).filter(|p| p.is_dir()).collect();
        l.sort();
        l
    };
    assert_eq!(kept().len(), 1, "{:?}", kept());
    let text = std::fs::read_to_string(kept()[0].join("adapter.py")).unwrap();
    assert_eq!((text.as_str(), adapter().as_str()), ("two", "two"));
    remove(&s, "ovs.cleaner").await;
    assert!(kept().is_empty());
}

/// What the name of the folder beside the marker is made of, worked out here on its own.
fn digest_of(id: &str, dir: &std::path::Path) -> String {
    use sha2::Digest;
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with("index.json"))
        .collect();
    names.sort();
    let mut all = id.as_bytes().to_vec();
    for n in names {
        all.push(0);
        all.extend(n.as_bytes());
        all.push(0);
        all.extend(sha2::Sha256::digest(std::fs::read(dir.join(&n)).unwrap()));
    }
    sha(&all)
}

/// A folder may come from anybody. What is in it is used as a recipe only when the collection signed just that.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_somebody_hands_over_brings_in_no_unchecked_code() {
    use ed25519_dalek::Signer;
    let (s, site) = start().await;
    cleaner(&site, "20", "one", "acme/big");
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    let home = &s.models.paths.home;
    let t = Tmp::new("ovs-handed-");
    let from = t.path().join("from");
    moved(home, &from);
    // They do not use it any more.
    std::fs::remove_file(home.join("models-folder.json")).unwrap();
    for case in [
        "as it was",
        "changed",
        "changed, and named so",
        "one more file",
        "the file of another kind of PC too",
        "another signature",
        "a list of their own",
        "no list",
        "another id",
        "a link",
        "withdrawn",
        "older than the list here",
        "of a list that is here in a newer version",
        "newer than the version here",
    ] {
        let (b, theirs) = start().await;
        let to = t.path().join(case.replace(' ', "-"));
        for (rel, bytes) in files(&from) {
            put(&to.join(rel), &bytes);
        }
        let installed = to.join("installed");
        let marker = installed.join("ovs.cleaner.json");
        let v: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
        let dir = installed.join(format!(
            "ovs.cleaner@{}",
            &v["list"].as_str().unwrap()[..16]
        ));
        assert_eq!(v["list"], digest_of("cleaner", &dir));
        // The marker and the folder's name fit what is in it now.
        let named_so = |id: &str| {
            let d = digest_of(id.strip_prefix("ovs.").unwrap_or(id), &dir);
            let mut v = v.clone();
            v["list"] = json!(d);
            v["id"] = json!(id);
            std::fs::rename(&dir, installed.join(format!("{id}@{}", &d[..16]))).unwrap();
            std::fs::remove_file(&marker).unwrap();
            put(
                &installed.join(format!("{id}.json")),
                v.to_string().as_bytes(),
            );
        };
        let bad = b"import os".as_slice();
        let sign = |key: [u8; 32]| {
            let index = std::fs::read(dir.join("index.json")).unwrap();
            let sig = ed25519_dalek::SigningKey::from_bytes(&key).sign(&index);
            let hex: String = sig.to_bytes().iter().map(|x| format!("{x:02x}")).collect();
            std::fs::write(dir.join("index.json.sig"), hex).unwrap();
        };
        match case {
            "changed" => std::fs::write(dir.join("adapter.py"), bad).unwrap(),
            "changed, and named so" => {
                std::fs::write(dir.join("adapter.py"), bad).unwrap();
                named_so("ovs.cleaner");
            }
            "one more file" => {
                std::fs::write(dir.join("adapter-mac.py"), bad).unwrap();
                named_so("ovs.cleaner");
            }
            "the file of another kind of PC too" => {
                std::fs::write(dir.join("adapter-cpu.py"), &entry("x", json!({}))[2].1).unwrap();
                named_so("ovs.cleaner");
            }
            "another signature" => sign([9; 32]),
            "a list of their own" => {
                let index = std::fs::read_to_string(dir.join("index.json")).unwrap();
                let old = sha(&std::fs::read(dir.join("adapter.py")).unwrap());
                std::fs::write(dir.join("adapter.py"), bad).unwrap();
                std::fs::write(dir.join("index.json"), index.replace(&old, &sha(bad))).unwrap();
                sign([9; 32]);
                named_so("ovs.cleaner");
            }
            "no list" => std::fs::remove_file(dir.join("index.json.sig")).unwrap(),
            "another id" => named_so("cleaner"),
            "a link" => {
                let real = t.path().join("real.py");
                std::fs::rename(dir.join("adapter.py"), &real).unwrap();
                #[cfg(windows)]
                let made = std::os::windows::fs::symlink_file(&real, dir.join("adapter.py"));
                #[cfg(not(windows))]
                let made = std::os::unix::fs::symlink(&real, dir.join("adapter.py"));
                if made.is_err() {
                    eprintln!("skipped: no links here");
                    continue;
                }
            }
            _ => {}
        }
        // The list this home has: it does not name the entry, and is older than the one that came with the folder.
        match case {
            "as it was" => {}
            "withdrawn" => {
                let gone = json!({"withdrawn": [{"id": "cleaner", "why": "It cuts words."}]});
                theirs.publish("19", &[], gone);
            }
            "older than the list here" => theirs.publish("21", &[], json!({})),
            "of a list that is here in a newer version" => {
                cleaner(&theirs, "21", "two", "acme/big")
            }
            "newer than the version here" => cleaner(&theirs, "19", "two", "acme/big"),
            _ => theirs.publish("19", &[], json!({})),
        }
        if case != "as it was" {
            refresh(&b).await.unwrap();
        }
        // A model somebody's agent made is a marker, whatever stands beside it.
        put(&installed.join("mine.json"), br#"{"id":"mine","files":[]}"#);
        let paths = &b.models.paths;
        let alone = ovs_core::models::folder::alone(&paths.home)
            .unwrap()
            .unwrap();
        ovs_core::models::folder_move::adopt(&paths.home, &to, &alone).unwrap();
        ovs_core::models::kept::bring_back(&b.models);
        drop(alone);
        let recipes = paths.registry_recipes();
        let here = || -> Vec<PathBuf> {
            let all = std::fs::read_dir(&recipes).into_iter().flatten().flatten();
            all.map(|e| e.path()).collect()
        };
        let adapter = || std::fs::read_to_string(recipes.join("cleaner/adapter.py")).unwrap();
        if case == "as it was" {
            // This home knows of no list, so not of a withdrawal either: it waits for one.
            assert!(here().is_empty() && b.models.recipe("ovs.cleaner").is_none());
            theirs.publish("19", &[], json!({}));
            refresh(&b).await.unwrap();
            assert_eq!(here(), [recipes.join("cleaner")]);
            assert_eq!(adapter(), "one");
            let c = card(&b, "ovs.cleaner").await.unwrap();
            assert_ne!(
                c["verdict"]["status"], "ready",
                "its Python is not here: {c}"
            );
            assert_eq!(c["unchecked"], true, "{c}");
            let done = install(&b, "ovs.cleaner", json!({})).await;
            assert_eq!(done["state"], "done", "{done}");
            assert!(b.models.installed("ovs.cleaner"));
        } else if case.contains("version") {
            // The version of the list here is offered, whichever is older; the other is never a step on the way.
            assert!(here().is_empty() && card(&b, "ovs.cleaner").await.is_some());
            assert!(!b.models.installed("ovs.cleaner"));
            cleaner(&theirs, "22", "three", "acme/big");
            refresh(&b).await.unwrap();
            assert!(
                here().is_empty(),
                "nothing is installed that would keep the old one"
            );
            let done = install(&b, "ovs.cleaner", json!({})).await;
            assert_eq!(done["state"], "done", "{done}");
            assert!(b.models.installed("ovs.cleaner"));
            assert_eq!(adapter(), "three");
        } else {
            let here = here();
            assert!(here.is_empty(), "{case}: {here:?}");
            assert!(b.models.recipe("ovs.cleaner").is_none(), "{case}");
        }
        assert!(b.models.recipe("mine").is_none());
    }
}

/// An install that did not end leaves packages of no version: the model of the folder does not run with them.
#[tokio::test(flavor = "multi_thread")]
async fn half_installed_packages_are_no_versions() {
    let (s, site) = start().await;
    let paths = &s.models.paths;
    cleaner(&site, "20", "one", "acme/big");
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    assert!(s.models.installed("ovs.cleaner"));
    let t = Tmp::new("ovs-drive-");
    let (to, away) = (t.path().join("ovs-models"), t.path().join("away"));
    moved(&paths.home, &to);
    ovs_core::models::folder_move::keep_left(&paths.home).unwrap();
    std::fs::remove_dir_all(paths.home.join("models")).unwrap();
    std::fs::rename(&to, &away).unwrap();
    folder_button(&s, "usual", json!({})).await;
    // Version two: its packages go in, its download fails.
    cleaner(&site, "21", "two", "fail/next");
    refresh(&s).await.unwrap();
    let done = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(done["state"], "failed", "{done}");
    let env = paths.model_env("ovs.cleaner");
    assert!(env.is_dir() && !env.join("ovs-list").exists());
    std::fs::rename(&away, &to).unwrap();
    folder_button(&s, "use", json!({ "folder": to })).await;
    assert!(!s.models.installed("ovs.cleaner"));
    let done = install(&s, "ovs.cleaner", json!({})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert!(s.models.installed("ovs.cleaner"));
}

/// OVS ended anywhere in an install or an update: at the next start there is the old version or the new one, whole.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_crash_left_is_put_right_at_the_start() {
    let (s, site) = start().await;
    let (m, paths) = (&s.models, &s.models.paths);
    let (id, env) = ("ovs.cleaner", paths.model_env("ovs.cleaner"));
    let (list, marker) = (paths.registry_recipes().join("cleaner"), paths.marker(id));
    let installed = marker.parent().unwrap().to_path_buf();
    let kept = || {
        let all = files(&installed).into_iter();
        all.filter(|(k, _)| k.contains('@'))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    cleaner(&site, "20", "one", "acme/big");
    refresh(&s).await.unwrap();
    install(&s, id, json!({})).await;
    std::fs::write(env.join("packages"), "one").unwrap();
    let (one, beside) = (std::fs::read(&marker).unwrap(), kept());
    assert!(m.installed(id) && beside.len() == 5, "{:?}", beside.keys());

    // What is kept beside the marker is gone: it is made up for.
    for k in beside.keys() {
        std::fs::remove_file(installed.join(k)).unwrap();
    }
    ovs_core::models::kept::bring_back(m);
    assert_eq!(kept(), beside);

    // All of an update was in its place, but the marker was not written.
    let (env_one, note) = (Tmp::new("ovs-env-"), "ovs-list");
    for (k, v) in files(&env) {
        put(&env_one.path().join(k), &v);
    }
    let d: Value = serde_json::from_slice(&one).unwrap();
    let old_env = paths
        .envs()
        .join(format!("{id}@{}", &d["list"].as_str().unwrap()[..16]));
    cleaner(&site, "21", "two", "acme/big");
    refresh(&s).await.unwrap();
    let done = install(&s, id, json!({"update": true})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(
        std::fs::read_to_string(list.join("adapter.py")).unwrap(),
        "two"
    );
    assert!(!old_env.exists() && m.installed(id));
    std::fs::write(&marker, &one).unwrap();
    for (k, v) in &beside {
        put(&installed.join(k), v);
    }
    for (k, v) in files(env_one.path()) {
        put(&old_env.join(k), &v);
    }
    assert!(!m.installed(id), "a mix is not installed");
    ovs_core::models::kept::bring_back(m);
    assert_eq!(
        std::fs::read_to_string(list.join("adapter.py")).unwrap(),
        "one"
    );
    assert_eq!(
        std::fs::read_to_string(env.join("packages")).unwrap(),
        "one"
    );
    assert!(m.installed(id) && env.join(note).is_file());
    assert_eq!(card(&s, id).await.unwrap()["collection"]["newer"], true);

    // The packages of the old one were half replaced.
    std::fs::remove_file(env.join(note)).unwrap();
    ovs_core::models::kept::bring_back(m);
    assert!(!m.installed(id));

    // What is in the list is not what the marker names, and that is nowhere: it is not kept in the list's way.
    std::fs::write(list.join("adapter.py"), "other").unwrap();
    for k in kept().keys() {
        std::fs::remove_file(installed.join(k)).unwrap();
    }
    cleaner(&site, "22", "three", "acme/big");
    refresh(&s).await.unwrap();
    assert!(!list.exists() && card(&s, id).await.is_some());
}

/// The list changes while a model of it is being installed or updated: the packages of one version never become those
/// of another. What was downloaded is known and stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_comes_during_an_install_does_not_mix_two_versions() {
    let (s, site) = start().await;
    let (id, paths) = ("ovs.cleaner", &s.models.paths);
    cleaner(&site, "20", "one", "acme/big");
    refresh(&s).await.unwrap();
    let t = Tmp::new("ovs-drive-");
    let to = t.path().join("models");
    moved(&paths.home, &to);
    let config = format!(
        "hf/hub/models--acme--big/snapshots/{}/config.json",
        "a".repeat(40)
    );
    let adapter = || {
        let p = paths.registry_recipes().join("cleaner/adapter.py");
        std::fs::read_to_string(p).unwrap_or_default()
    };
    for (body, day, next, here) in [
        (json!({}), "21", "two", ""),
        (json!({"update": true}), "23", "four", "two"),
    ] {
        let (began, begins) = std::sync::mpsc::channel();
        let (go, goes) = std::sync::mpsc::channel::<()>();
        let goes = Mutex::new(goes);
        *s.engine.download.lock().unwrap() = Some(Box::new(move |_, hf| {
            put(
                &hf.join("hub/models--acme--big/snapshots")
                    .join("a".repeat(40))
                    .join("config.json"),
                b"{}",
            );
            let _ = began.send(());
            let _ = goes.lock().unwrap().recv();
        }));
        let list_comes = async {
            tokio::task::spawn_blocking(move || begins.recv())
                .await
                .unwrap()
                .unwrap();
            cleaner(&site, day, next, "acme/big");
            refresh(&s).await.unwrap();
            drop(go);
        };
        let (done, ()) = tokio::join!(install(&s, id, body.clone()), list_comes);
        assert_eq!(done["errorCode"], "ModelListChanged", "{done}");
        let was = body == json!({"update": true});
        assert_eq!((s.models.installed(id), adapter().as_str()), (was, here));
        let known = std::fs::read(paths.home.join("registry/model-files.json")).unwrap();
        let known: Value = serde_json::from_slice(&known).unwrap();
        let of = known.as_object().unwrap().values().next().unwrap();
        assert!(of["files"].get(&config).is_some(), "{known}");
        *s.engine.download.lock().unwrap() = None;
        let done = install(&s, id, body).await;
        assert_eq!(done["state"], "done", "{done}");
        assert!(s.models.installed(id));
        assert_eq!(adapter(), next);
        if !was {
            cleaner(&site, "22", "three", "acme/big");
            refresh(&s).await.unwrap();
        }
    }
}

/// A model an older OVS installed from the list has no files kept beside it: they are, before a drive can go away.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_of_an_older_ovs_gets_its_files_kept() {
    let (s, site) = start().await;
    let plain = json!({"id": "plain", "name": "Plain", "kind": "audio", "license": "MIT", "commercial": true, "vramGb": 1,
        "diskGb": 1, "python": {"packages": ["numpy"]}, "files": [{"repo": "acme/big", "revision": "a".repeat(40)}],
        "inputs": [], "output": "audio"});
    let e = vec![
        ("recipe.json", plain.to_string()),
        ("adapter.py", "one".into()),
    ];
    site.publish("20", &[e], json!({}));
    refresh(&s).await.unwrap();
    let id = s
        .models
        .recipes()
        .into_iter()
        .find(|r| r.name == "Plain")
        .unwrap()
        .id;
    install(&s, &id, json!({})).await;
    let marker = s.models.paths.marker(&id);
    let installed = marker.parent().unwrap().to_path_buf();
    let was = files(&installed);
    assert_eq!(was.len(), 1 + 4, "{:?}", was.keys());
    for k in was.keys().filter(|k| k.contains('@')) {
        std::fs::remove_file(installed.join(k)).unwrap();
    }
    let mut old: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("list").unwrap();
    std::fs::write(&marker, old.to_string()).unwrap();
    assert!(s.models.installed(&id));
    ovs_core::models::kept::bring_back(&s.models);
    assert_eq!(
        files(&installed).keys().collect::<Vec<_>>(),
        was.keys().collect::<Vec<_>>()
    );
    let now: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    assert_eq!(now["list"].as_str().unwrap().len(), 64);
    assert!(s.models.installed(&id));
}

/// The power went between the two renames that put a list in its place: the old one is there again at the next start.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_was_moved_aside_is_put_back_at_the_start() {
    let h = Tmp::new("ovs-home-");
    let reg = h.path().join("registry");
    let id = "0b0e7c1a-1111-4222-8333-444455556666";
    put(
        &reg.join(format!(".old-recipes-{id}/cleaner/recipe.json")),
        b"{}",
    );
    put(
        &reg.join(format!(".old-recipes-{id}/.old-other-{id}/recipe.json")),
        b"[]",
    );
    // The new one was in place already.
    put(&reg.join("newer/x/recipe.json"), b"new");
    put(&reg.join(format!(".old-newer-{id}/x/recipe.json")), b"old");
    put(&reg.join(".old-/y"), b"mine");
    let mut core = crate::model_folder::core_at(h, crate::common::FakeSpawner::new()).await;
    let now = crate::model_move::files(&core.home.path().join("registry"));
    let now: Vec<(&str, &[u8])> = now
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    assert_eq!(
        now,
        [
            (".old-/y", b"mine".as_slice()),
            ("newer/x/recipe.json", b"new"),
            ("recipes/cleaner/recipe.json", b"{}"),
            ("recipes/other/recipe.json", b"[]"),
        ]
    );
    core.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_copy_of_the_list_is_refused() {
    let (s, site) = start().await;
    site.publish("20", &[entry("bad", json!({}))], json!({}));
    let old = site.files.lock().unwrap().clone();
    let gone = json!({"withdrawn": [{"id": "bad", "why": "Broken."}]});
    site.publish("21", &[], gone);
    refresh(&s).await.unwrap();
    *site.files.lock().unwrap() = old;
    assert!(refresh(&s).await.unwrap_err().contains("older"));
    // One that does not say when it was made could be any.
    site.publish("22", &[], json!({"generated": null}));
    assert!(refresh(&s).await.unwrap_err().contains("older"));
    assert!(card(&s, "ovs.bad").await.is_none());
    assert_eq!(collection::seen(&s.models).withdrawn.len(), 1);
}

/// The maintainers' key was lost and the list is signed with a new one, which this OVS does not know: a nuisance only.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_signed_with_a_new_key_only_asks_for_a_newer_ovs() {
    let (s, site) = start().await;
    let both = [entry("cleaner", json!({})), entry("other", json!({}))];
    site.publish("20", &both, json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    // To an OVS that knows only the old key, today's list is another key's.
    let new_key = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
    let list = || s.core.api("GET", "/api/models/store?noHf=1", None);
    assert_eq!(list().await.json()["list"]["needsNewer"], false);
    let old = new_key.verifying_key().to_bytes();
    let e = registry::refresh_with_key(&s.models, URL, &old)
        .await
        .unwrap_err();
    assert!(e.contains("signature"), "{e}");
    assert_eq!(list().await.json()["list"]["needsNewer"], true);
    // What is installed goes on, what was listed can still be installed, and a model of one's own still counts.
    assert!(s.models.installed("ovs.cleaner"));
    assert_eq!(install(&s, "ovs.other", json!({})).await["state"], "done");
    own(&s, "alltracker");
    assert!(s.models.recipe("alltracker").is_some());
    // The new OVS knows the key: it takes the list, though the old key's last one was dated later.
    let seen = s.models.paths.home.join("registry").join("fetched.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&seen).unwrap()).unwrap();
    v["key"] = json!("00".repeat(32));
    v["generated"] = json!("2099-01-01T00:00:00.000Z");
    std::fs::write(&seen, v.to_string()).unwrap();
    refresh(&s).await.unwrap();
    assert_eq!(list().await.json()["list"]["needsNewer"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_entry_for_a_newer_ovs_is_left_out_and_not_even_fetched() {
    let (s, site) = start().await;
    let later = [
        entry("cleaner", json!({})),
        entry("later", json!({"needsOvs": "99.0.0"})),
        entry(
            "other-rules",
            json!({"job": {"id": "clean-sound", "contract": 99}}),
        ),
    ];
    site.publish("20", &later, json!({}));
    refresh(&s).await.unwrap();
    assert!(card(&s, "ovs.cleaner").await.is_some());
    assert!(card(&s, "ovs.later").await.is_none());
    assert!(card(&s, "ovs.other-rules").await.is_none());
    let left = serde_json::to_value(collection::seen(&s.models).left_out).unwrap();
    assert_eq!(
        left,
        json!([{"id": "later", "needsOvs": "99.0.0"}, {"id": "other-rules"}])
    );
    assert_eq!(site.asked(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_names_plain_files_only() {
    let (s, site) = start().await;
    for bad in [
        "../recipe.json",
        "run.exe",
        "adapter.py/..",
        "C:adapter.py",
        "LICENSE.exe",
        "NOTICE/..",
    ] {
        let mut e = entry("cleaner", json!({}));
        e.push((bad, "x".into()));
        site.publish("20", &[e], json!({}));
        let err = refresh(&s).await.unwrap_err();
        assert!(err.contains("bad file"), "{bad}: {err}");
    }
    assert!(!s.models.paths.registry_recipes().exists());
    // The makers' own texts are kept beside the adapter.
    let mut e = entry("cleaner", json!({}));
    e.push(("LICENSE", "MIT License".into()));
    e.push(("NOTICE", "Theirs".into()));
    site.publish("21", &[e], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.cleaner", json!({})).await;
    let kept = s.models.paths.registry_recipes().join("cleaner");
    assert_eq!(
        std::fs::read_to_string(kept.join("LICENSE")).unwrap(),
        "MIT License"
    );
    assert!(kept.join("NOTICE").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_is_fetched_when_a_day_old_and_kept_when_the_site_is_down() {
    let (s, site) = start().await;
    let key = test_key().verifying_key().to_bytes();
    let due = || registry::refresh_when_due_from(&s.models, URL, &key, true);
    let asked = || site.asked.swap(0, Ordering::SeqCst);
    let fetched = s.models.paths.home.join("registry").join("fetched.json");
    let set = |k: &str, at: i64| {
        let mut v: Value =
            serde_json::from_str(&std::fs::read_to_string(&fetched).unwrap()).unwrap();
        v[k] = json!(at);
        std::fs::write(&fetched, v.to_string()).unwrap();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    site.publish("20", &[entry("cleaner", json!({}))], json!({}));
    assert!(!due().await);
    assert_eq!(asked(), 2);
    due().await;
    assert_eq!(asked(), 0, "once a day");
    // A day on, unchanged: its signature says so.
    set("at", now - DAY);
    due().await;
    assert_eq!(asked(), 1);
    // It does not read any more: it comes again, whatever its age.
    std::fs::write(fetched.with_file_name("index.json"), "{").unwrap();
    due().await;
    assert_eq!(asked(), 2);
    // The site is down: the last good list stays, and it is not asked again for an hour.
    site.files.lock().unwrap().clear();
    set("at", now - DAY);
    due().await;
    assert_eq!(asked(), 1);
    assert!(card(&s, "ovs.cleaner").await.is_some());
    due().await;
    assert_eq!(asked(), 0);
    set("failedAt", now - 3600 * 1000);
    due().await;
    assert_eq!(asked(), 1);
    // The PC's clock was years ahead once: that does not hold the list back.
    set("failedAt", 0);
    set("at", now + 900 * DAY);
    due().await;
    assert_eq!(asked(), 1);
    // OVS was updated since: what the version before left out or did not know comes now, not tomorrow.
    site.publish("20", &[entry("cleaner", json!({}))], json!({}));
    set("failedAt", 0);
    due().await;
    asked();
    due().await;
    assert_eq!(asked(), 0);
    let mut old: Value = serde_json::from_slice(&std::fs::read(&fetched).unwrap()).unwrap();
    assert_eq!(
        old.as_object_mut().unwrap().remove("ovs"),
        Some(json!(ovs_core::VERSION))
    );
    std::fs::write(&fetched, old.to_string()).unwrap();
    due().await;
    assert_ne!(asked(), 0);
    due().await;
    assert_eq!(asked(), 0);
}

/// An entry of several parts, which the engine runs by its family: the denoiser in two sizes, `day` in its code.
fn painter(code: &str) -> Vec<(&'static str, String)> {
    let at = |allow: &str| json!({"repo": "acme/painter", "revision": "a".repeat(40), "allow": [allow], "sha256": {allow: "b".repeat(64)}});
    let part = |role: &str, variants: Value| json!({"role": role, "variants": variants});
    let family = json!({"id": "painter", "name": "Painter", "parts": {
        "transformer": part("denoiser", json!([
            {"id": "bf16", "precision": "bf16", "format": "safetensors", "files": at("big.safetensors"), "vramGb": 60, "diskGb": 60},
            {"id": "q4", "precision": "q4", "format": "gguf", "file": "small.gguf", "files": at("small.gguf"), "vramGb": 12, "diskGb": 11}])),
        "vae": part("decoder", json!([
            {"id": "bf16", "precision": "bf16", "format": "safetensors", "files": at("vae.safetensors"), "vramGb": 1, "diskGb": 1}]))},
        "packages": [{"name": "gguf", "licence": "MIT"}]});
    let r = json!({
        "id": "painter", "name": "Painter", "kind": "image", "capabilities": ["text-to-image"], "license": "MIT", "commercial": true,
        "vramGb": 60, "diskGb": 61, "python": {"torch": true, "packages": ["diffusers>=0.43"]}, "family": "painter",
        "files": [{"repo": "acme/painter", "revision": "a".repeat(40), "allow": ["model_index.json"], "sha256": {"model_index.json": "b".repeat(64)}}],
        "inputs": [{"id": "prompt", "type": "text", "label": "Prompt", "required": true}], "output": "image", "needsOvs": "0.1.0",
        "builds": {"cuda": {"state": "tried", "tried": [ran()]}, "cpu": {"state": "does-not-run", "why": "No."}}
    });
    vec![
        ("recipe.json", r.to_string()),
        ("family.json", family.to_string()),
        ("family.py", code.into()),
    ]
}

/// The families of the engine's runs so far, by their folders.
fn ran_by(s: &Setup) -> Vec<PathBuf> {
    let all = s.engine.calls.lock().unwrap();
    all.iter()
        .filter_map(|(_, _, i)| serde_json::from_str::<Value>(i).ok())
        .filter(|v| v["op"] == "run")
        .map(|v| PathBuf::from(v["family"].as_str().unwrap()))
        .collect()
}

async fn paint(s: &Setup, id: &str) -> Value {
    let body = json!({"model": id, "inputs": {"prompt": "a fox"}, "actor": crate::common::human()});
    let r = s.core.api("POST", "/api/generate", Some(body)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    job_done(&s.core, r.json()["id"].as_str().unwrap()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_entry_of_several_parts_installs_in_this_pcs_sizes_and_runs_its_own_code() {
    let (s, site) = start().await;
    site.publish("20", &[painter("# one")], json!({}));
    refresh(&s).await.unwrap();
    // Before anything of it is here its card says the size this card gets, from the list alone.
    assert_eq!(site.paths(), ["/index.json.sig", "/index.json"]);
    let c = card(&s, "ovs.painter").await.unwrap();
    assert_eq!(c["variants"]["transformer"], "q4", "{c}");
    assert_eq!(c["sizeGb"].as_f64(), Some(12.0), "{c}");

    let job = install(&s, "ovs.painter", json!({})).await;
    assert_eq!(job["state"], "done", "{job}");
    let got = &calls(&s, "acme/painter")[0];
    assert!(got.contains("small.gguf") && !got.contains("big.safetensors"));
    assert!(
        calls(&s, "gguf==").len() + calls(&s, "gguf\n").len() > 0,
        "its family's packages"
    );
    assert!(
        !s.models.paths.model_env("ovs.painter").exists(),
        "it runs in the engine"
    );

    let job = paint(&s, "ovs.painter").await;
    assert_eq!(job["state"], "done", "{job}");
    let here = s.models.paths.registry_recipes().join("painter");
    assert_eq!(ran_by(&s), [here]);
}

/// The user's agent made a family of the same name: two models, each run by its own code.
#[tokio::test(flavor = "multi_thread")]
async fn a_family_of_the_list_is_not_the_users_own_of_that_name() {
    let (s, site) = start().await;
    let mine = s.models.paths.home_families().join("painter");
    let recipe = s.models.paths.generated_recipes().join("painter");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::create_dir_all(&recipe).unwrap();
    let own = painter("# mine");
    std::fs::write(mine.join("family.json"), &own[1].1).unwrap();
    std::fs::write(mine.join("family.py"), "# mine").unwrap();
    let mut r: Value = serde_json::from_str(&own[0].1).unwrap();
    for k in ["builds", "needsOvs"] {
        r.as_object_mut().unwrap().remove(k);
    }
    r["name"] = json!("Mine");
    r["source"] = json!("agent");
    std::fs::write(recipe.join("recipe.json"), r.to_string()).unwrap();

    site.publish("20", &[painter("# theirs")], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.painter", json!({})).await;
    paint(&s, "ovs.painter").await;
    let theirs = s.models.paths.registry_recipes().join("painter");
    assert_eq!(ran_by(&s), std::slice::from_ref(&theirs));
    let of = |id: &str| s.models.family_of(&s.models.recipe(id).unwrap()).unwrap();
    assert_eq!((of("painter").dir, of("ovs.painter").dir), (mine, theirs));
    assert_eq!(of("ovs.painter").id, "ovs.painter");
    assert!(!s.models.family_made_by_agent(&of("ovs.painter")));
}

#[tokio::test(flavor = "multi_thread")]
async fn new_code_of_a_family_is_an_update_and_the_old_runs_until_it_is_taken() {
    let (s, site) = start().await;
    site.publish("20", &[painter("# one")], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.painter", json!({})).await;
    site.publish("21", &[painter("# two")], json!({}));
    refresh(&s).await.unwrap();
    assert_eq!(
        card(&s, "ovs.painter").await.unwrap()["collection"]["newer"],
        true
    );
    let code = || {
        let f = s.models.family("ovs.painter").unwrap();
        std::fs::read_to_string(f.dir.join("family.py")).unwrap()
    };
    assert_eq!(code(), "# one");
    let job = install(&s, "ovs.painter", json!({"update": true})).await;
    assert_eq!(job["state"], "done", "{job}");
    assert_eq!(code(), "# two");
}

/// The painter with its own files and its parts' at other places.
fn painter_from(own: &str, parts: &str, revision: &str) -> Vec<(&'static str, String)> {
    let mut of = painter("# moved");
    let at = |text: &str, repo: &str| {
        text.replace("acme/painter", repo)
            .replace(&"a".repeat(40), &revision.repeat(40))
    };
    of[0].1 = at(&of[0].1, own);
    of[1].1 = at(&of[1].1, parts);
    of
}

/// What only the old version used goes after an update, never what the new one's parts are in.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_keeps_what_its_parts_need_and_drops_what_only_the_old_one_had() {
    let (s, site) = start().await;
    let hub = s.models.paths.home.join("models/hf/hub");
    let folder = |repo: &str| hub.join(format!("models--acme--{repo}"));
    let lay = |repo: &str| {
        std::fs::create_dir_all(folder(repo).join("blobs")).unwrap();
        std::fs::write(folder(repo).join("blobs/x"), "weights").unwrap();
    };
    let update = async |at: &str, of: Vec<(&'static str, String)>| {
        site.publish(at, &[of], json!({}));
        refresh(&s).await.unwrap();
        let job = install(&s, "ovs.painter", json!({"update": true})).await;
        assert_eq!(job["state"], "done", "{job}");
    };
    site.publish(
        "20",
        &[painter_from("acme/one", "acme/one", "a")],
        json!({}),
    );
    refresh(&s).await.unwrap();
    install(&s, "ovs.painter", json!({})).await;
    lay("one");
    lay("two");
    lay("three");
    update("21", painter_from("acme/two", "acme/one", "a")).await;
    assert!(folder("one").join("blobs/x").is_file(), "its parts");
    update("22", painter_from("acme/two", "acme/three", "a")).await;
    assert!(!folder("one").exists(), "nobody's any more");
    assert!(folder("two").join("blobs/x").is_file());
    assert!(folder("three").join("blobs/x").is_file());
}

/// A size of the version before counts as here only when its files are those of the new version.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_claims_no_size_it_did_not_fetch() {
    let (s, site) = start().await;
    site.publish(
        "20",
        &[painter_from("acme/one", "acme/one", "a")],
        json!({}),
    );
    refresh(&s).await.unwrap();
    install(&s, "ovs.painter", json!({})).await;
    let marker = s.models.paths.marker("ovs.painter");
    let read = || -> Value { serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap() };
    let mut both = read();
    assert_eq!(both["variants"]["transformer"], json!(["q4"]));
    both["variants"]["transformer"] = json!(["bf16", "q4"]);
    std::fs::write(&marker, both.to_string()).unwrap();
    let mut code = painter_from("acme/one", "acme/one", "a");
    code[2].1 = "# only the code".into();
    site.publish("21", &[code], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.painter", json!({"update": true})).await;
    assert_eq!(read()["variants"]["transformer"], json!(["bf16", "q4"]));
    site.publish(
        "22",
        &[painter_from("acme/one", "acme/one", "c")],
        json!({}),
    );
    refresh(&s).await.unwrap();
    install(&s, "ovs.painter", json!({"update": true})).await;
    assert_eq!(read()["variants"]["transformer"], json!(["q4"]));
}

/// 0.2.1 wrote down which folders it fetched, not each file: the same commits are the same files.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_of_the_code_asks_for_no_room_for_weights_that_are_here() {
    let (s, site) = start().await;
    site.publish("20", &[painter("# one")], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.painter", json!({})).await;
    let marker = s.models.paths.marker("ovs.painter");
    let mut old: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    old["files"] =
        json!([{"repo": "acme/painter", "revision": "a".repeat(40), "allow": ["transformer/*"]}]);
    std::fs::write(&marker, old.to_string()).unwrap();
    site.publish("21", &[painter("# two")], json!({}));
    refresh(&s).await.unwrap();
    s.models.set_system_for_tests(Some(system(24.0, 64.0, 1.0)));
    let job = install(&s, "ovs.painter", json!({"update": true})).await;
    assert_eq!(job["state"], "done", "{job}");
}

/// A family without its files, or one that is another's, is no entry this OVS can run.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_whose_family_is_not_whole_is_left_out() {
    let (s, site) = start().await;
    let whole = painter("# one");
    let without = |name: &str| {
        whole
            .iter()
            .filter(|f| f.0 != name)
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut other = whole.clone();
    other[0].1 = other[0]
        .1
        .replace("\"family\":\"painter\"", "\"family\":\"z-image\"");
    for bad in [without("family.json"), without("family.py"), other] {
        site.publish("20", &[bad, entry("cleaner", json!({}))], json!({}));
        refresh(&s).await.unwrap();
        assert!(card(&s, "ovs.painter").await.is_none());
        assert!(card(&s, "ovs.cleaner").await.is_some());
        let _ = std::fs::remove_dir_all(s.models.paths.home.join("registry"));
    }
}

/// The painter as Z-Image Turbo, which OVS brought itself up to 0.2.1.
fn z_image() -> Vec<(&'static str, String)> {
    let named = |t: String| t.replace("\"painter\"", "\"z-image-turbo\"");
    let of = painter("# theirs");
    of.into_iter().map(|(n, t)| (n, named(t))).collect()
}

/// It has the id it had: what people made with it, their notes and their add-ons name that one.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_ovs_brought_itself_keeps_its_id_in_the_list() {
    let (s, site) = start().await;
    site.publish("20", &[z_image()], json!({}));
    refresh(&s).await.unwrap();
    assert!(card(&s, "ovs.z-image-turbo").await.is_none());
    install(&s, "z-image-turbo", json!({})).await;
    paint(&s, "z-image-turbo").await;
    let here = s.models.paths.registry_recipes().join("z-image-turbo");
    assert_eq!(ran_by(&s), [here]);
    assert_eq!(
        s.models.family("z-image-turbo").unwrap().id,
        "z-image-turbo"
    );
}

/// Somebody had it from OVS itself: its code comes with the list, and what they downloaded stays theirs.
#[tokio::test(flavor = "multi_thread")]
async fn who_had_it_from_ovs_goes_on_with_the_lists() {
    let (s, site) = start().await;
    site.publish("20", &[z_image()], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "z-image-turbo", json!({})).await;
    // As 0.2.1 left it: a marker that names no list, and the list that was fetched this morning.
    let marker = s.models.paths.marker("z-image-turbo");
    let mut old: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    for k in ["list", "build", "version"] {
        old.as_object_mut().unwrap().remove(k);
    }
    std::fs::write(&marker, old.to_string()).unwrap();
    let installed = marker.parent().unwrap();
    for k in files(installed).keys().filter(|k| k.contains('@')) {
        std::fs::remove_file(installed.join(k)).unwrap();
    }
    let list = s.models.paths.registry_recipes();
    let _ = std::fs::remove_dir_all(list.join("z-image-turbo"));
    assert!(!s.models.installed("z-image-turbo"));
    let before = s.engine.calls.lock().unwrap().len();

    let key = test_key().verifying_key().to_bytes();
    let due = || registry::refresh_when_due_from(&s.models, URL, &key, true);
    due().await;
    assert!(
        !s.models.installed("z-image-turbo"),
        "the list came just now"
    );
    let fetched = s.models.paths.home.join("registry").join("fetched.json");
    let mut seen: Value =
        serde_json::from_str(&std::fs::read_to_string(&fetched).unwrap()).unwrap();
    let at = seen["at"].as_i64().unwrap();
    seen["at"] = json!(at - 2 * 3600 * 1000);
    // The PC was offline a moment ago: that waits minutes here, not the hour of a list that only gets old.
    seen["failedAt"] = json!(at - 60 * 1000);
    std::fs::write(&fetched, seen.to_string()).unwrap();
    due().await;
    assert!(!s.models.installed("z-image-turbo"), "asked a minute ago");
    seen["failedAt"] = json!(at - 6 * 60 * 1000);
    std::fs::write(&fetched, seen.to_string()).unwrap();
    due().await;
    assert!(s.models.installed("z-image-turbo"));
    let now: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    assert_eq!(now["list"].as_str().map(str::len), Some(64), "{now}");
    assert_eq!(s.engine.calls.lock().unwrap().len(), before, "nothing else");
    paint(&s, "z-image-turbo").await;
    assert_eq!(ran_by(&s), [list.join("z-image-turbo")]);
}

/// The Jobs tab says what is being made: the words, whatever the model calls that input, or the model's name alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_is_named_by_the_words_given_whatever_their_input_is_called() {
    let (s, site) = start().await;
    let inputs = json!([{"id": "voice", "type": "choice", "label": "Voice", "options": ["low"]},
        {"id": "text", "type": "text", "label": "Text"}]);
    site.publish("20", &[speaker(json!({"inputs": inputs}))], json!({}));
    refresh(&s).await.unwrap();
    install(&s, "ovs.speaker", json!({})).await;
    let label = async |inputs: Value| {
        let body =
            json!({"model": "ovs.speaker", "inputs": inputs, "actor": crate::common::human()});
        let r = s.core.api("POST", "/api/generate", Some(body)).await;
        r.json()["label"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(
        label(json!({"voice": "low", "text": "Good evening."})).await,
        "speaker of the collection: Good evening."
    );
    assert_eq!(
        label(json!({"voice": "low"})).await,
        "speaker of the collection"
    );
}

/// Projects may be made with it before anybody looks at the library: OVS asks for its code when it starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_asks_for_the_code_of_a_model_ovs_brought_itself() {
    let starts = async |had: bool| {
        let site = Arc::new(Site::default());
        let home = crate::common::Tmp::new("ovs-home-");
        let models = Arc::new(crate::common::models(
            home.path().join("recipes"),
            "engine".into(),
            home.path().to_path_buf(),
            Arc::new(crate::models::FakeEngine::default()),
            site.clone(),
            None,
        ));
        if had {
            let marker = models.paths.marker("z-image-turbo");
            std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
            let files = [json!({"repo": "acme/z", "allow": ["a"]})];
            let was = json!({"id": "z-image-turbo", "packages": [], "files": files, "at": 1});
            std::fs::write(marker, was.to_string()).unwrap();
        }
        let _core = crate::common::Core::boot_with(crate::common::Boot {
            home: Some(home),
            models: Some(models),
            ..Default::default()
        })
        .await;
        for _ in 0..40 {
            if site.asked.load(Ordering::SeqCst) > 0 {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        false
    };
    assert!(starts(true).await);
    assert!(!starts(false).await, "nobody asked for a list");
}
