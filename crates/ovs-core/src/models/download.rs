//! What an install fetches on this PC, for the number a person decides by: the model's files and the Python packages that
//! are not here yet. It is worked out without the network, from the sizes in OVS's package lists ([`super::locks`]) and in
//! a collection entry's own one, what the environment has, and what `uv` kept from other models. A package nobody wrote a
//! size down for is said, not guessed.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::Models;
use super::family::Family;
use super::install::{self, Torch};
use super::locks::{self, Lock, Pinned};
use super::recipe::Recipe;
use super::sysinfo::Place;
use super::{Paths, builds};

/// About what `uv` and Python themselves are.
const UV_BYTES: u64 = 16_000_000;
const PYTHON_BYTES: u64 = 25_000_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    /// The model's files and the packages that are not here.
    pub gb: f64,
    /// Of these, the packages (and Python).
    pub packages_gb: f64,
    /// Packages come along whose size is not known: they are not in `gb`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// The same in words, for an agent.
    pub text: String,
}

/// The packages an install fetches: their bytes, and whether there are others of unknown size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Packages {
    pub bytes: u64,
    pub more: bool,
}

impl Packages {
    pub fn none(&self) -> bool {
        self.bytes == 0 && !self.more
    }
}

/// `0.0098` → `10 MB`, `3.514` → `3.5 GB`, `33.5` → `34 GB`: as the studio writes it.
pub fn size(gb: f64) -> String {
    match gb {
        g if g >= 9.95 => format!("{g:.0} GB"),
        g if g >= 0.9995 => format!("{g:.1} GB"),
        g if g >= 0.001 => format!("{:.0} MB", g * 1000.0),
        _ => "less than 1 MB".into(),
    }
}

impl Download {
    pub fn new(files_gb: f64, packages: Packages) -> Download {
        let round = |n: f64| (n * 1000.0).round() / 1000.0;
        let packages_gb = packages.bytes as f64 / 1e9;
        let gb = round(files_gb.max(0.0) + packages_gb);
        let text = match (packages.more, gb > 0.0) {
            (false, _) => size(gb),
            (true, true) => format!("{} and Python packages of unknown size", size(gb)),
            (true, false) => "Python packages of unknown size".into(),
        };
        Download {
            gb,
            packages_gb: round(packages_gb),
            more: packages.more,
            text,
        }
    }
}

/// What installing `r` (with its family, if it has one) fetches, `files_gb` of it the model's own files. `backend`: what
/// this PC runs PyTorch on.
pub fn of(
    m: &Models,
    r: &Recipe,
    family: Option<&Family>,
    backend: &str,
    files_gb: f64,
) -> Download {
    let packages = packages(
        &m.paths,
        &install::env_for(m, r),
        r,
        family,
        m.place(),
        backend,
    );
    Download::new(files_gb, packages)
}

/// [`of`] for a message about `r`, which is not installed.
pub fn now(m: &Models, r: &Recipe) -> Download {
    match m.gpu_seen() {
        Some(g) => {
            let family = r.family.as_deref().and_then(|id| m.family(id));
            let family = family.as_ref();
            let backend = g.backend();
            // A family comes in the variants this PC takes, not in the largest ones.
            let gb = match family {
                Some(f) => {
                    let (sys, prefs) = m.system_with(g);
                    super::verdict::needs(r, Some(f), &sys, prefs).1
                }
                None => r.disk_gb,
            };
            of(m, r, family, backend, gb)
        }
        None => Download::new(
            r.disk_gb,
            Packages {
                more: true,
                ..Default::default()
            },
        ),
    }
}

/// What `r` still needs on `at` in the environment `env` and that `uv` has not kept from another model.
pub fn packages(
    paths: &Paths,
    env: &Path,
    r: &Recipe,
    family: Option<&Family>,
    at: Place,
    backend: &str,
) -> Packages {
    let Some(lock) = locks::of(at, backend) else {
        return Packages {
            more: true,
            ..Default::default()
        };
    };
    let there = in_env(env);
    let mut need = Need {
        lock,
        there: &there,
        os: at.os,
        fetch: BTreeMap::new(),
        unnamed: 0,
        more: false,
    };
    match install::torch_of(r) {
        Torch::None => {}
        Torch::Default => need.torch(),
        Torch::Version(v) => match lock.packages["torch"].version.split('+').next() {
            Some(ours) if ours == v => need.torch(),
            _ => need.more |= !there.contains_key("torch"),
        },
    }
    need.ours(&[install::HF_HUB.to_string()]);
    if builds::own_env(r) {
        need.listed(r);
    } else {
        let family = family
            .iter()
            .flat_map(|f| &f.packages)
            .map(|p| p.name.clone());
        for p in r.python.packages.iter().cloned().chain(family) {
            need.named(p);
        }
    }
    let mut out = Packages {
        bytes: need.unnamed,
        more: need.more,
    };
    let kept = Kept::of(paths);
    for ((name, version), (size, sha256)) in need.fetch {
        if kept.has(&name, &version, &sha256) {
            continue;
        }
        match size {
            Some(n) => out.bytes += n,
            None => out.more = true,
        }
    }
    if !Paths::python_in(env).is_file() && !has_python(paths) {
        out.bytes += PYTHON_BYTES;
    }
    if !paths.uv().is_file() {
        out.bytes += UV_BYTES;
    }
    out
}

