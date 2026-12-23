//! Every state a move of the models can leave, with every button: where the note points, what the journal says, which
//! folders are there. The table is `model_states.txt`; after it, long random histories of moves, crashes, drives that
//! come and go, and answers.
//!
//! The table is written by the code itself, so it only shows what changes. What is right is judged by [`judge`], which
//! asks nothing of the code: it reads the files, the marks and the notes of the world as they are on the disk. No file is
//! lost, and one in a folder OVS cannot use any more is; what a button deletes is in the folder in use, the same; another
//! OVS home and somebody else's disk are never touched; a model of the list has the files it was installed with. Drive F
//! rounds times to 2 s, as FAT does.
use crate::collection::{Site, URL, entry};
use crate::common;
use crate::model_move::{drive, files, pc, put};
use crate::models::test_key;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::*;
use ovs_core::models::folder::{self, Layout};
use ovs_core::models::folder_look::look;
use ovs_core::models::folder_move::{self, Left, Move, NotDeleted, Step};
use ovs_core::models::folder_remove::delete_all;
use ovs_core::models::gpu::Gpu;
use ovs_core::models::{Models, kept, list, registry};
use serde_json::json;

type Files = BTreeMap<String, Vec<u8>>;

/// The OVS homes, each with its own entry of the list.
const HOMES: [(&str, &str); 2] = [("home", "one"), ("home B", "two")];

/// Two homes and two drives, each drive a folder that can be renamed away as one is pulled out.
struct World {
    t: Tmp,
    /// Which of [`HOMES`] acts now.
    me: usize,
    site: Arc<Site>,
    /// The list there now; its adapters say it.
    version: usize,
    run: tokio::runtime::Runtime,
    ovs: Vec<Models>,
    /// What was installed and not removed: no button may lose one of these.
    all: Files,
    models: usize,
}

const OTHERS: &str = "models--o--m1/blobs/w";

impl World {
    fn new() -> World {
        let t = Tmp::new("ovs-states-");
        for d in ["home", "home B", "E", "F", "store", "their home"] {
            std::fs::create_dir_all(t.path().join(d)).unwrap();
        }
        // Disks of somebody else that get the letters E and F: OVS's folder too, with files of the same names and sizes.
        for d in ["E", "F"] {
            let f = t
                .path()
                .join("store")
                .join(format!("{d} other"))
                .join("ovs-models");
            put(&f.join("hf/hub").join(OTHERS), &[9; 300]);
            let m = json!({"id": "theirs", "home": t.path().join("their home"), "whole": true});
            put(&f.join("ovs-models.json"), m.to_string().as_bytes());
        }
        // They use it, under the letter it has on their side.
        let note = json!({"id": "theirs", "folder": "X:/ovs-models"});
        let file = t.path().join("their home").join("models-folder.json");
        put(&file, note.to_string().as_bytes());
        let site = Arc::new(Site::default());
        let ovs = HOMES.iter().map(|(home, _)| {
            let m = crate::common::models(
                t.path().join("no recipes"),
                PathBuf::from("engine"),
                t.path().join(home),
                FakeSpawner::new(),
                site.clone(),
                Some(Gpu::none()),
            );
            m.use_registry_key(test_key().verifying_key().to_bytes());
            m
        });
        let mut w = World {
            ovs: ovs.collect(),
            t,
            me: 0,
            site,
            version: 0,
            run: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
            all: Files::new(),
            models: 0,
        };
        w.publish();
        assert_eq!(w.fetch(), "fetched");
        w.install();
        w.install();
        w.install_entry();
        w.publish();
        w
    }
    fn home(&self) -> PathBuf {
        self.t.path().join(HOMES[self.me].0)
    }

