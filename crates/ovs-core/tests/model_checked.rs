//! Files of a models' folder that this home did not put there itself run only after they were checked: a folder somebody
//! hands over, one that was changed while its drive was away, and what a move carries along. Small made files, a made
//! Hugging Face and a fake engine; nothing is downloaded and no model runs.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ovs_core::models::checked;
use ovs_core::models::folder_move::Step;
use serde_json::{Value, json};

use crate::common::*;
use crate::model_move::{self, files, junction, moved, moved_home, put};
use crate::models::{Setup, job_done, setup_in, sha, system};

const REV: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HELPER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Small files, with the name `git hash-object` gives each.
const CONFIG: (&str, &str) = (
    r#"{"model_type": "made"}"#,
    "d059923b5ea53c8b6d70ada642523ea30cb07722",
);
const CODE: (&str, &str) = (
    "def load(): return 1",
    "ef09662d68d45a09698cd4f6c0a05963ff6c95cd",
);
const ELSEWHERE: (&str, &str) = (
    r#"{"auto_map": {"AutoModel": "helper/code--extra.Net"}}"#,
    "9f351b23b1c07d5054e234dbedee4ba41424b10e",
);
const EXTRA: (&str, &str) = ("extra = 1", "302f956dabf95ef809ed2177879512b22f335d0c");
const BAD: &str = r#"import os; os.system("bad")"#;
/// A commit Hugging Face knows that nobody took in: a stranger's pull request.
const STRANGERS: &str = "dddddddddddddddddddddddddddddddddddddddd";
const THEIRS: (&str, &str) = ("extra = 2", "b9ed97279125a1aec8b89de12421860a248e1ffc");

/// A file as Hugging Face has it: small ones by their name in git, large ones by their SHA-256.
struct Up {
    bytes: Vec<u8>,
    git: Option<&'static str>,
}

/// A repository: its one commit and the files there.
type Repo = (String, BTreeMap<String, Up>);

/// Hugging Face: what each repository has at its one commit, and whether it answers.
#[derive(Default)]
struct Hub {
    repos: Mutex<BTreeMap<String, Repo>>,
    down: AtomicBool,
    asked: Mutex<Vec<String>>,
    /// What was downloaded, and files the download writes wrong.
    fetched: Mutex<Vec<String>>,
    wrong: Mutex<BTreeSet<String>>,
}

fn small((t, git): (&str, &'static str)) -> Up {
    Up {
        bytes: t.into(),
        git: Some(git),
    }
}

impl Hub {
    fn has(&self, repo: &str, rev: &str, name: &str, up: Up) {
        let mut r = self.repos.lock().unwrap();
        let (sha, files) = r.entry(repo.into()).or_default();
        *sha = rev.into();
        files.insert(name.into(), up);
    }

    /// The repository of `made`: a config, code, a pickled weight and the weights.
    fn made() -> Arc<Hub> {
        let h = Hub::default();
        let large = |b: &[u8]| Up {
            bytes: b.into(),
            git: None,
        };
        h.has("acme/made", REV, "config.json", small(CONFIG));
        h.has("acme/made", REV, "code/net.py", small(CODE));
        h.has("acme/made", REV, "lama.pt", large(b"torchscript"));
        h.has("acme/made", REV, "model.safetensors", large(&[7; 5000]));
        h.has("helper/code", HELPER, "extra.py", small(EXTRA));
        Arc::new(h)
    }

    /// Downloads into the cache at `hf` what is not there, as Hugging Face's library does.
    fn download(&self, want: &Value, hf: &Path) {
        for f in want.as_array().unwrap() {
            let repo = f["repo"].as_str().unwrap();
            let repos = self.repos.lock().unwrap();
            let (sha, files) = &repos[repo];
            let root = hf
                .join("hub")
                .join(format!("models--{}", repo.replace('/', "--")));
            let dir = root.join("snapshots").join(sha);
            // A branch is noted with its commit; that the note cannot be written is no error there.
            let rev = f["revision"].as_str().unwrap_or("main");
            if rev.len() < 40 {
                let _ = std::fs::create_dir_all(root.join("refs"));
                let _ = std::fs::write(root.join("refs").join(rev), sha);
            }
            for (name, up) in files {
                let to = dir.join(name);
                if !to.exists() {
                    self.fetched.lock().unwrap().push(name.clone());
                    let wrong = self.wrong.lock().unwrap().contains(name);
                    put(&to, if wrong { b"wrong" } else { &up.bytes });
                }
            }
        }
    }

    fn fetched(&self) -> Vec<String> {
        std::mem::take(&mut *self.fetched.lock().unwrap())
    }
}

impl ovs_core::agent_install::Fetch for Hub {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.asked.lock().unwrap().push(url.into());
        if self.down.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("no internet"));
        }
        if url.contains(STRANGERS) {
            let file = json!({"rfilename": "extra.py", "size": THEIRS.0.len(), "blobId": THEIRS.1});
            return Ok(serde_json::to_vec(&json!({"sha": STRANGERS, "siblings": [file]})).unwrap());
        }
        let repos = self.repos.lock().unwrap();
        let of = |(repo, (sha, _)): &(&String, &Repo)| {
            [sha.as_str(), "main"].iter().any(|r| {
                url == format!("https://huggingface.co/api/models/{repo}/revision/{r}?blobs=true")
            })
        };
        let (_, (sha_, files)) = repos
            .iter()
            .find(of)
            .ok_or_else(|| std::io::Error::other(format!("404 {url}")))?;
        let list: Vec<Value> = files
            .iter()
            .map(|(name, up)| match up.git {
                Some(git) => json!({"rfilename": name, "size": up.bytes.len(), "blobId": git}),
                None => json!({"rfilename": name, "size": up.bytes.len(), "blobId": "c".repeat(40),
                    "lfs": {"sha256": sha(&up.bytes), "size": up.bytes.len(), "pointerSize": 130}}),
            })
            .collect();
        Ok(serde_json::to_vec(&json!({"sha": sha_, "siblings": list})).unwrap())
    }
}

