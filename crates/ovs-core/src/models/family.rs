//! Families (Open-VFX-Studio-dev specs/2026-12-09-model-engine-design.md, "Families, parts and variants"): a model as
//! parts (text encoder, denoiser, decoder), each with variants (bf16, fp8, GGUF quantised) the installer can pick
//! from for this PC. One family = `families/<id>/family.json`; a recipe points to it with `family`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::recipe::ModelFiles;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Family {
    pub id: String,
    pub name: String,
    pub parts: BTreeMap<String, Part>,
    /// Python packages the family needs, with their licences.
    #[serde(default)]
    pub packages: Vec<Package>,
    /// A generated family's diffusers pipeline (`diffusers:<Class>`), which the engine's generic module runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<String>,
    /// What a generated family makes: `image` or `video`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// Which add-ons it takes (LoRA, ControlNet, IP-Adapter). Absent: derived from its pipeline
    /// ([`super::generated::addon_support_for`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addons: Option<super::addons::AddonSupport>,
    /// Made by OVS from a standard diffusers repository ([`super::generated`]), kept in the OVS home.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated: bool,
    /// An agent-made family: the version of the model guide's rules it was written by, stamped by `write_family`
    /// ([`super::family_rules`]; none means 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<u32>,
    /// The folder the family was read from (not in the file).
    #[serde(skip)]
    pub dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub role: Role,
    /// A precision the part always loads in, whatever variant is stored (e.g. a decoder in fp32).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<String>,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Encoder,
    Denoiser,
    Decoder,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variant {
    pub id: String,
    pub precision: Precision,
    /// `diffusers`, `safetensors` or `gguf`.
    pub format: String,
    /// What to download. A variant with the same files as another (fp8 from bf16) downloads nothing more.
    pub files: ModelFiles,
    /// The one file inside `files` to load (a GGUF).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// GPU memory the part needs in this variant.
    pub vram_gb: f64,
    /// Download size of its files.
    pub disk_gb: f64,
}

/// Best first: `rank()` 0 is the best quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Precision {
    Bf16,
    Fp16,
    Fp8,
    Q8,
    Q6,
    Q5,
    Q4,
}

