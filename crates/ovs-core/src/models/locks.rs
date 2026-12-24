//! The exact versions and SHA-256 hashes of OVS's own Python packages: PyTorch, what the engine needs and the packages of
//! every shipped recipe and family, one list per system (`locks/*.json`, written by `scripts/lock-python.mjs`). `uv` gets
//! a requirement file made from it and refuses a file with another hash. What an agent adds is not in it.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::Deserialize;

use super::agent_family::{pep503, pypi_parts};
use super::sysinfo::Place;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Locked {
    pub version: String,
    /// Of the wheels this system takes (never a source package's).
    pub sha256: Vec<String>,
    /// The bytes of the wheel (the largest, where this system may take one of several).
    pub size: u64,
    /// The packages it needs, by name; each is in the lock too.
    pub needs: Vec<String>,
    /// It comes from [`Lock::torch_index`], not PyPI.
    #[serde(default)]
    pub torch_index: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lock {
    /// The Python it was made for.
    pub python: String,
    pub torch_index: String,
    /// What this system takes in the place of a package that has no wheel for it.
    #[serde(default)]
    pub instead: BTreeMap<String, String>,
    /// By PEP 503 name.
    pub packages: BTreeMap<String, Locked>,
}

const FILES: [(&str, &str); 7] = [
    (
        "windows-x86_64-cuda",
        include_str!("locks/windows-x86_64-cuda.json"),
    ),
    (
        "windows-x86_64-cpu",
        include_str!("locks/windows-x86_64-cpu.json"),
    ),
    (
        "linux-x86_64-cuda",
        include_str!("locks/linux-x86_64-cuda.json"),
    ),
    (
        "linux-x86_64-cpu",
        include_str!("locks/linux-x86_64-cpu.json"),
    ),
    (
        "linux-aarch64-cuda",
        include_str!("locks/linux-aarch64-cuda.json"),
    ),
    (
        "linux-aarch64-cpu",
        include_str!("locks/linux-aarch64-cpu.json"),
    ),
    (
        "macos-aarch64-mps",
        include_str!("locks/macos-aarch64-mps.json"),
    ),
];

/// Every lock, by `<os>-<arch>-<backend>`.
pub fn all() -> &'static BTreeMap<&'static str, Lock> {
    static ALL: OnceLock<BTreeMap<&'static str, Lock>> = OnceLock::new();
    ALL.get_or_init(|| {
        FILES
            .iter()
            .map(|(name, text)| (*name, serde_json::from_str(text).expect("a shipped lock")))
            .collect()
    })
}

/// The lock of `at` for `backend` (`cuda`, `mps` or `cpu`); `None` where PyTorch has no build (Windows on ARM, Intel Macs).
pub fn of(at: Place, backend: &str) -> Option<&'static Lock> {
    let Place { os, arch } = at;
    all().get(format!("{os}-{arch}-{backend}").as_str())
}

impl Lock {
    /// The package this system takes for `name`: itself, or what stands in its place ([`Lock::instead`]).
    fn here(&self, name: String) -> String {
        self.instead.get(&name).cloned().unwrap_or(name)
    }

    /// `req` (`diffusers>=0.43`) as the lock has it: its name, when the locked version is one it asks for. One with
    /// extras is not: the lock does not know what those bring.
    pub fn name_of(&self, req: &str) -> Option<String> {
        if req.contains('[') {
            return None;
        }
        let name = self.here(pep503(&pypi_parts(req)?.0));
        let at = self.packages.get(&name)?;
        meets(&at.version, req).then_some(name)
    }

    /// `reqs` as the person reads them while they install: each by the package this system takes for it.
    pub fn said(&self, reqs: &[String]) -> String {
        let name = |r: &String| self.instead.get(r).unwrap_or(r).clone();
        reqs.iter().map(name).collect::<Vec<_>>().join(", ")
    }

    /// `names` with everything they need.
    pub fn with_needs(&self, names: impl IntoIterator<Item = String>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut todo: Vec<String> = names.into_iter().collect();
        while let Some(n) = todo.pop() {
            if let Some(p) = self.packages.get(&n)
                && out.insert(n)
            {
                todo.extend(p.needs.iter().cloned());
            }
        }
        out
    }