struct Need<'a> {
    lock: &'static Lock,
    there: &'a BTreeMap<String, String>,
    os: &'static str,
    /// Name and version → its size and hashes.
    fetch: BTreeMap<(String, String), (Option<u64>, Vec<String>)>,
    /// What the list says of packages whose names are not here yet.
    unnamed: u64,
    more: bool,
}

impl Need<'_> {
    fn there(&self) -> BTreeMap<String, &str> {
        self.there
            .iter()
            .map(|(n, v)| (n.clone(), v.as_str()))
            .collect()
    }

    /// `reqs`, each one OVS's list has, with what they need.
    fn put(&mut self, reqs: &[String], again: bool) {
        let there = self.there();
        let names = self
            .lock
            .missing(&there, reqs, again)
            .unwrap_or_else(|| self.lock.moving(&there, reqs));
        for n in names {
            let p = &self.lock.packages[&n];
            self.fetch
                .insert((n, p.version.clone()), (Some(p.size), p.sha256.clone()));
        }
    }

    fn ours(&mut self, reqs: &[String]) {
        self.put(reqs, false);
    }

    /// PyTorch for this PC; one built for another card is replaced.
    fn torch(&mut self) {
        let build = |v: &str| v.split_once('+').map(|x| x.1.to_string());
        let other = self
            .there
            .get("torch")
            .is_some_and(|v| build(v) != build(&self.lock.packages["torch"].version));
        self.put(&["torch".to_string(), "torchvision".to_string()], other);
    }

    /// One package by name (`diffusers>=0.43`). An agent's model in an environment of its own takes the newest version:
    /// what OVS's list says of its own version is near enough for a number to decide by.
    fn named(&mut self, req: String) {
        if self.lock.name_of(&req).is_some() {
            self.ours(&[req]);
        } else if !self.there.contains_key(&install::requirement_name(&req)) {
            self.more = true;
        }
    }

    /// What the list of a collection entry names.
    fn listed(&mut self, r: &Recipe) {
        let Some(file) = &r.python.lock else {
            self.more |= !r.python.packages.is_empty();
            return;
        };
        let Ok(text) = std::fs::read_to_string(r.dir.join(file)) else {
            // Not here before the install: the list says what all of them weigh.
            match r.python.lock_bytes.get(self.os) {
                Some(n) => self.unnamed += n,
                None => self.more = true,
            }
            return;
        };
        let list = locks::pinned(&text, self.os);
        self.more |= list.is_empty();
        for Pinned {
            name,
            version,
            sha256,
            size,
        } in list
        {
            if self.there.get(&name) == Some(&version) {
                continue;
            }
            // OVS's own list may know what this one does not say.
            let size = size.or_else(|| {
                let p = self.lock.packages.get(&name)?;
                (p.version == version).then_some(p.size)
            });
            self.fetch.insert((name, version), (size, sha256));
        }
    }
}

/// The packages of the environment `env`: name → version, from the names of the folders `uv` and pip leave.
fn in_env(env: &Path) -> BTreeMap<String, String> {
    let lib = if cfg!(windows) {
        env.join("Lib").join("site-packages")
    } else {
        let minor = install::PYTHON_VERSION
            .rsplit_once('.')
            .map_or(install::PYTHON_VERSION, |x| x.0);
        env.join("lib")
            .join(format!("python{minor}"))
            .join("site-packages")
    };
    names_in(&lib)
        .filter_map(|n| {
            let (name, version) = n.strip_suffix(".dist-info")?.split_once('-')?;
            Some((super::agent_family::pep503(name), version.to_string()))
        })
        .collect()
}

fn names_in(dir: &Path) -> impl Iterator<Item = String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
}

fn has_python(paths: &Paths) -> bool {
    let start = format!("cpython-{}-", install::PYTHON_VERSION);
    names_in(&paths.engine().join("python")).any(|n| n.starts_with(&start))
}

/// The wheels in `uv`'s cache: `wheels-v<n>/pypi/<name>/` and `wheels-v<n>/index/<index>/<name>/`, a small file for each
/// wheel with its hash in it.
struct Kept(Vec<PathBuf>);