    /// The next list, with a version of both entries.
    fn publish(&mut self) {
        self.version += 1;
        let both = HOMES.map(|(_, id)| {
            let mut e = entry(id, json!({}));
            e[1].1 = self.version.to_string();
            e
        });
        let day = format!("{:02}", self.version);
        self.site.publish(&day, &both, json!({}));
    }
    fn fetch(&self) -> &'static str {
        let key = test_key().verifying_key().to_bytes();
        let got = registry::refresh_with_key(&self.ovs[self.me], URL, &key);
        match self.run.block_on(got) {
            Ok(_) => "fetched",
            Err(e) if e.contains("not there") => "away",
            Err(e) => panic!("{e}"),
        }
    }

    /// This home's entry, in the version its list has, where the models are now.
    fn install_entry(&mut self) {
        let (m, id) = (&self.ovs[self.me], HOMES[self.me].1);
        if let Some(r) = m.recipe(&format!("ovs.{id}")) {
            self.run.block_on(list::bring(m, r)).ok().unwrap();
        }
        let adapter = m.paths.registry_recipes().join(id).join("adapter.py");
        let Ok(v) = std::fs::read_to_string(adapter) else {
            return; // no list yet
        };
        let l = folder::place(&self.home()).layout(&self.home());
        let id = format!("ovs.{id}");
        let marker = json!({"id": id, "files": [], "v": v}).to_string();
        put(&m.paths.marker(&id), marker.as_bytes());
        // Its packages; the install took the digest of what was there off them.
        let env = m.paths.model_env(&id);
        let _ = std::fs::remove_file(env.join("ovs-list"));
        put(&ovs_core::models::Paths::python_in(&env), b"");
        put(&env.join("v"), v.as_bytes());
        kept::keep(m, &id).unwrap();
        self.round();
        self.all.retain(|k, _| {
            !k.starts_with(&format!("installed/{id}."))
                && !k.starts_with(&format!("installed/{id}@"))
        });
        let now = files(&l.installed).into_iter();
        let mine = now.filter(|(k, _)| k.starts_with(&id));
        self.all
            .extend(mine.map(|(k, v)| (format!("installed/{k}"), v)));
    }

    /// An install of this home's entry that OVS ended in: its packages are half in (0), or all is there but the marker (1).
    /// Then OVS starts.
    fn entry_cut_short(&mut self, at: u8) {
        let (m, id) = (&self.ovs[self.me], format!("ovs.{}", HOMES[self.me].1));
        let (env, marker) = (m.paths.model_env(&id), m.paths.marker(&id));
        let Ok(was) = std::fs::read(&marker) else {
            return;
        };
        if at == 0 {
            let _ = std::fs::remove_file(env.join("ovs-list"));
            put(&env.join("v"), b"half");
        } else {
            let (all, installed) = (self.all.clone(), marker.parent().unwrap().to_path_buf());
            self.install_entry();
            let m = &self.ovs[self.me];
            put(&m.paths.marker(&id), &was);
            for (k, v) in &all {
                if let Some(k) = k
                    .strip_prefix("installed/")
                    .filter(|k| k.starts_with(&format!("{id}@")))
                {
                    put(&installed.join(k), v);
                }
            }
            self.all = all;
            self.round();
        }
        kept::bring_back(&self.ovs[self.me]);
    }

    /// Each entry counts as installed just when its files, its packages and its marker are of one version, and this home
    /// put it there.
    fn installed_is_right(&self, what: &str) {
        let now = files(self.t.path());
        for (i, (h, _)) in HOMES.iter().enumerate() {
            for (_, id) in HOMES {
                let right = judge::installed(&now, self.t.path(), h, id);
                let says = self.ovs[i].installed(&format!("ovs.{id}"));
                assert_eq!(says, right, "{id} in {h}: {what}");
            }
        }
    }

    /// Drive F keeps times to 2 s only.
    fn round(&self) {
        let f = self.folder("F");
        for k in files(&f).into_keys() {
            round(&f.join(k));
        }
    }
    fn folder(&self, d: &str) -> PathBuf {
        self.t.path().join(d).join("ovs-models")
    }

    /// A model and an add-on where the models are now.
    fn install(&mut self) {
        self.models += 1;
        let n = self.models;
        let l = folder::place(&self.home()).layout(&self.home());
        for (rel, size) in [
            (format!("hf/hub/models--o--m{n}/blobs/w"), 300),
            (format!("hf/hub/models--o--m{n}/refs/main"), 40),
            (format!("installed/m{n}.json"), 20),
            (format!("addons/a{n}/addon.json"), 0),
            (format!("addons/a{n}/w.safetensors"), 200),
        ] {
            let bytes = if size == 0 {
                // Every second one was made from the person's own file.
                let from = ["file", "huggingface"][n % 2];
                json!({"n": n, "source": from}).to_string().into_bytes()
            } else {
                vec![n as u8 + 10; size]
            };
            put(&l.of(&rel).unwrap(), &bytes);
            self.all.insert(rel, bytes);
        }
        self.round();
    }

    /// Every file of the world (but the locks), with when it was written.
    fn snap(&self) -> BTreeMap<String, (Vec<u8>, SystemTime)> {
        files(self.t.path())
            .into_iter()
            .filter(|(k, _)| !k.ends_with("models.lock"))
            .map(|(k, v)| {
                let m = std::fs::metadata(self.t.path().join(&k)).unwrap();
                (k, (v, m.modified().unwrap()))
            })
            .collect()
    }
    fn restore(&self, was: &BTreeMap<String, (Vec<u8>, SystemTime)>) {
        let now = self.snap();
        for k in now.keys().filter(|k| !was.contains_key(*k)) {
            std::fs::remove_file(self.t.path().join(k)).unwrap();
        }
        for (k, v) in was.iter().filter(|(k, v)| now.get(*k) != Some(v)) {
            let p = self.t.path().join(k);
            put(&p, &v.0);
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(v.1).unwrap();
        }
        for (h, _) in HOMES {
            let envs = std::fs::read_dir(self.t.path().join(h).join("envs"));
            for e in envs.into_iter().flatten().flatten() {
                if files(&e.path()).is_empty() {
                    std::fs::remove_dir_all(e.path()).unwrap();
                }
            }
        }
    }

    /// Every file that was installed is in a folder OVS can use, on a drive that is there or not.
    fn nothing_lost(&self, what: &str) {
        let now = files(self.t.path());
        let places = judge::usable(&now);
        for (rel, bytes) in &self.all {
            assert!(
                places
                    .iter()
                    .any(|p| now.get(&judge::at(p, rel)) == Some(bytes)),
                "{rel} is lost: {what}"
            );
        }
        for d in ["E", "F"] {
            let f = [
                format!("store/{d} other/ovs-models"),
                format!("{d}/ovs-models"),
            ];
            let same = f.iter().any(|f| {
                now.get(&format!("{f}/hf/hub/{OTHERS}")) == Some(&vec![9; 300])
                    && now
                        .get(&format!("{f}/ovs-models.json"))
                        .is_some_and(|m| String::from_utf8_lossy(m).contains("theirs"))
            });
            assert!(same, "the other disk {d} was written: {what}");
        }
    }

    /// The files in use now; `None` while they are not there.
    fn used(&self) -> Option<Files> {
        let now = files(self.t.path());
        let p = judge::in_use(&now, self.t.path(), HOMES[self.me].0)?;
        let mine = |(k, v): (&String, &Vec<u8>)| {
            let (at, rel) = judge::listed(k)?;
            (at == p).then(|| (rel.to_string(), Vec::clone(v)))
        };
        Some(now.iter().filter_map(mine).collect())
    }

    fn plugged(&self, d: &str) -> bool {
        self.t.path().join(d).is_dir()
    }
    /// The drive `d` goes; with `other`, another disk gets its letter.
    fn unplug(&self, d: &str, other: bool) {
        let store = self.t.path().join("store");
        std::fs::rename(self.t.path().join(d), store.join(d)).unwrap();
        if other {
            std::fs::rename(store.join(format!("{d} other")), self.t.path().join(d)).unwrap();
        }
    }
    fn plug(&self, d: &str) {
        let (at, store) = (self.t.path().join(d), self.t.path().join("store"));
        if at.exists() {
            std::fs::rename(&at, store.join(format!("{d} other"))).unwrap();
        }
        std::fs::rename(store.join(d), at).unwrap();
    }
}