    /// What of `reqs` (each one [`Lock::name_of`] knows) and what they need is not in an environment that has `there`
    /// (name → version). `None`: a package there is older than `reqs` ask for, and all of OVS's move ([`Lock::moving`]).
    /// `again`: `reqs` themselves move to the lock even when they are there.
    pub fn missing(
        &self,
        there: &BTreeMap<String, &str>,
        reqs: &[String],
        again: bool,
    ) -> Option<BTreeSet<String>> {
        let old = reqs.iter().any(|r| {
            there
                .get(&self.here(super::install::requirement_name(r)))
                .is_some_and(|v| !v.is_empty() && !meets(v, r))
        });
        if old {
            return None;
        }
        let named: Vec<String> = reqs.iter().filter_map(|r| self.name_of(r)).collect();
        let mut names = self.with_needs(named.iter().cloned());
        names.retain(|n| {
            !there.contains_key(n) || (again && named.contains(n) && !self.is_at(there, n))
        });
        Some(names)
    }

    /// `reqs`, what they need, and every other package of the lock that is `there` at another version.
    pub fn moving(&self, there: &BTreeMap<String, &str>, reqs: &[String]) -> BTreeSet<String> {
        let mut names = self.with_needs(reqs.iter().filter_map(|r| self.name_of(r)));
        names.extend(
            there
                .keys()
                .filter(|n| self.packages.contains_key(*n))
                .cloned(),
        );
        names.retain(|n| !self.is_at(there, n));
        names
    }

    /// `name` is `there` at the lock's version.
    pub fn is_at(&self, there: &BTreeMap<String, &str>, name: &str) -> bool {
        there
            .get(name)
            .is_some_and(|v| *v == self.packages[name].version)
    }

    /// A requirement file of exactly `names`: the version and the hashes of each.
    pub fn requirements<'a>(&self, names: impl IntoIterator<Item = &'a String>) -> String {
        let mut out = String::new();
        for n in names {
            let p = &self.packages[n];
            out += &format!("{n}=={}", p.version);
            for h in &p.sha256 {
                out += &format!(" --hash=sha256:{h}");
            }
            out.push('\n');
        }
        out
    }
}

/// The lock file of a collection entry (`uv pip compile --generate-hashes` writes one) as `uv` gets it: one package a
/// line, each `name==version` with its SHA-256 hashes. Anything else in it (an option, an address, a package without a
/// version or a hash) refuses the whole file.
pub fn plain_lock(text: &str) -> Result<String, String> {
    let mut out = String::new();
    for line in text.replace("\r\n", "\n").replace("\\\n", " ").lines() {
        let line = line.split(" #").next().unwrap_or_default().trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace().collect::<Vec<_>>();
        let hashes = words
            .iter()
            .position(|w| w.starts_with("--"))
            .unwrap_or(words.len());
        let hashed = words.split_off(hashes);
        let what = words.join(" ");
        let named = what.split(';').next().unwrap_or_default().trim();
        let good = named.split_once("==").is_some_and(|(n, v)| {
            pypi_parts(n).is_some_and(|(_, rest)| rest.is_empty())
                && !v.is_empty()
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".+!_".contains(c))
        });
        let sums = !hashed.is_empty()
            && hashed.iter().all(|h| {
                h.strip_prefix("--hash=sha256:")
                    .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            });
        if !good || !sums {
            return Err(format!(
                "The package list has a line OVS does not take: {what:?}"
            ));
        }
        out += &format!("{what} {}\n", hashed.join(" "));
    }
    Ok(out)
}

/// One package of a collection entry's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    /// Its PEP 503 name.
    pub name: String,
    pub version: String,
    pub sha256: Vec<String>,
    /// The bytes of its largest wheel, when the list says so (a line `# size <bytes>` after it).
    pub size: Option<u64>,
}