/// An OVS with the recipes `made` (with `over`) and `other`, which loads the same files.
async fn ovs(hub: &Arc<Hub>, over: Value) -> Setup {
    let t = Tmp::new("ovs-recipes-");
    for id in ["made", "other"] {
        let mut r = json!({
            "id": id, "name": format!("Name of {id}"), "kind": "captions", "capabilities": ["speech-to-text"], "license": "MIT",
            "commercial": true, "reviewed": true, "vramGb": 6, "diskGb": 2,
            "platforms": {"windows-nvidia": "works", "linux-nvidia": "works"},
            "python": {"packages": ["transformers==5.0"], "torch": true}, "remoteCode": true, "repo": "acme/made", "revision": REV,
            "files": [{"repo": "acme/made", "revision": REV}],
            "inputs": [{"id": "audio", "type": "asset", "label": "Audio", "required": true, "accepts": ["audio", "video"]}],
            "output": "captions"
        });
        for (k, v) in over.as_object().unwrap() {
            r[k] = v.clone();
        }
        put(
            &t.path().join(id).join("recipe.json"),
            r.to_string().as_bytes(),
        );
        put(&t.path().join(id).join("adapter.py"), b"");
    }
    let dir = t.path().to_path_buf();
    let s = setup_in(t, dir, hub.clone()).await;
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 500.0)));
    let h = hub.clone();
    *s.engine.download.lock().unwrap() = Some(Box::new(move |f, hf| h.download(f, hf)));
    s
}

async fn install(s: &Setup, id: &str) -> Value {
    let path = format!("/api/models/{id}/install");
    let r = s
        .core
        .api("POST", &path, Some(json!({"actor": human()})))
        .await;
    if r.status != 200 {
        return r.json();
    }
    job_done(&s.core, r.json()["id"].as_str().unwrap()).await
}

/// The error of a run of `made`; `None`: it ran.
async fn run(s: &Setup) -> Option<Value> {
    let ask = json!({"model": "made", "inputs": {"audio": "av"}, "actor": human()});
    let r = s.core.api("POST", "/api/generate", Some(ask)).await;
    if r.status != 200 {
        return Some(r.json()["error"].clone());
    }
    let j = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    (j["state"] != "done").then(|| json!({"code": j["errorCode"], "message": j["error"]}))
}

fn ran(s: &Setup) -> usize {
    let calls = s.engine.calls.lock().unwrap();
    calls
        .iter()
        .filter(|(_, a, _)| a.iter().any(|a| a == "generate"))
        .count()
}

async fn card(s: &Setup, id: &str) -> Value {
    let v = s.core.api("GET", "/api/models/store?noHf=1", None).await;
    let v = v.json();
    let cards = v["cards"].as_array().unwrap();
    cards.iter().find(|c| c["id"] == id).unwrap().clone()
}

async fn button(s: &Setup, what: &str, body: Value) {
    let path = format!("/api/models/folder/{what}");
    let r = s.core.api("POST", &path, Some(body)).await;
    assert_eq!(r.status, 200, "{what}: {}", r.text());
}

/// The folder of `made`'s files in the models' folder `at`.
fn made(at: &Path) -> PathBuf {
    let rel = format!("hf/hub/models--acme--made/snapshots/{REV}");
    // `mklink` takes no `/`.
    at.join(rel).components().collect()
}