fn round(p: &Path) {
    let two = |t: SystemTime| {
        let s = t.duration_since(UNIX_EPOCH).unwrap().as_secs() / 2 * 2;
        UNIX_EPOCH + Duration::from_secs(s)
    };
    let f = std::fs::File::options().write(true).open(p).unwrap();
    let at = f.metadata().unwrap().modified().unwrap();
    f.set_modified(two(at)).unwrap();
}

/// What is right, from the files of a world alone (`files` of it: path → bytes).
mod judge {
    use super::{Files, HOMES};
    use serde_json::Value;

    fn json(now: &Files, file: &str) -> Option<Value> {
        serde_json::from_slice(now.get(file)?).ok()
    }

    /// Where the listed file `rel` is in the place `p`: a home, or a folder of its own.
    pub fn at(p: &str, rel: &str) -> String {
        let home = HOMES.iter().any(|(h, _)| *h == p);
        if home && !rel.starts_with("addons/") {
            format!("{p}/models/{rel}")
        } else {
            format!("{p}/{rel}")
        }
    }

    /// The listed file at `path` and the place it is in; `None`: no download.
    pub fn listed(path: &str) -> Option<(&str, &str)> {
        let (p, rel) = match path.split_once("/ovs-models/") {
            Some((p, rel)) => (&path[..p.len() + "/ovs-models".len()], rel),
            None => {
                let (h, rel) = path.split_once('/')?;
                HOMES.iter().find(|(x, _)| *x == h)?;
                match rel.strip_prefix("models/") {
                    Some(r) => (h, r),
                    None => (h, Some(rel).filter(|r| r.starts_with("addons/"))?),
                }
            }
        };
        let part = rel.split('/').next()?;
        ["hf", "files", "installed", "addons"]
            .contains(&part)
            .then_some((p, rel))
    }