impl Precision {
    pub fn rank(self) -> u8 {
        match self {
            Precision::Bf16 => 0,
            Precision::Fp16 => 1,
            Precision::Fp8 => 2,
            Precision::Q8 => 3,
            Precision::Q6 => 4,
            Precision::Q5 => 5,
            Precision::Q4 => 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub name: String,
    pub licence: String,
}

/// Whether `name` matches the file pattern `pat` (`*` stands for any run of characters, `/` included, as in the
/// allow lists Hugging Face downloads take).
pub fn glob_match(pat: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pat.chars().collect(), name.chars().collect());
    // Positions reachable after each pattern character.
    let mut at = vec![false; n.len() + 1];
    at[0] = true;
    for pc in &p {
        let mut next = vec![false; n.len() + 1];
        if *pc == '*' {
            let mut any = false;
            for i in 0..=n.len() {
                any |= at[i];
                next[i] = any;
            }
        } else {
            for i in 0..n.len() {
                next[i + 1] = at[i] && n[i] == *pc;
            }
        }
        at = next;
    }
    at[n.len()]
}

/// The precisions a part may name to always load in (the engine's `families.dtype_for` knows these).
pub const PART_PRECISIONS: [&str; 3] = ["fp32", "bf16", "fp16"];

/// What a family read from the folder `folder` must satisfy beyond parsing.
pub fn check(f: &Family, folder: &str) -> Result<(), String> {
    if f.id != folder {
        return Err(format!("id {} does not match its folder", f.id));
    }
    if f.parts.is_empty() {
        return Err("has no parts".into());
    }
    for (name, part) in &f.parts {
        if part.variants.is_empty() {
            return Err(format!("part {name} has no variants"));
        }
        if let Some(p) = &part.precision
            && !PART_PRECISIONS.contains(&p.as_str())
        {
            return Err(format!(
                "part {name}: precision {p} is not one the engine loads in ({})",
                PART_PRECISIONS.join(", ")
            ));
        }
        for v in &part.variants {
            if v.files.repo.is_empty() {
                return Err(format!("{name}/{}: no repository", v.id));
            }
            if !v
                .files
                .revision
                .as_deref()
                .is_some_and(super::recipe::is_commit)
            {
                return Err(format!(
                    "{name}/{}: repository is not pinned to a commit",
                    v.id
                ));
            }
            if v.format == "gguf" && v.file.is_none() {
                return Err(format!("{name}/{}: a gguf variant names its file", v.id));
            }
            // What is fetched must include the file to load.
            if let Some(file) = &v.file
                && !v.files.allow.is_empty()
                && !v.files.allow.iter().any(|a| glob_match(a, file))
            {
                return Err(format!(
                    "{name}/{}: its file {file} is not in the files it downloads",
                    v.id
                ));
            }
        }
    }
    Ok(())
}

/// The family in the folder `dir`, which is named by its id.
pub fn load(dir: &Path) -> Result<Family, String> {
    let folder = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let text = std::fs::read_to_string(dir.join("family.json")).map_err(|e| e.to_string())?;
    let mut f: Family = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    check(&f, &folder)?;
    f.dir = dir.to_path_buf();
    Ok(f)
}

/// Every `families/<id>/family.json` under `dir`, by id; one that does not read is reported, not fatal.
pub fn load_families(dir: &Path) -> (BTreeMap<String, Family>, Vec<String>) {
    let mut out = BTreeMap::new();
    let mut problems = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (out, problems);
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for d in dirs {
        let file = d.join("family.json");
        if !file.is_file() {
            continue;
        }
        match load(&d) {
            Ok(f) => {
                out.insert(f.id.clone(), f);
            }
            Err(e) => problems.push(format!("{}: {e}", file.display())),
        }
    }
    (out, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new() -> Tmp {
            let p =
                std::env::temp_dir().join(format!("ovs-families-{}", crate::jobs::random_uuid()));
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const REV: &str = "f332072aa78be7aecdf3ee76d5c247082da564a6";

    fn write(dir: &Path, id: &str, json: &str) {
        std::fs::create_dir_all(dir.join(id)).unwrap();
        std::fs::write(dir.join(id).join("family.json"), json).unwrap();
    }

    fn sample(denoiser_extra: &str) -> String {
        format!(
            r#"{{
  "id": "demo", "name": "Demo",
  "parts": {{
    "text_encoder": {{ "role": "encoder", "variants": [
      {{ "id": "bf16", "precision": "bf16", "format": "safetensors",
         "files": {{ "repo": "a/b", "allow": ["text_encoder/*"], "revision": "{REV}" }}, "vramGb": 8.0, "diskGb": 8.0 }} ] }},
    "transformer": {{ "role": "denoiser", "variants": [
      {{ "id": "bf16", "precision": "bf16", "format": "safetensors",
         "files": {{ "repo": "a/b", "allow": ["transformer/*"], "revision": "{REV}" }}, "vramGb": 12.5, "diskGb": 24.6 }},
      {{ "id": "q4", "precision": "q4", "format": "gguf", "file": "z-image-turbo-Q4_K_M.gguf",
         "files": {{ "repo": "c/d", "allow": ["z-image-turbo-Q4_K_M.gguf"], "revision": "{REV}" }}, "vramGb": 4.2, "diskGb": 3.9 }}
      {denoiser_extra} ] }},
    "vae": {{ "role": "decoder", "precision": "fp32", "variants": [
      {{ "id": "bf16", "precision": "bf16", "format": "safetensors",
         "files": {{ "repo": "a/b", "allow": ["vae/*"], "revision": "{REV}" }}, "vramGb": 0.4, "diskGb": 0.2 }} ] }}
  }},
  "packages": [{{ "name": "gguf", "licence": "MIT" }}]
}}"#
        )
    }

    #[test]
    fn parses_parts_roles_and_variants() {
        let tmp = Tmp::new();
        write(tmp.0.as_path(), "demo", &sample(""));
        let (map, problems) = load_families(tmp.0.as_path());
        assert!(problems.is_empty(), "{problems:?}");
        let f = &map["demo"];
        assert_eq!(f.parts["text_encoder"].role, Role::Encoder);
        assert_eq!(f.parts["transformer"].role, Role::Denoiser);
        assert_eq!(f.parts["vae"].role, Role::Decoder);
        assert_eq!(f.parts["vae"].precision.as_deref(), Some("fp32"));
        assert!(Precision::Q4.rank() > Precision::Bf16.rank());
        assert!(Precision::Fp8.rank() < Precision::Q8.rank());
        let q4 = &f.parts["transformer"].variants[1];
        assert_eq!(q4.format, "gguf");
        assert_eq!(q4.file.as_deref(), Some("z-image-turbo-Q4_K_M.gguf"));
        assert_eq!(f.packages[0].licence, "MIT");
        assert_eq!(f.dir, tmp.0.as_path().join("demo"));
    }

    #[test]
    fn a_variant_without_files_is_a_problem() {
        let tmp = Tmp::new();
        let bad = r#", { "id": "q8", "precision": "q8", "format": "gguf", "vramGb": 1.0, "diskGb": 1.0 }"#;
        write(tmp.0.as_path(), "demo", &sample(bad));
        let (map, problems) = load_families(tmp.0.as_path());
        assert!(map.is_empty());
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("files"), "{problems:?}");
    }