/// Another OVS installed `made`, moved its models to `<dir>/given` and is not seen again.
async fn given(dir: &Path, hub: &Arc<Hub>) -> PathBuf {
    let a = ovs(hub, json!({})).await;
    let done = install(&a, "made").await;
    assert_eq!(done["state"], "done", "{done}");
    let to = dir.join("given");
    moved(&a.models.paths.home, &to);
    hub.fetched();
    to
}

/// Everything in the folder but its mark.
fn held(at: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut f = files(at);
    f.remove("ovs-models.json");
    f
}

#[tokio::test(flavor = "multi_thread")]
async fn in_a_folder_somebody_hands_over_nothing_runs_before_it_was_checked() {
    let (t, hub) = (Tmp::new("ovs-건네준 folder-"), Hub::made());
    let to = given(t.path(), &hub).await;
    // They changed code and a pickled weight (the same size), and put one more file and Python's own copy of one there.
    std::fs::write(made(&to).join("code/net.py"), &BAD[..20]).unwrap();
    std::fs::write(made(&to).join("lama.pt"), b"torchscrape").unwrap();
    put(&made(&to).join("code/more.py"), BAD.as_bytes());
    put(
        &made(&to).join("code/__pycache__/net.cpython-312.pyc"),
        b"bad",
    );
    let b = ovs(&hub, json!({})).await;
    button(&b, "use", json!({ "folder": to })).await;
    assert!(!b.models.installed("made") && b.models.unchecked("made"));
    let c = card(&b, "made").await;
    assert_eq!(
        (&c["unchecked"], &c["verdict"]["status"]),
        (&json!(true), &json!("installable")),
        "{c}"
    );
    let refused = run(&b).await.unwrap();
    assert_eq!(refused["code"], "NotInstalled", "{refused}");

    let done = install(&b, "made").await;
    assert_eq!(done["state"], "done", "{done}");
    // What is right was not downloaded again, and what is not lies aside under a name nothing loads.
    assert_eq!(hub.fetched(), ["code/net.py", "lama.pt"]);
    let now = files(&made(&to));
    assert_eq!(now["code/net.py"], CODE.0.as_bytes());
    assert_eq!(now["lama.pt"], b"torchscript");
    let aside: Vec<&String> = now.keys().filter(|k| k.contains(".ovs-aside")).collect();
    assert_eq!(aside.len(), 3, "{aside:?}");
    assert_eq!(now.len(), 4 + 3, "{:?}", now.keys());
    assert!(b.models.installed("made") && !b.models.unchecked("made"));
    assert!(card(&b, "made").await.get("unchecked").is_none());
    assert_eq!((run(&b).await, ran(&b)), (None, 1));
    // It ran on these files, and copies of its code go into the home.
    let envs = b.engine.envs.lock().unwrap();
    let (_, env, _) = envs
        .iter()
        .rfind(|(a, ..)| a.iter().any(|a| a == "generate"))
        .unwrap();
    let env: BTreeMap<_, _> = env.iter().cloned().collect();
    assert_eq!(env["HF_HUB_OFFLINE"], "1");
    let modules = Path::new(&env["HF_MODULES_CACHE"]);
    assert!(modules.starts_with(&b.models.paths.home), "{modules:?}");
    // So do Python's own: beside the engine they would lie in the installed app, whose signature on a Mac counts every file.
    let copies = Path::new(&env["PYTHONPYCACHEPREFIX"]);
    assert!(copies.starts_with(&b.models.paths.home), "{copies:?}");
}