impl Kept {
    fn of(paths: &Paths) -> Kept {
        let cache = paths.engine().join("cache");
        let mut from = Vec::new();
        for dir in names_in(&cache)
            .filter(|n| n.starts_with("wheels-v"))
            .map(|n| cache.join(n))
        {
            from.push(dir.join("pypi"));
            let index = dir.join("index");
            from.extend(names_in(&index).map(|n| index.join(n)));
        }
        Kept(from)
    }

    fn has(&self, name: &str, version: &str, sha256: &[String]) -> bool {
        let start = format!("{version}-");
        self.0.iter().any(|from| {
            let dir = from.join(name);
            names_in(&dir)
                .filter(|n| n.starts_with(&start))
                .any(|n| says(&dir.join(n), sha256))
        })
    }
}

/// Whether the small file `f` has one of the hashes in it.
fn says(f: &Path, sha256: &[String]) -> bool {
    let small = std::fs::metadata(f).is_ok_and(|m| m.is_file() && m.len() < 64 * 1024);
    small
        && std::fs::read(f).is_ok_and(|b| {
            let text = String::from_utf8_lossy(&b);
            sha256.iter().any(|h| text.contains(h.as_str()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CUDA: &str = "cuda";

    /// The PC these play: a Mac has no lock for CUDA, so there it is one with Windows.
    const PC: Place = if cfg!(target_os = "macos") {
        Place::WINDOWS
    } else {
        Place::HERE
    };

    /// A home on a PC with no lock (there is none for it) has nothing to test here.
    fn lock() -> Option<&'static Lock> {
        locks::of(PC, CUDA)
    }

    fn recipe(python: serde_json::Value, own: bool) -> Recipe {
        let mut v = json!({
            "id": "x", "name": "X", "kind": "video", "license": "MIT", "commercial": true, "vramGb": 1, "diskGb": 0.0098,
            "python": python, "inputs": [], "output": "video",
        });
        if own {
            v["builds"] = json!({"nvidia": {"state": "not-tried"}});
        } else {
            v["runner"] = json!("matte");
        }
        serde_json::from_value(v).unwrap()
    }

    /// A folder under the system temp folder, removed when dropped.
    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn empty_home() -> (TempDir, Paths) {
        let home = std::env::temp_dir().join(format!(
            "ovs-download-{}-{}",
            std::process::id(),
            crate::jobs::random_uuid()
        ));
        std::fs::create_dir_all(&home).unwrap();
        (TempDir(home.clone()), Paths { home })
    }

    /// Python and uv are here, so that only packages count.
    fn home() -> (TempDir, Paths) {
        let (t, paths) = empty_home();
        std::fs::create_dir_all(paths.uv_dir()).unwrap();
        std::fs::write(paths.uv(), "").unwrap();
        let python = format!("cpython-{}-here", install::PYTHON_VERSION);
        std::fs::create_dir_all(paths.engine().join("python").join(python)).unwrap();
        (t, paths)
    }

    fn put_in(env: &Path, name: &str, version: &str) {
        let lib = if cfg!(windows) {
            env.join("Lib/site-packages")
        } else {
            env.join("lib/python3.12/site-packages")
        };
        std::fs::create_dir_all(
            lib.join(format!("{}-{version}.dist-info", name.replace('-', "_"))),
        )
        .unwrap();
    }

    fn keep(paths: &Paths, name: &str, version: &str, sha: &str) {
        let dir = paths.engine().join("cache/wheels-v8/index/0a1b").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{version}-cp312-cp312-win_amd64.http")),
            format!("\u{1}{version}Sha256\u{2}{sha}\u{3}"),
        )
        .unwrap();
    }

    #[test]
    fn a_size_is_one_short_number() {
        for (gb, text) in [
            (3.514, "3.5 GB"),
            (33.6, "34 GB"),
            (0.0098, "10 MB"),
            (0.9996, "1.0 GB"),
            (0.999, "999 MB"),
            (0.0, "less than 1 MB"),
        ] {
            assert_eq!(size(gb), text);
        }
    }

    #[test]
    fn a_small_model_counts_the_pytorch_it_brings_until_another_model_has_it() {
        let Some(lock) = lock() else { return };
        let (_t, paths) = home();
        let env = paths.envs().join("ovs.x");
        let r = recipe(json!({"torch": true, "packages": []}), true);
        let first = packages(&paths, &env, &r, None, PC, CUDA);
        let names = lock.with_needs(["torch", "torchvision", "huggingface-hub"].map(String::from));
        let all: u64 = names.iter().map(|n| lock.packages[n].size).sum();
        assert_eq!((first.bytes, first.more), (all, false));
        assert!(first.bytes > lock.packages["torch"].size);
        let d = Download::new(0.0098, first);
        assert_eq!(d.text, size(d.gb));
        assert!(d.gb > 0.5 && d.packages_gb < d.gb, "{d:?}");

        // Another model's environment brought them: uv kept the files.
        for n in &names {
            let p = &lock.packages[n];
            keep(&paths, n, &p.version, &p.sha256[0]);
        }
        let then = packages(&paths, &env, &r, None, PC, CUDA);
        assert!(then.none(), "{then:?}");
        assert_eq!(Download::new(0.0098, then).text, "10 MB");
    }

    /// Only the very file the install takes counts as kept.
    #[test]
    fn another_build_of_a_package_is_not_the_one() {
        let Some(lock) = lock() else { return };
        let (_t, paths) = home();
        let torch = &lock.packages["torch"];
        keep(&paths, "torch", &torch.version, &"0".repeat(64));
        let r = recipe(json!({"torch": true}), true);
        let got = packages(&paths, &paths.envs().join("ovs.x"), &r, None, PC, CUDA);
        assert!(got.bytes > torch.size);
    }

    #[test]
    fn what_the_environment_has_is_not_fetched_again() {
        let Some(lock) = lock() else { return };
        let (_t, paths) = home();
        let env = paths.env();
        let r = recipe(
            json!({"torch": true, "packages": ["transformers>=5"]}),
            false,
        );
        let had = lock.with_needs(["torch", "torchvision", "huggingface-hub"].map(String::from));
        for n in &had {
            put_in(&env, n, &lock.packages[n].version);
        }
        let more: u64 = lock
            .with_needs(["transformers".to_string()])
            .difference(&had)
            .map(|n| lock.packages[n].size)
            .sum();
        let got = packages(&paths, &env, &r, None, PC, CUDA);
        assert_eq!((got.bytes, got.more), (more, false));
        assert!(more > 0);

        // PyTorch for another card is replaced.
        let plain = lock.packages["torch"].version.split('+').next().unwrap();
        put_in(&paths.envs().join("y"), "torch", &format!("{plain}+other"));
        let own = packages(&paths, &paths.envs().join("y"), &r, None, PC, CUDA);
        assert!(own.bytes >= lock.packages["torch"].size);
    }

    #[test]
    fn a_package_of_unknown_size_is_said() {
        if lock().is_none() {
            return;
        }
        let (_t, paths) = home();
        let r = recipe(
            json!({"torch": false, "packages": ["some-rare-thing>=1"]}),
            false,
        );
        let got = packages(&paths, &paths.env(), &r, None, PC, CUDA);
        assert!(got.more);
        let text = Download::new(2.0, got).text;
        assert!(
            text.ends_with(" GB and Python packages of unknown size"),
            "{text}"
        );
        put_in(&paths.env(), "some_rare_thing", "1.2");
        assert!(!packages(&paths, &paths.env(), &r, None, PC, CUDA).more);
    }

    #[test]
    fn an_entry_of_the_collection_says_the_sizes_in_its_own_list() {
        if lock().is_none() {
            return;
        }
        let (t, paths) = home();
        let h = "a".repeat(64);
        let mut r = recipe(
            json!({"torch": false, "packages": ["zzz==1.0"], "lock": "lock.txt"}),
            true,
        );
        r.dir = t.0.clone();
        let env = paths.envs().join("ovs.x");
        let write = |text: String| std::fs::write(t.0.join("lock.txt"), text).unwrap();
        let hub = {
            write(String::new());
            r.python.lock = None;
            r.python.packages.clear();
            let n = packages(&paths, &env, &r, None, PC, CUDA).bytes;
            r.python.lock = Some("lock.txt".into());
            n
        };
        write(format!(
            "zzz==1.0 \\\n    --hash=sha256:{h}\n    # size 5000000\n"
        ));
        let got = packages(&paths, &env, &r, None, PC, CUDA);
        assert_eq!((got.bytes, got.more), (hub + 5_000_000, false));
        write(format!("zzz==1.0 --hash=sha256:{h}\n"));
        assert!(packages(&paths, &env, &r, None, PC, CUDA).more);
        // One that another system takes only is not this PC's.
        write(format!(
            "zzz==1.0 ; sys_platform == 'emscripten' --hash=sha256:{h}\nyyy==1.0 --hash=sha256:{h}\n# size 7\n"
        ));
        let got = packages(&paths, &env, &r, None, PC, CUDA);
        assert_eq!((got.bytes, got.more), (hub + 7, false));
    }

    #[test]
    fn the_first_install_counts_python_too() {
        if lock().is_none() {
            return;
        }
        let (_b, bare) = empty_home();
        let (_t, ready) = home();
        let r = recipe(json!({"torch": false}), false);
        let n = |p: &Paths| packages(p, &p.env(), &r, None, PC, CUDA).bytes;
        assert_eq!(n(&bare), n(&ready) + UV_BYTES + PYTHON_BYTES);
    }
}