    /// The places whose files OVS can use, now or when the drive is there again: a home; a folder that says that it is
    /// whole ("Use"); and one a stopped move of a home speaks of ("Continue").
    pub fn usable(now: &Files) -> Vec<String> {
        let mut out: Vec<String> = HOMES.iter().map(|(h, _)| h.to_string()).collect();
        for d in ["E", "F", "store/E", "store/F"] {
            let f = format!("{d}/ovs-models");
            let Some(mark) = json(now, &format!("{f}/ovs-models.json")) else {
                continue;
            };
            let goes_on = HOMES.iter().any(|(h, _)| {
                json(now, &format!("{h}/models-move.json")).is_some_and(|j| j["id"] == mark["id"])
            });
            if mark["whole"] == true || goes_on {
                out.push(f);
            }
        }
        out
    }

    /// The place home `h` uses, when it is there.
    pub fn in_use(now: &Files, root: &std::path::Path, h: &str) -> Option<String> {
        if !now.contains_key(&format!("{h}/models-folder.json")) {
            return Some(h.to_string());
        }
        let note = json(now, &format!("{h}/models-folder.json"))?;
        let at = std::path::Path::new(note["folder"].as_str()?);
        let p = at.strip_prefix(root).ok()?.to_str()?.replace('\\', "/");
        let mark = json(now, &format!("{p}/ovs-models.json"))?;
        (mark["whole"] == true && mark["id"] == note["id"]).then_some(p)
    }

    /// The folder the last move of `h` left, by the button that deletes it.
    fn left(now: &Files, root: &std::path::Path, h: &str, button: &str) -> Option<String> {
        let j = json(now, &format!("{h}/models-move.json"))?;
        let f = &j[if button == "delete-old" { "from" } else { "to" }];
        let Some(f) = f.as_str() else {
            return Some(h.to_string());
        };
        let p = std::path::Path::new(f).strip_prefix(root).ok()?;
        Some(p.to_str()?.replace('\\', "/"))
    }

    /// What `button`, pressed in home `h`, may have done and what it may have said.
    pub fn button(
        was: &Files,
        now: &Files,
        root: &std::path::Path,
        h: &str,
        button: &str,
        said: &str,
    ) {
        let used = in_use(now, root, h);
        let what = button.split(' ').next().unwrap();
        for (path, bytes) in was {
            if now.get(path) == Some(bytes) {
                continue;
            }
            // Another home's folder, and what another home knows.
            let (place, rel) = listed(path).unwrap_or(("", ""));
            for (other, _) in HOMES.iter().filter(|(x, _)| *x != h) {
                assert!(
                    !path.starts_with(&format!("{other}/")),
                    "{path} is another home's"
                );
                let mark = json(was, &format!("{place}/ovs-models.json"));
                let theirs = mark.is_some_and(|m| m["home"].as_str() == root.join(other).to_str());
                assert!(!theirs, "{path} is in another home's folder");
            }
            if rel.is_empty() || rel.ends_with(".ovs-part") || what == "uninstall" {
                continue;
            }
            // A download that is gone or changed: the same is where the models are used, or beside it.
            let in_use = used
                .as_ref()
                .is_some_and(|p| now.get(&at(p, rel)) == Some(bytes));
            let aside = (1..9).any(|n| now.get(&format!("{path}.ovs-aside{n}")) == Some(bytes));
            assert!(in_use || aside, "{path} was deleted and is not in use");
        }
        let same = || {
            for (k, v) in was.iter().filter(|(k, _)| listed(k).is_some()) {
                assert_eq!(now.get(k), Some(v), "{k}: it says that nothing was done");
            }
        };
        match (what, said) {
            ("delete-old" | "delete-copy", "deleted") => {
                let left = left(was, root, h, what).expect("something to delete");
                assert_ne!(Some(&left), used.as_ref());
                let rest = now
                    .keys()
                    .find(|k| listed(k).is_some_and(|(p, _)| p == left));
                assert_eq!(rest, None, "it says that all is deleted");
            }
            ("delete-old" | "delete-copy", "deleted in part") => {}
            ("delete-old" | "delete-copy" | "keep" | "usual" | "use" | "list", _) => same(),
            ("uninstall", "deleted") => {
                // What cannot be downloaded again stays until its own question.
                for (k, v) in was.iter().filter(|(k, _)| k.contains("/addons/a2/")) {
                    let there = k.starts_with("store/");
                    let left = usable(now)
                        .iter()
                        .any(|p| now.get(&at(p, listed(k).unwrap().1)) == Some(v));
                    assert!(there || left, "{k} is the person's own");
                }
            }
            _ => {}
        }
    }