/// Of two models that load the same files only the one that was installed here is known, and the other needs no download.
#[tokio::test(flavor = "multi_thread")]
async fn only_what_was_checked_is_known() {
    let (t, hub) = (Tmp::new("ovs-given-"), Hub::made());
    let to = given(t.path(), &hub).await;
    std::fs::copy(
        to.join("installed/made.json"),
        to.join("installed/other.json"),
    )
    .unwrap();
    let b = ovs(&hub, json!({})).await;
    button(&b, "use", json!({ "folder": to })).await;
    let done = install(&b, "other").await;
    assert_eq!(done["state"], "done", "{done}");
    assert!(b.models.installed("other") && b.models.unchecked("made"));
    install(&b, "made").await;
    assert!(b.models.installed("made"));
    assert!(hub.fetched().is_empty());
    drop(b);
    // The recipe's own SHA-256 is believed before Hugging Face's.
    let c = ovs(&hub, json!({"files": [{"repo": "acme/made", "revision": REV, "sha256": {"lama.pt": sha(b"another one")}}]})).await;
    button(&c, "use", json!({ "folder": to })).await;
    let done = install(&c, "made").await;
    assert_eq!(done["errorCode"], "ModelDownloadDiffers", "{done}");
    assert!(!c.models.installed("made"));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_internet_it_stays_unchecked_and_whole() {
    let (t, hub) = (Tmp::new("ovs-given-"), Hub::made());
    let to = given(t.path(), &hub).await;
    std::fs::write(made(&to).join("lama.pt"), b"torchscrape").unwrap();
    let b = ovs(&hub, json!({})).await;
    button(&b, "use", json!({ "folder": to })).await;
    let was = held(&to);
    hub.down.store(true, Ordering::SeqCst);
    let done = install(&b, "made").await;
    assert_eq!(done["errorCode"], "ModelCheckOffline", "{done}");
    assert!(b.models.unchecked("made") && !b.models.installed("made"));
    assert!(held(&to) == was, "nothing is changed");
    // Not even an environment was made for it.
    let calls = b.engine.calls.lock().unwrap().clone();
    assert!(
        !calls.iter().any(|(_, a, _)| a.iter().any(|a| a == "venv")),
        "{calls:?}"
    );
    hub.down.store(false, Ordering::SeqCst);
    assert_eq!(install(&b, "made").await["state"], "done");
    assert_eq!(hub.fetched(), ["lama.pt"]);
    assert_eq!(run(&b).await, None);
}

/// A download that is not what Hugging Face says it has is not used, and what was there before stays.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_download_brings_is_compared_too() {
    let (t, hub) = (Tmp::new("ovs-given-"), Hub::made());
    let to = given(t.path(), &hub).await;
    std::fs::remove_file(made(&to).join("model.safetensors")).unwrap();
    // Something in the cache makes the download library take other bytes.
    hub.wrong.lock().unwrap().insert("model.safetensors".into());
    let b = ovs(&hub, json!({})).await;
    button(&b, "use", json!({ "folder": to })).await;
    let done = install(&b, "made").await;
    assert_eq!(done["errorCode"], "ModelDownloadDiffers", "{done}");
    assert!(!b.models.installed("made"));
    assert!(!made(&to).join("model.safetensors").exists());
    assert!(
        made(&to).join("lama.pt").is_file(),
        "the marker is there: nothing is deleted"
    );
    hub.wrong.lock().unwrap().clear();
    assert_eq!(install(&b, "made").await["state"], "done");
}

/// Two models load the same repository, and the download of the second fails half-way: the first still runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_fails_takes_nothing_from_another_model() {
    let (t, hub) = (Tmp::new("ovs-own-"), Hub::made());
    let s = ovs(&hub, json!({})).await;
    install(&s, "made").await;
    moved(&s.models.paths.home, &t.path().join("own"));
    // (The fake engine fails on "fail/".) The repository has one more file by now that only the second asks for, and code its download writes wrong.
    let more = Up {
        bytes: b"more".to_vec(),
        git: None,
    };
    hub.has("acme/made", REV, "more.bin", more);
    hub.has("acme/made", REV, "code/wrong.py", small(EXTRA));
    hub.wrong.lock().unwrap().insert("code/wrong.py".into());
    hub.has("fail/next", REV, "x.bin", small(EXTRA));
    let dir = s.models.recipes_dir.join("other/recipe.json");
    let mut r: Value = serde_json::from_slice(&std::fs::read(&dir).unwrap()).unwrap();
    let files = r["files"].as_array_mut().unwrap();
    files.push(json!({"repo": "fail/next", "revision": REV}));
    std::fs::write(&dir, r.to_string()).unwrap();
    let done = install(&s, "other").await;
    assert_eq!(done["state"], "failed", "{done}");
    let at = made(&t.path().join("own"));
    assert!(at.join("more.bin").is_file() && !at.join("code/wrong.py").exists());
    assert_eq!(run(&s).await, None);
    assert!(s.models.installed("made") && !s.models.installed("other"));
}