    #[test]
    fn an_unpinned_repository_or_a_gguf_without_a_file_is_a_problem() {
        let tmp = Tmp::new();
        let unpinned = sample("").replace(
            &format!(r#", "revision": "{REV}" }}, "vramGb": 4.2"#),
            r#" }, "vramGb": 4.2"#,
        );
        write(tmp.0.as_path(), "demo", &unpinned);
        let nofile = sample("").replace(r#""file": "z-image-turbo-Q4_K_M.gguf","#, "");
        write(
            tmp.0.as_path(),
            "demo2",
            &nofile.replace(r#""id": "demo""#, r#""id": "demo2""#),
        );
        let (map, problems) = load_families(tmp.0.as_path());
        assert!(map.is_empty(), "{map:?}");
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn a_gguf_file_outside_what_downloads_is_a_problem() {
        let tmp = Tmp::new();
        let bad = sample("").replace(
            r#""allow": ["z-image-turbo-Q4_K_M.gguf"]"#,
            r#""allow": ["other.gguf"]"#,
        );
        write(tmp.0.as_path(), "demo", &bad);
        let (map, problems) = load_families(tmp.0.as_path());
        assert!(map.is_empty(), "{map:?}");
        assert!(problems[0].contains("not in the files"), "{problems:?}");
    }

    #[test]
    fn a_part_precision_must_be_one_the_engine_loads() {
        let tmp = Tmp::new();
        for p in ["fp32", "bf16", "fp16"] {
            let id = format!("ok-{p}");
            let ok = sample("")
                .replace(
                    r#""precision": "fp32","#,
                    &format!(r#""precision": "{p}","#),
                )
                .replace(r#""id": "demo""#, &format!(r#""id": "{id}""#));
            write(tmp.0.as_path(), &id, &ok);
        }
        // A typo would silently load the VAE in bf16.
        let bad = sample("")
            .replace(r#""precision": "fp32","#, r#""precision": "fp23","#)
            .replace(r#""id": "demo""#, r#""id": "bad""#);
        write(tmp.0.as_path(), "bad", &bad);
        let (map, problems) = load_families(tmp.0.as_path());
        assert_eq!(map.len(), 3, "{problems:?}");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("vae") && problems[0].contains("fp23"),
            "{problems:?}"
        );
    }

    #[test]
    fn globs_match_stars_across_folders() {
        assert!(glob_match("transformer/*", "transformer/a/b.safetensors"));
        assert!(glob_match("*.gguf", "x-Q4.gguf"));
        assert!(glob_match("model_index.json", "model_index.json"));
        assert!(!glob_match("transformer/*", "vae/a"));
        assert!(!glob_match("a.gguf", "a.gguf.part"));
    }
}