    /// Each model of the list that home `h` put into the folder it uses has the files it was installed with: its marker
    /// and what is beside it say the same version as the home's list. Of one that another home put there it has what its
    /// own list says, whatever the folder brings.
    pub fn recipes(now: &Files, root: &std::path::Path, h: &str) {
        let Some(p) = in_use(now, root, h) else {
            return;
        };
        for (_, id) in HOMES {
            let Some(marker) = json(now, &at(&p, &format!("installed/ovs.{id}.json"))) else {
                continue;
            };
            let beside = at(&p, &format!("installed/ovs.{id}@"));
            let kept = now
                .iter()
                .any(|(k, _)| k.starts_with(&beside) && k.ends_with("/adapter.py"));
            if !kept {
                continue; // half deleted: nothing says which files they were
            }
            let here = now.get(&format!("{h}/registry/recipes/{id}/adapter.py"));
            let text = here.map(|b| String::from_utf8_lossy(b).into_owned());
            if own(h, id) {
                assert_eq!(text.as_deref(), marker["v"].as_str(), "the files of {id}");
            } else if let Some(b) = here {
                let list = json(now, &format!("{h}/registry/index.json")).expect("a list");
                let entries = list["recipes"].as_array().unwrap();
                let e = entries.iter().find(|e| e["id"] == id).expect("in the list");
                let files = e["files"].as_array().unwrap();
                let f = files.iter().find(|f| f["path"] == "adapter.py").unwrap();
                assert_eq!(f["sha256"], crate::models::sha(b), "{h} has an old {id}");
            }
        }
    }

    /// Each home installs one entry only.
    fn own(h: &str, id: &str) -> bool {
        HOMES.contains(&(h, id))
    }

    /// Whether `id` can run in home `h`.
    pub fn installed(now: &Files, root: &std::path::Path, h: &str, id: &str) -> bool {
        let marker = in_use(now, root, h)
            .and_then(|p| json(now, &at(&p, &format!("installed/ovs.{id}.json"))));
        let v = |f: String| now.get(&f).map(|b| String::from_utf8_lossy(b).into_owned());
        let Some(marker) = marker.filter(|_| own(h, id)) else {
            return false;
        };
        let (list, env) = (
            v(format!("{h}/registry/recipes/{id}/adapter.py")),
            v(format!("{h}/envs/ovs.{id}/v")),
        );
        let same = |x: Option<String>| x.as_deref() == marker["v"].as_str();
        same(list) && same(env)
    }
}