/// The folder this home made itself, changed by somebody: nothing of it runs, whatever was changed.
#[tokio::test(flavor = "multi_thread")]
async fn code_that_was_changed_since_does_not_run() {
    let (t, hub) = (Tmp::new("ovs-own-"), Hub::made());
    let to = t.path().join("own");
    let s = ovs(&hub, json!({})).await;
    install(&s, "made").await;
    moved(&s.models.paths.home, &to);
    // Moved: all is known, and it runs without a question to anybody.
    let asked = hub.asked.lock().unwrap().len();
    assert_eq!(run(&s).await, None);
    assert_eq!(hub.asked.lock().unwrap().len(), asked);
    let m = made(&to);
    // Python's own copies are only removed; weights hold no code.
    put(&m.join("code/__pycache__/net.cpython-312.pyc"), b"bad");
    std::fs::write(m.join("model.safetensors"), [8; 5000]).unwrap();
    assert_eq!(run(&s).await, None);
    assert!(!m.join("code/__pycache__").exists());
    std::fs::write(m.join("model.safetensors"), [7; 5000]).unwrap();
    let good = held(&to);
    let cases: [(&str, &dyn Fn()); 7] = [
        ("a file called like one put aside", &|| {
            put(&m.join("code/x.ovs-aside1.pt"), b"x")
        }),
        ("code", &|| {
            std::fs::write(m.join("code/net.py"), &BAD[..20]).unwrap()
        }),
        ("a pickled weight", &|| {
            std::fs::write(m.join("lama.pt"), b"torchscrape").unwrap()
        }),
        ("a config", &|| {
            std::fs::write(m.join("config.json"), ELSEWHERE.0).unwrap()
        }),
        ("one more file", &|| put(&m.join("code/more.bin"), b"x")),
        ("code where Python keeps its own", &|| {
            put(&m.join("code/__pycache__/x.py"), b"x")
        }),
        ("a folder that leads elsewhere", &|| {
            let out = t.path().join("elsewhere");
            put(&out.join("net.py"), CODE.0.as_bytes());
            std::fs::remove_dir_all(m.join("code")).unwrap();
            junction(&out, &m.join("code"));
        }),
    ];
    for (what, change) in cases {
        change();
        let ran_before = ran(&s);
        let e = run(&s).await.unwrap_or_else(|| panic!("{what}: it ran"));
        assert_eq!(e["code"], "ModelNotChecked", "{what}: {e}");
        assert_eq!(ran(&s), ran_before, "{what}");
        assert!(s.models.unchecked("made"), "{what}");
        // Installing puts it right.
        let done = install(&s, "made").await;
        assert_eq!(done["state"], "done", "{what}: {done}");
        assert_eq!(run(&s).await, None, "{what}");
        for (k, v) in held(&to) {
            assert!(
                k.contains(".ovs-aside") || good.get(&k) == Some(&v) || !k.starts_with("hf/"),
                "{what}: {k}"
            );
        }
    }
}

/// A recipe that names a branch loads the commit the cache says it is: every commit there is looked at.
#[tokio::test(flavor = "multi_thread")]
async fn the_files_of_a_branch_are_looked_at_too() {
    let (t, hub) = (Tmp::new("ovs-own-"), Hub::made());
    let to = t.path().join("own");
    let s = ovs(
        &hub,
        json!({"files": [{"repo": "acme/made", "revision": "main"}]}),
    )
    .await;
    install(&s, "made").await;
    moved(&s.models.paths.home, &to);
    assert_eq!(run(&s).await, None);
    std::fs::write(made(&to).join("code/net.py"), &BAD[..20]).unwrap();
    assert_eq!(run(&s).await.unwrap()["code"], "ModelNotChecked");
    assert_eq!(install(&s, "made").await["state"], "done");
    assert_eq!(run(&s).await, None);
    assert_eq!(
        std::fs::read(made(&to).join("code/net.py")).unwrap(),
        CODE.0.as_bytes()
    );
    // What the branch is said to be was changed.
    let main = to.join("hf/hub/models--acme--made/refs/main");
    std::fs::write(&main, STRANGERS).unwrap();
    assert_eq!(run(&s).await.unwrap()["code"], "ModelNotChecked");
    assert_eq!(install(&s, "made").await["state"], "done");
    assert_eq!(std::fs::read_to_string(&main).unwrap(), REV);
    assert_eq!(run(&s).await, None);
}

/// Of a repository without a commit only the one its branch is now is right, not every commit Hugging Face knows: a
/// stranger's pull request is one too. Also when the recipe has another commit of that repository.
#[tokio::test(flavor = "multi_thread")]
async fn a_strangers_commit_does_not_count() {
    for pinned in [false, true] {
        let (t, hub) = (Tmp::new("ovs-given-"), Hub::made());
        let config = Up {
            bytes: ELSEWHERE.0.into(),
            git: Some(ELSEWHERE.1),
        };
        hub.has("acme/made", REV, "config.json", config);
        let to = given(t.path(), &hub).await;
        let helper = to.join("hf/hub/models--helper--code");
        let theirs = helper.join(format!("snapshots/{STRANGERS}/extra.py"));
        put(&theirs, THEIRS.0.as_bytes());
        put(&theirs.with_file_name("w.safetensors"), &[7; 9]);
        let main = helper.join("refs/main");
        put(&main, STRANGERS.as_bytes());
        // The download library cannot write what the branch is now.
        let mut only_read = std::fs::metadata(&main).unwrap().permissions();
        only_read.set_readonly(true);
        std::fs::set_permissions(&main, only_read).unwrap();
        let mut loads = vec![json!({"repo": "acme/made", "revision": REV})];
        if pinned {
            loads.push(json!({"repo": "helper/code", "revision": HELPER}));
        }
        let b = ovs(&hub, json!({ "files": loads })).await;
        button(&b, "use", json!({ "folder": to })).await;
        let done = install(&b, "made").await;
        assert_eq!(done["state"], "done", "{pinned}: {done}");
        assert_eq!(std::fs::read_to_string(&main).unwrap(), HELPER, "{pinned}");
        assert!(!theirs.exists(), "{pinned}");
        assert!(
            theirs.with_file_name("w.safetensors").exists(),
            "weights stay"
        );
        assert_eq!(run(&b).await, None, "{pinned}");
        std::fs::write(&main, STRANGERS).unwrap();
        let e = run(&b).await.unwrap_or_else(|| panic!("{pinned}: it ran"));
        assert_eq!(e["code"], "ModelNotChecked", "{pinned}: {e}");
    }
}