/// What a collection entry's list ([`plain_lock`]) names for the system `os`.
pub fn pinned(text: &str, os: &str) -> Vec<Pinned> {
    let system = match os {
        "windows" => "win32",
        "macos" => "darwin",
        os => os,
    };
    let mut out: Vec<Option<Pinned>> = Vec::new();
    for line in text.replace("\r\n", "\n").replace("\\\n", " ").lines() {
        if let Some(n) = line.trim().strip_prefix("# size ") {
            if let Some(Some(p)) = out.last_mut() {
                p.size = n.trim().parse().ok();
            }
            continue;
        }
        let Ok(plain) = plain_lock(line) else {
            continue;
        };
        let Some((what, sums)) = plain.trim().split_once(" --hash=") else {
            continue;
        };
        let (named, only) = what.split_once(';').unwrap_or((what, ""));
        let Some((name, version)) = named.trim().split_once("==") else {
            continue;
        };
        // `sys_platform == 'win32'` and `!=` alone; what is written another way counts as taken.
        let words: Vec<&str> = only.split_whitespace().collect();
        let taken = match words[..] {
            ["sys_platform", "==", s] => s.trim_matches(['\'', '"']) == system,
            ["sys_platform", "!=", s] => s.trim_matches(['\'', '"']) != system,
            _ => true,
        };
        out.push(taken.then(|| {
            Pinned {
                name: pep503(name),
                version: version.to_string(),
                sha256: sums
                    .split(" --hash=")
                    .filter_map(|h| h.trim().strip_prefix("sha256:").map(String::from))
                    .collect(),
                size: None,
            }
        }));
    }
    out.into_iter().flatten().collect()
}

/// The leading number of each dot-separated part of a version, without its local part (`2.11.0+cu128` → 2, 11, 0) and
/// without trailing zeros (`1.0` is `1`).
fn numbers(v: &str) -> Vec<u64> {
    let v = v.trim().split('+').next().unwrap_or_default();
    let mut n: Vec<u64> = v
        .split('.')
        .map(|p| {
            let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        })
        .collect();
    while n.last() == Some(&0) {
        n.pop();
    }
    n
}