type Hook<'a> = &'a (dyn Fn(Step<'_>) -> io::Result<()> + Sync);

/// What the studio's Move, Move back and Continue do: look, then move. `None`: the usual folder.
fn go(w: &World, to: Option<&str>, hook: Option<Hook<'_>>) -> String {
    let at = to.map(|d| w.folder(d));
    if let Some(d) = to
        && !w.plugged(d)
    {
        return "NotAFolder".into();
    }
    match look(&w.home(), at.as_deref(), &pc(&drive(1 << 40))) {
        Err(r) => r.code().into(),
        Ok(l) if l.holds.is_some() => "offers Use".into(),
        Ok(_) => run(w, at.as_deref(), hook),
    }
}

fn run(w: &World, to: Option<&Path>, hook: Option<Hook<'_>>) -> String {
    let alone = folder::alone(&w.home()).unwrap().unwrap();
    let slow = to.filter(|t| *t == w.folder("F")).map(Layout::at);
    let named = |s: Step<'_>| {
        if let (Step::Named(f), Some(l)) = (s, &slow) {
            round(&l.of(f).unwrap());
        }
        hook.map_or(Ok(()), |h| h(s))
    };
    let r = Move {
        home: &w.home(),
        to,
        cancelled: &|| false,
        said: &|_, _| {},
        hook: Some(&named),
    }
    .run(&alone);
    match r {
        Ok(_) => "moved".into(),
        Err(s) => format!("stops: {}", s.code()),
    }
}

/// The buttons, as the routes do them.
fn press(w: &World, button: &str) -> String {
    let home = w.home();
    let (what, d) = button.split_once(' ').unwrap_or((button, ""));
    let deleted = |r: Result<folder_move::Deleted, NotDeleted>| match r {
        Err(NotDeleted::Nothing) => "nothing".to_string(),
        Err(e) => format!("no: {e:?}"),
        Ok(d) if d.away => "away, kept".into(),
        Ok(d) if d.kept.is_empty() => "deleted".into(),
        Ok(_) => "deleted in part".into(),
    };
    match what {
        "move" => go(w, (d != "home").then_some(d), None),
        "use" => {
            if !w.plugged(d) {
                return "NotAFolder".into();
            }
            match look(&home, Some(&w.folder(d)), &pc(&drive(1 << 40))) {
                Err(r) => r.code().into(),
                Ok(l) if l.holds.is_none() => "holds none".into(),
                Ok(l) => {
                    folder_move::adopt(&home, &l.folder, &folder::alone(&home).unwrap().unwrap())
                        .unwrap();
                    kept::bring_back(&w.ovs[w.me]);
                    "used".into()
                }
            }
        }
        "list" => w.fetch().into(),
        "usual" => {
            if folder::place(&home).there() {
                return "is there".into();
            }
            folder_move::go_usual(&home, &folder::alone(&home).unwrap().unwrap()).unwrap();
            kept::bring_back(&w.ovs[w.me]);
            "used".into()
        }
        "delete-old" => match folder::use_in(&home) {
            Err(_) => "away".into(),
            Ok((held, _)) => deleted(folder_move::delete_old(&home, &held)),
        },
        "delete-copy" => match folder::use_in(&home) {
            Err(_) => "away".into(),
            Ok((held, _)) => deleted(folder_move::delete_copy(&home, &held)),
        },
        "keep" => {
            folder_move::keep_left(&home).unwrap();
            "forgotten".into()
        }
        "uninstall" => match delete_all(&home).unwrap() {
            None => "in use".into(),
            Some(d) if d.files == 0 => "deletes nothing".into(),
            Some(d) if d.kept.is_empty() => "deleted".into(),
            Some(_) => "deleted in part".into(),
        },
        _ => unreachable!("{button}"),
    }
}

/// `button` in a world, and what must hold after it.
fn pressed(w: &World, button: &str, what: &str) -> String {
    let (was, before) = (w.used(), w.snap());
    let said = press(w, button);
    let what = format!("{what}, then {button}: {said}");
    eprintln!("{what}");
    let bytes = before.iter().map(|(k, v)| (k.clone(), v.0.clone()));
    let now = files(w.t.path());
    let me = HOMES[w.me].0;
    judge::button(&bytes.collect(), &now, w.t.path(), me, button, &said);
    judge::recipes(&now, w.t.path(), me);
    w.installed_is_right(&what);
    if button == "uninstall" {
        // Only while the models are there, and nothing on a drive that is not.
        let now = w.snap();
        let rest = |k: &String| was.is_none() || k.starts_with("store/");
        for (k, v) in before.iter().filter(|(k, _)| rest(k)) {
            assert_eq!(now.get(k), Some(v), "{k}: {what}");
        }
        return said;
    }
    w.nothing_lost(&what);
    if let Some(was) = was {
        let now = w.used();
        let now = now.unwrap_or_else(|| panic!("the models are not there any more: {what}"));
        if !button.starts_with("use ") {
            for (k, v) in &was {
                assert_eq!(now.get(k), Some(v), "{k} is not in use any more: {what}");
            }
        }
    }
    said
}

fn delete_half_of_the_old(w: &World) {
    let Left::Old(j) = folder_move::left(&w.home()) else {
        panic!("not finished");
    };
    let l = j
        .from
        .as_deref()
        .map_or_else(|| Layout::usual(&w.home()), Layout::at);
    for f in j.files.iter().filter(|f| {
        ["--m1/", "/m1.json", "/a1/"]
            .iter()
            .any(|n| f.rel.contains(n))
    }) {
        std::fs::remove_file(l.of(&f.rel).unwrap()).unwrap();
    }
}

fn stop_after(n: usize) -> impl Fn(Step<'_>) -> io::Result<()> + Sync {
    let seen = std::sync::atomic::AtomicUsize::new(0);
    move |s| match s {
        Step::Named(_) if seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == n => {
            Err(io::Error::other("stop"))
        }
        _ => Ok(()),
    }
}

const JOURNALS: [&str; 4] = ["none", "stopped", "finished", "deleting"];
const NOTES: [&str; 3] = ["as it was", "gone", "damaged"];
const FOLDERS: [&str; 6] = [
    "both",
    "old away",
    "new away",
    "neither",
    "other disk at old",
    "other disk at new",
];

/// The table of one direction, a line for each state.
fn table(from: &str, to: &str) -> String {
    let mut out = String::new();
    for journal in JOURNALS {
        for note in NOTES {
            for folders in FOLDERS {
                let (o, n) = match folders {
                    "both" => ("", ""),
                    "old away" => ("away", ""),
                    "new away" => ("", "away"),
                    "neither" => ("away", "away"),
                    "other disk at old" => ("other", ""),
                    _ => ("", "other"),
                };
                // The home does not go away.
                if (from == "home" && !o.is_empty()) || (to == "home" && !n.is_empty()) {
                    continue;
                }
                let mut w = World::new();
                let target = (to != "home").then_some(to);
                if from != "home" {
                    assert_eq!(go(&w, Some(from), None), "moved");
                    assert_eq!(press(&w, "delete-old"), "deleted");
                }
                match journal {
                    "none" => {}
                    "stopped" => {
                        assert_eq!(go(&w, target, Some(&stop_after(3))), "stops: write");
                    }
                    _ => assert_eq!(go(&w, target, None), "moved"),
                }
                if journal == "deleting" {
                    delete_half_of_the_old(&w);
                }
                let file = w.home().join("models-folder.json");
                match note {
                    "gone" => {
                        if std::fs::remove_file(&file).is_err() {
                            continue; // the same as the line above
                        }
                    }
                    "damaged" => std::fs::write(&file, [0u8; 40]).unwrap(),
                    _ => {}
                }
                for (d, how) in [(from, o), (to, n)] {
                    if !how.is_empty() {
                        w.unplug(d, how == "other");
                    }
                }
                let state = format!("{from} to {to} | {journal} | note {note} | {folders}");
                let shown = seen(&w);
                let was = w.snap();
                let mut said = Vec::new();
                for b in [
                    format!("move {to}"),
                    format!("move {from}"),
                    format!("use {to}"),
                    format!("use {from}"),
                    "delete-copy".into(),
                    "delete-old".into(),
                    "keep".into(),
                    "usual".into(),
                    "list".into(),
                    "uninstall".into(),
                ] {
                    if b == "use home" {
                        continue;
                    }
                    said.push(format!("{b}: {}", pressed(&w, &b, &state)));
                    w.restore(&was);
                }
                // Another home takes one of the folders; then this one's buttons again.
                for d in [from, to].into_iter().filter(|d| *d != "home") {
                    let b = format!("use {d}");
                    w.me = 1;
                    let mut line = format!("B {b}: {}", pressed(&w, &b, &state));
                    w.me = 0;
                    if line.ends_with(": used") {
                        line += &format!(" ({})", seen(&w));
                        let taken = w.snap();
                        for b in ["delete-old", "delete-copy", "uninstall"] {
                            let state = format!("{state}, then {line}");
                            line += &format!(", {b}: {}", pressed(&w, b, &state));
                            w.restore(&taken);
                        }
                    }
                    said.push(line);
                    w.restore(&was);
                }
                out += &format!("{state} | {shown} | {}\n", said.join("; "));
            }
        }
    }
    out
}

/// What Settings shows.
fn seen(w: &World) -> String {
    let s = ovs_core::models::folder_routes::status_of(&w.home());
    let left = match s["left"]["state"].as_str() {
        None => "nothing left".to_string(),
        Some(x) if s["left"]["taken"] == true => format!("{x} left, taken"),
        Some(x) if s["left"]["there"] == false => format!("{x} left, away"),
        Some(x) => format!("{x} left"),
    };
    let there = if s["there"] == true { "there" } else { "away" };
    format!("models {there}, {left}")
}

/// The lines of `model_states.txt` for this direction. `OVS_WRITE_STATES=1` writes them anew.
fn as_written(from: &str, to: &str) {
    let now = table(from, to);
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/model_states")
        .join(format!("{from}-{to}.txt"));
    if std::env::var_os("OVS_WRITE_STATES").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &now).unwrap();
        return;
    }
    let was = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    for (a, b) in now.lines().zip(was.lines()) {
        assert_eq!(a, b);
    }
    assert_eq!(now.lines().count(), was.lines().count());
}