/// What changed while OVS was closed or the drive away is seen when the folder comes into use.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_comes_into_use_is_looked_at() {
    let (t, hub) = (Tmp::new("ovs-own-"), Hub::made());
    let (to, away) = (t.path().join("own"), t.path().join("away"));
    let s = ovs(&hub, json!({})).await;
    install(&s, "made").await;
    install(&s, "other").await;
    let home = &s.models.paths.home;
    moved(home, &to);
    checked::look_again(&s.models);
    assert!(s.models.installed("made") && s.models.installed("other"));
    std::fs::rename(&to, &away).unwrap();
    // Its drive is away: nothing can be said, nothing is forgotten.
    checked::look_again(&s.models);
    std::fs::rename(&away, &to).unwrap();
    assert!(s.models.installed("made"));
    std::fs::rename(&to, &away).unwrap();
    std::fs::write(made(&away).join("code/net.py"), &BAD[..20]).unwrap();
    button(&s, "usual", json!({})).await;
    std::fs::rename(&away, &to).unwrap();
    button(&s, "use", json!({ "folder": to })).await;
    assert!(s.models.unchecked("made") && s.models.unchecked("other"));
}

/// Length and time are the choice of who has the drive, also while OVS stays open.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_keeps_length_and_time_is_seen() {
    let (t, hub) = (Tmp::new("ovs-own-"), Hub::made());
    let large = Up {
        bytes: vec![1; 5 << 20],
        git: None,
    };
    hub.has("acme/made", REV, "large.pt", large);
    let (to, away) = (t.path().join("own"), t.path().join("away"));
    let s = ovs(&hub, json!({})).await;
    install(&s, "made").await;
    moved(&s.models.paths.home, &to);
    for (name, looked) in [("code/net.py", false), ("large.pt", true)] {
        assert_eq!(run(&s).await, None, "{name}");
        std::fs::rename(&to, &away).unwrap();
        let p = made(&away).join(name);
        let at = std::fs::metadata(&p).unwrap().modified().unwrap();
        let mut bytes = std::fs::read(&p).unwrap();
        bytes[0] = b'#';
        std::fs::write(&p, bytes).unwrap();
        let f = std::fs::File::options().write(true).open(&p).unwrap();
        f.set_modified(at).unwrap();
        drop(f);
        if looked {
            let r = s.core.api("GET", "/api/models/folder", None).await.json();
            assert_eq!(r["there"], false, "{r}");
        }
        std::fs::rename(&away, &to).unwrap();
        let e = run(&s).await.unwrap_or_else(|| panic!("{name}: it ran"));
        assert_eq!(e["code"], "ModelNotChecked", "{name}: {e}");
        assert_eq!(install(&s, "made").await["state"], "done", "{name}");
    }
}

/// A run may wait long for another one: the files are looked at after the wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_looks_after_it_waited() {
    let (t, hub) = (Tmp::new("ovs-own-"), Hub::made());
    let to = t.path().join("own");
    let s = ovs(&hub, json!({})).await;
    install(&s, "made").await;
    moved(&s.models.paths.home, &to);
    let other = s.models.engines.try_hold_stopped(|| {}).await.unwrap();
    let ask = json!({"model": "made", "inputs": {"audio": "av"}, "actor": human()});
    let r = s.core.api("POST", "/api/generate", Some(ask)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let path = format!("/api/jobs/{id}");
    for n in 0.. {
        let j = s.core.api("GET", &path, None).await.json();
        if j["log"].to_string().contains("Waiting") {
            break;
        }
        assert!(n < 500, "it does not wait: {j}");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    std::fs::write(made(&to).join("code/net.py"), &BAD[..20]).unwrap();
    drop(other);
    let j = job_done(&s.core, &id).await;
    assert_eq!(j["errorCode"], "ModelNotChecked", "{j}");
    assert_eq!(ran(&s), 0);
}

/// A move into the home that stops has copied files nobody checked: they are not the home's own when the person goes
/// back to the usual place.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_stopped_move_brought_home_is_not_known() {
    let (t, hub) = (Tmp::new("ovs-given-"), Hub::made());
    let to = given(t.path(), &hub).await;
    std::fs::write(made(&to).join("code/net.py"), &BAD[..20]).unwrap();
    for whole in [false, true] {
        let b = ovs(&hub, json!({})).await;
        let home = &b.models.paths.home;
        button(&b, "use", json!({ "folder": to })).await;
        // The code is there, or the markers too.
        let stop = |s: Step<'_>| match s {
            Step::Named(f) if !whole && f.ends_with("net.py") => Err(std::io::Error::other("x")),
            Step::Compared if whole => Err(std::io::Error::other("x")),
            _ => Ok(()),
        };
        model_move::run(home, None, Some(&stop)).unwrap_err();
        let code = made(&home.join("models")).join("code/net.py");
        assert!(code.is_file(), "{whole}");
        let away = t.path().join("away");
        std::fs::rename(&to, &away).unwrap();
        button(&b, "usual", json!({})).await;
        assert!(!b.models.installed("made"), "{whole}");
        let done = install(&b, "made").await;
        assert_eq!(done["state"], "done", "{whole}: {done}");
        assert_eq!(std::fs::read(&code).unwrap(), CODE.0.as_bytes(), "{whole}");
        assert_eq!(run(&b).await, None, "{whole}");
        std::fs::rename(&away, &to).unwrap();
    }
}