/// Whether `version` is one `req` asks for. Only what OVS's own lists use is understood (`>=`, `<=`, `<`, `>`, `==`, `!=`
/// with plain numbers): anything else is "no", and `uv` decides.
pub fn meets(version: &str, req: &str) -> bool {
    let Some((_, spec)) = pypi_parts(req) else {
        return false;
    };
    let plain = |v: &str| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.');
    let have = numbers(version);
    spec.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .all(|s| {
            let at = s.find(|c: char| !"<>=!~".contains(c)).unwrap_or(s.len());
            let (op, want) = (&s[..at], s[at..].trim());
            if !plain(want) {
                return false;
            }
            let want = numbers(want);
            match op {
                ">=" => have >= want,
                "<=" => have <= want,
                ">" => have > want,
                "<" => have < want,
                "==" => have == want,
                "!=" => have != want,
                _ => false,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_number() {
        for (v, r) in [
            ("5.26.0", "transformers>=5"),
            ("0.43.0", "diffusers >= 0.43"),
            ("1.10", "a>=1.9,<2"),
            ("2.11.0+cu128", "torch==2.11"),
            ("3.0", "a"),
            ("3.0", "a!=2"),
        ] {
            assert!(meets(v, r), "{v} {r}");
        }
        for (v, r) in [
            ("4.9", "transformers>=5"),
            ("1.10", "a<1.9"),
            ("1.0", "a==1.0.1"),
            ("1.0", "a~=1.0"),
            ("1.0", "a>=1.0rc1"),
            ("1.0", "a @ https://example.com/a.whl"),
        ] {
            assert!(!meets(v, r), "{v} {r}");
        }
    }

    #[test]
    fn a_collection_lock_is_names_versions_and_hashes_only() {
        let h = "a".repeat(64);
        let text = format!(
            "# made by uv\nnumpy==2.4.0 \\\n    --hash=sha256:{h} \\\n    --hash=sha256:{h}\n    # via x\ncolorama==0.4.6 ; sys_platform == 'win32' --hash=sha256:{h}\n"
        );
        assert_eq!(
            plain_lock(&text).unwrap(),
            format!(
                "numpy==2.4.0 --hash=sha256:{h} --hash=sha256:{h}\ncolorama==0.4.6 ; sys_platform == 'win32' --hash=sha256:{h}\n"
            )
        );
        for bad in [
            "numpy==2.4.0".to_string(),
            format!("numpy --hash=sha256:{h}"),
            format!("--index-url https://evil.example\nnumpy==2.4.0 --hash=sha256:{h}"),
            format!("numpy @ https://evil.example/n.whl --hash=sha256:{h}"),
            format!("numpy==2.4.0 --hash=sha256:{h} --index-url=https://evil.example"),
            "numpy==2.4.0 --hash=sha256:abc".to_string(),
        ] {
            assert!(plain_lock(&bad).is_err(), "{bad}");
        }
    }

    /// Every lock is whole: each package has a hash, and what it needs is in it.
    #[test]
    fn every_lock_is_whole() {
        for (name, lock) in all() {
            assert_eq!(lock.python, super::super::install::PYTHON_VERSION, "{name}");
            for (p, at) in &lock.packages {
                assert_eq!(&pep503(p), p, "{name}");
                assert!(!at.sha256.is_empty(), "{name}: {p}");
                assert!(at.size > 0, "{name}: {p}");
                assert!(at.sha256.iter().all(|h| h.len() == 64), "{name}: {p}");
                for n in &at.needs {
                    assert!(lock.packages.contains_key(n), "{name}: {p} needs {n}");
                }
            }
            for p in ["torch", "torchvision"] {
                assert_eq!(
                    lock.packages[p].torch_index,
                    !name.starts_with("macos"),
                    "{name}: {p}"
                );
            }
        }
    }

    /// DWPose's `onnxruntime-gpu` has wheels for Intel and AMD processors alone: elsewhere its plain build is taken.
    #[test]
    fn a_package_without_a_wheel_has_one_in_its_place() {
        for (name, lock) in all() {
            let arm = name.contains("aarch64");
            let took = if arm {
                "onnxruntime"
            } else {
                "onnxruntime-gpu"
            };
            assert_eq!(
                lock.name_of("onnxruntime-gpu").as_deref(),
                Some(took),
                "{name}"
            );
            assert_eq!(lock.packages.contains_key("onnxruntime"), arm, "{name}");
            // What asks for a version gets one of that version, or nothing.
            assert_eq!(lock.name_of("onnxruntime-gpu>=99"), None, "{name}");
            for there in lock.instead.values() {
                assert!(lock.packages.contains_key(there), "{name}: {there}");
            }
        }
    }

    #[test]
    fn what_is_installed_is_said_by_the_name_it_has_here() {
        let reqs = ["onnxruntime-gpu", "pillow", "diffusers>=0.43", "mine"].map(String::from);
        let said = |at: &str| all()[at].said(&reqs);
        assert_eq!(
            said("macos-aarch64-mps"),
            "onnxruntime, pillow, diffusers>=0.43, mine"
        );
        assert_eq!(
            said("windows-x86_64-cuda"),
            "onnxruntime-gpu, pillow, diffusers>=0.43, mine"
        );
    }

    /// The one in its place counts as there, so a second install fetches nothing.
    #[test]
    fn a_package_in_the_place_of_another_is_seen_as_there() {
        let lock = &all()["macos-aarch64-mps"];
        let reqs = ["onnxruntime-gpu".to_string()];
        let names = lock.missing(&BTreeMap::new(), &reqs, false).unwrap();
        assert!(names.contains("onnxruntime"), "{names:?}");
        let there = names
            .iter()
            .map(|n| (n.clone(), lock.packages[n].version.as_str()))
            .collect();
        assert_eq!(lock.missing(&there, &reqs, false), Some(BTreeSet::new()));
        let old = BTreeMap::from([("onnxruntime".to_string(), "1.0.0")]);
        assert_eq!(
            lock.missing(&old, &["onnxruntime-gpu>=1.20".to_string()], false),
            None
        );
    }

    #[test]
    fn a_package_comes_with_what_it_needs() {
        let lock = &all()["windows-x86_64-cuda"];
        let with = lock.with_needs(["torchvision".to_string()]);
        for n in ["torchvision", "torch", "sympy", "mpmath", "pillow"] {
            assert!(with.contains(n), "{n}: {with:?}");
        }
        assert!(!with.contains("transformers"));
        let text = lock.requirements(&with);
        assert_eq!(text.lines().count(), with.len());
        assert!(
            text.lines()
                .all(|l| l.contains("==") && l.contains(" --hash=sha256:")),
            "{text}"
        );
    }
}