#[test]
fn every_state_and_button_from_the_home_to_a_drive() {
    as_written("home", "E");
}
#[test]
fn every_state_and_button_from_a_drive_to_another() {
    as_written("E", "F");
}
#[test]
fn every_state_and_button_from_a_drive_to_the_home() {
    as_written("E", "home");
}

/// Histories nobody thought of. A failing one names its seed and every step. `OVS_HISTORIES=300` plays more.
#[test]
fn no_history_of_moves_crashes_and_drives_loses_a_file() {
    let n = std::env::var("OVS_HISTORIES").ok();
    for seed in 0..n.and_then(|n| n.parse().ok()).unwrap_or(100) {
        let mut r = fastrand::Rng::with_seed(seed);
        let mut w = World::new();
        let mut told = format!("seed {seed}");
        for _ in 0..18 {
            w.me = usize::from(r.u8(0..5) == 0);
            told += if w.me == 1 { ", B:" } else { "," };
            let d = if r.bool() { "E" } else { "F" };
            let step = match r.u8(0..24) {
                0..=2 => format!("move {d}"),
                3 => "move home".into(),
                4 => format!("use {d}"),
                5 => "usual".into(),
                6 | 7 => "delete-old".into(),
                8 | 9 => "delete-copy".into(),
                10 => "keep".into(),
                11 | 12 => "crash".into(),
                13 | 14 => "drive".into(),
                15 => "other".into(),
                16 => "half".into(),
                17 => "install".into(),
                18 => "write".into(),
                19 => "new list".into(),
                20 => "list".into(),
                21 => "entry".into(),
                22 => "entry cut short".into(),
                _ => "note".into(),
            };
            told += &format!(" {step}");
            match step.as_str() {
                "crash" => {
                    let n = std::sync::atomic::AtomicI32::new(r.i32(1..40));
                    let die = |_: Step<'_>| {
                        if n.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                            std::panic::resume_unwind(Box::new("ended"));
                        }
                        Ok(())
                    };
                    let to = r.bool().then_some(d);
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        go(&w, to, Some(&die))
                    }));
                    told += &format!(" to {to:?}");
                }
                "drive" | "other" => {
                    told += d;
                    if w.t.path().join("store").join(d).exists() {
                        w.plug(d);
                    } else {
                        w.unplug(d, step == "other");
                    }
                }
                "half" => {
                    let there = |j: &folder_move::Journal| match &j.from {
                        None => true,
                        Some(f) => w.plugged(if *f == w.folder("E") { "E" } else { "F" }),
                    };
                    if let Left::Old(j) = folder_move::left(&w.home())
                        && w.used().is_some()
                        && there(&j)
                    {
                        // As far as Delete old came before the power went: it began at the front.
                        let was = std::fs::read(w.home().join("models-move.json")).unwrap();
                        let (held, _) = folder::use_in(&w.home()).unwrap();
                        let before = w.snap();
                        let _ = folder_move::delete_old(&w.home(), &held);
                        // Half of what went is back.
                        let now = w.snap();
                        for (k, v) in before.iter().filter(|(k, _)| !now.contains_key(*k)) {
                            if k.ends_with("ovs-models.json") || r.bool() {
                                let p = w.t.path().join(k);
                                put(&p, &v.0);
                                let f = std::fs::File::options().write(true).open(&p).unwrap();
                                f.set_modified(v.1).unwrap();
                            }
                        }
                        std::fs::write(w.home().join("models-move.json"), was).unwrap();
                    }
                }
                "install" => {
                    if w.used().is_some() {
                        w.install();
                    }
                }
                "new list" => w.publish(),
                "entry" => {
                    if w.used().is_some() {
                        w.install_entry();
                    }
                }
                "entry cut short" => {
                    if w.used().is_some() {
                        w.entry_cut_short(r.u8(0..2));
                    }
                }
                "write" => {
                    // A file of the same size and other bytes: a model's newer version.
                    if w.used().is_some() {
                        let l = folder::place(&w.home()).layout(&w.home());
                        let rel = "hf/hub/models--o--m1/refs/main".to_string();
                        let p = l.of(&rel).unwrap();
                        if p.exists() {
                            let bytes = vec![r.u8(100..); 40];
                            put(&p, &bytes);
                            w.round();
                            w.all.insert(rel, bytes);
                        }
                    }
                }
                "note" => {
                    let f = w.home().join("models-folder.json");
                    if f.exists() && r.bool() {
                        told += " damaged";
                        std::fs::write(f, [0u8; 40]).unwrap();
                    } else {
                        let _ = std::fs::remove_file(f);
                    }
                    // OVS looks at its next start.
                    kept::bring_back(&w.ovs[w.me]);
                }
                b => told += &format!(": {}", pressed(&w, b, &told)),
            }
            w.nothing_lost(&told);
            w.installed_is_right(&told);
            for (h, _) in HOMES {
                eprintln!("{told}");
                judge::recipes(&files(w.t.path()), w.t.path(), h);
            }
        }
    }
}