/// A move makes nothing known that was not, into a folder and back into the home.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_makes_nothing_known() {
    let (t, hub) = (Tmp::new("ovs-given-"), Hub::made());
    let to = given(t.path(), &hub).await;
    std::fs::write(made(&to).join("code/net.py"), &BAD[..20]).unwrap();
    let b = ovs(&hub, json!({})).await;
    let home = &b.models.paths.home;
    button(&b, "use", json!({ "folder": to })).await;
    let next = t.path().join("next");
    moved(home, &next);
    assert!(b.models.unchecked("made"));
    ovs_core::models::folder_move::keep_left(home).unwrap();
    moved_home(home);
    assert!(made(&home.join("models")).is_dir());
    assert!(
        b.models.unchecked("made"),
        "in the home it is no better known"
    );
    assert_eq!(run(&b).await.unwrap()["code"], "NotInstalled");
    assert_eq!(install(&b, "made").await["state"], "done");
    assert_eq!(hub.fetched(), ["code/net.py"]);
    assert_eq!(run(&b).await, None);
    // Known there, it is known where it goes.
    ovs_core::models::folder_move::keep_left(home).unwrap();
    moved(home, &t.path().join("last"));
    assert_eq!(run(&b).await, None);
}

/// Code in another repository, which a config may name, is the model's code too.
#[tokio::test(flavor = "multi_thread")]
async fn code_in_another_repository_is_checked_too() {
    let (t, hub) = (Tmp::new("ovs-given-"), Hub::made());
    let config = Up {
        bytes: ELSEWHERE.0.into(),
        git: Some(ELSEWHERE.1),
    };
    hub.has("acme/made", REV, "config.json", config);
    let to = given(t.path(), &hub).await;
    let helper = to.join(format!(
        "hf/hub/models--helper--code/snapshots/{HELPER}/extra.py"
    ));
    put(&helper, b"extra = 2");
    let b = ovs(&hub, json!({})).await;
    button(&b, "use", json!({ "folder": to })).await;
    let done = install(&b, "made").await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(std::fs::read(&helper).unwrap(), EXTRA.0.as_bytes());
    assert_eq!(run(&b).await, None);
    std::fs::write(&helper, b"extra = 3").unwrap();
    assert_eq!(run(&b).await.unwrap()["code"], "ModelNotChecked");
}

/// The home's own folder is not checked and asks nobody; when what the home knows does not read, nothing is known.
#[tokio::test(flavor = "multi_thread")]
async fn the_usual_place_is_this_homes_own() {
    let hub = Hub::made();
    let s = ovs(&hub, json!({})).await;
    hub.down.store(true, Ordering::SeqCst);
    assert_eq!(install(&s, "made").await["state"], "done");
    assert_eq!(run(&s).await, None);
    let known = s.models.paths.home.join("registry/model-files.json");
    assert!(!known.exists() && hub.asked.lock().unwrap().is_empty());
    put(&known, b"{");
    assert!(!s.models.installed("made") && s.models.unchecked("made"));
    hub.down.store(false, Ordering::SeqCst);
    assert_eq!(install(&s, "made").await["state"], "done");
    assert_eq!(run(&s).await, None);
}

/// The space an install asks for does not count what is there already.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_there_needs_no_space() {
    let (t, hub) = (Tmp::new("ovs-given-"), Hub::made());
    let to = given(t.path(), &hub).await;
    let f = std::fs::File::options()
        .write(true)
        .open(made(&to).join("model.safetensors"));
    f.unwrap().set_len(1_000_000_000).unwrap();
    let b = ovs(&hub, json!({})).await;
    button(&b, "use", json!({ "folder": to })).await;
    let disk = card(&b, "made").await["verdict"]["reasons"]["disk"].clone();
    let need = disk["needGb"].as_f64().unwrap() - disk["envGb"].as_f64().unwrap();
    assert!(
        (need - 1.0).abs() < 0.01,
        "2 GB, one of them is there: {disk}"
    );
}

