//! This PC's GPU, and whether a recipe fits it (spec §5.9: the app says before installing).
use serde::Serialize;

use super::recipe::Recipe;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    /// `nvidia`, `amd`, `apple` or `none`.
    pub vendor: String,
    pub name: String,
    pub vram_gb: f64,
}

impl Gpu {
    pub fn none() -> Gpu {
        Gpu {
            vendor: "none".into(),
            name: String::new(),
            vram_gb: 0.0,
        }
    }
}

/// The first GPU from `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits` ("NVIDIA GeForce
/// RTX 5090, 32607"). `None` when it says nothing usable.
pub fn parse_nvidia_smi(out: &str) -> Option<Gpu> {
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    let (name, mib) = line.rsplit_once(',')?;
    let mib: f64 = mib.trim().parse().ok()?;
    Some(Gpu {
        vendor: "nvidia".into(),
        name: name.trim().to_string(),
        vram_gb: (mib / 1024.0 * 10.0).round() / 10.0,
    })
}

/// The recipe `platforms` key for this machine.
pub fn platform_key(os: &str, gpu: &Gpu) -> String {
    match (os, gpu.vendor.as_str()) {
        ("macos", _) => "mac".into(),
        (os, "nvidia") => format!("{os}-nvidia"),
        (os, "amd") => format!("{os}-amd"),
        (os, _) => format!("{os}-none"),
    }
}

/// Whether the recipe runs here: `fits`, `tight` (runs with weights moved to system memory: slower), `tooBig`,
/// or `unsupported` (no GPU it can use, or the recipe says so for this platform).
pub fn fit(r: &Recipe, os: &str, gpu: &Gpu) -> &'static str {
    let key = platform_key(os, gpu);
    if r.platforms.get(&key).is_some_and(|s| s == "unsupported") || gpu.vendor == "none" {
        return "unsupported";
    }
    if !r.platforms.contains_key(&key) && !r.platforms.is_empty() {
        return "unsupported";
    }
    if gpu.vram_gb >= r.vram_gb {
        "fits"
    } else if gpu.vram_gb >= r.vram_gb * 0.5 {
        "tight"
    } else {
        "tooBig"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn r(vram: f64) -> Recipe {
        serde_json::from_value(json!({
            "id": "x", "name": "X", "kind": "image", "license": "MIT", "commercial": true, "vramGb": vram, "diskGb": 1,
            "platforms": {"windows-nvidia": "works", "linux-nvidia": "works", "windows-amd": "unsupported"},
            "python": {}, "inputs": [], "output": "image"
        }))
        .unwrap()
    }

    #[test]
    fn reads_nvidia_smi() {
        let g = parse_nvidia_smi("NVIDIA GeForce RTX 5090, 32607\n").unwrap();
        assert_eq!(
            (g.vendor.as_str(), g.name.as_str(), g.vram_gb),
            ("nvidia", "NVIDIA GeForce RTX 5090", 31.8)
        );
        assert!(parse_nvidia_smi("").is_none());
        assert!(parse_nvidia_smi("No devices were found").is_none());
    }

    #[test]
    fn says_whether_a_recipe_fits() {
        let g = |vram: f64| Gpu {
            vendor: "nvidia".into(),
            name: "G".into(),
            vram_gb: vram,
        };
        assert_eq!(fit(&r(16.0), "windows", &g(31.8)), "fits");
        assert_eq!(fit(&r(16.0), "windows", &g(12.0)), "tight");
        assert_eq!(fit(&r(16.0), "windows", &g(6.0)), "tooBig");
        assert_eq!(fit(&r(16.0), "windows", &Gpu::none()), "unsupported");
        let amd = Gpu {
            vendor: "amd".into(),
            name: "A".into(),
            vram_gb: 24.0,
        };
        assert_eq!(fit(&r(16.0), "windows", &amd), "unsupported");
        assert_eq!(fit(&r(16.0), "macos", &g(64.0)), "unsupported"); // no "mac" entry
    }
}