/// Whoever starts the engine says what it runs, and a model's files only `before_run` gives. These say "no model":
/// downloads, the list of what a script imports, a control that needs none, and the long-lived engine, whose families
/// are looked at before each run. One more needs a reason here.
#[test]
fn what_starts_an_engine_without_a_look_is_known() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut without, mut starts) = (BTreeMap::new(), BTreeSet::new());
    for (name, bytes) in files(&src).into_iter().filter(|(n, _)| n.ends_with(".rs")) {
        let text = String::from_utf8(bytes).unwrap();
        let n = text.matches("Runs::NoModel").count();
        if n > 0 {
            without.insert(name.clone(), n);
        }
        if text.contains(r#""ovs_engine".into()"#) {
            starts.insert(name);
        }
    }
    let known = [
        ("controls/make.rs", 1),
        ("models/engine.rs", 1),
        ("models/install.rs", 2),
        ("pipelines/imports.rs", 1),
    ];
    assert_eq!(without, known.map(|(n, c)| (n.to_string(), c)).into());
    assert_eq!(starts, ["models/install.rs".to_string()].into());
}

/// OVS 0.2.0 let the cache keep large files beside the repositories, for all of them, with links there.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_cache_keeps_for_all_repositories_is_checked_like_the_others() {
    let (t, hub) = (Tmp::new("ovs-own-"), Hub::made());
    let to = t.path().join("own");
    let s = ovs(&hub, json!({})).await;
    install(&s, "made").await;
    moved(&s.models.paths.home, &to);
    let at = made(&to).join("lama.pt");
    std::fs::remove_file(&at).unwrap();
    let stored = model_move::in_store(
        &to.join("hf/hub"),
        "models--acme--made",
        &format!("{REV}/lama.pt"),
        b"torchscript",
    );
    let Ok(stored) = stored else {
        eprintln!("skipped: Windows makes links only with developer mode or as administrator");
        return;
    };
    hub.fetched();
    assert_eq!(run(&s).await, None);
    assert!(hub.fetched().is_empty(), "nothing is downloaded again");
    assert!(
        std::fs::symlink_metadata(&at).unwrap().is_symlink() && stored.is_file(),
        "it is right where it is"
    );
    std::fs::write(&stored, b"torchscrape").unwrap();
    let e = run(&s).await.expect("other bytes ran");
    assert_eq!(e["code"], "ModelNotChecked", "{e}");
    let done = install(&s, "made").await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(std::fs::read(&at).unwrap(), b"torchscript");
    assert_eq!(run(&s).await, None);
}

/// Where links are allowed the cache holds each file once, under `blobs`, and a commit links to it.
#[tokio::test(flavor = "multi_thread")]
async fn the_links_of_the_cache_are_followed_only_into_it() {
    let (t, hub) = (Tmp::new("ovs-own-"), Hub::made());
    let to = t.path().join("own");
    let s = ovs(&hub, json!({})).await;
    install(&s, "made").await;
    moved(&s.models.paths.home, &to);
    let (at, blob) = (
        made(&to).join("lama.pt"),
        to.join("hf/hub/models--acme--made/blobs/1234"),
    );
    let link = |lead: &Path| {
        let _ = std::fs::remove_file(&at);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(lead, &at);
        #[cfg(not(windows))]
        return std::os::unix::fs::symlink(lead, &at);
    };
    put(&blob, b"torchscript");
    let inside: PathBuf = ["..", "..", "blobs", "1234"].iter().collect();
    if link(&inside).is_err() {
        eprintln!("skipped: Windows makes links only with developer mode or as administrator");
        return;
    }
    assert_eq!(run(&s).await, None);
    let out = t.path().join("out.pt");
    std::fs::write(&out, b"torchscript").unwrap();
    for (what, change) in [("other bytes", None), ("a link that leads out", Some(&out))] {
        match change {
            None => std::fs::write(&blob, b"torchscrape").unwrap(),
            Some(out) => link(out).unwrap(),
        }
        let e = run(&s).await.unwrap_or_else(|| panic!("{what}: it ran"));
        assert_eq!(e["code"], "ModelNotChecked", "{what}: {e}");
        assert_eq!(install(&s, "made").await["state"], "done", "{what}");
        assert_eq!(std::fs::read(&at).unwrap(), b"torchscript", "{what}");
        assert_eq!(run(&s).await, None, "{what}");
        assert_eq!(std::fs::read(&out).unwrap(), b"torchscript", "{what}");
    }
}
