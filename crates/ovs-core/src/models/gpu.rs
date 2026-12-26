//! This PC's GPU, and whether a recipe fits it (spec §5.9: the app says before installing).
use serde::Serialize;

use super::recipe::Recipe;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    /// `nvidia`, `apple`, `amd`, `intel` or `none` (no GPU, an integrated one, or `OVS_GPU=none`).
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

    /// A Mac's: `chip` (`Apple M1 Pro`), with the two thirds of the memory that models may take. The rest is macOS's and
    /// the programs': there is one memory for everything.
    pub fn apple(chip: &str, ram_gb: f64) -> Option<Gpu> {
        (chip.starts_with("Apple") && ram_gb > 0.0).then(|| Gpu {
            vendor: "apple".into(),
            name: chip.into(),
            vram_gb: (ram_gb * 2.0 / 3.0 * 10.0).round() / 10.0,
        })
    }

    /// What models run on: `cuda` (NVIDIA), `mps` (Apple Silicon) or `cpu`. AMD and Intel GPUs have no backend yet
    /// (spec: local models beyond NVIDIA), so their models run on the CPU.
    pub fn backend(&self) -> &'static str {
        match self.vendor.as_str() {
            "nvidia" => "cuda",
            "apple" => "mps",
            _ => "cpu",
        }
    }
}

/// A model too big for `gpu` can keep parts in the RAM and run slower. Not on a Mac, whose GPU shares the one memory.
pub fn has_own_memory(gpu: &Gpu) -> bool {
    gpu.vendor != "apple"
}

/// `OVS_GPU=none` hides the GPU: OVS then works as on a PC without one (the CPU-only check on a PC that has one).
pub fn hidden() -> bool {
    std::env::var("OVS_GPU").is_ok_and(|v| v.eq_ignore_ascii_case("none"))
}

/// The registry key that lists Windows' display adapters (`reg query <key> /s`).
pub const WINDOWS_ADAPTERS_KEY: &str =
    r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

/// A discrete AMD or Intel GPU from `reg query` [`WINDOWS_ADAPTERS_KEY`] `/s`: the PCI vendor id gives the maker
/// (NVIDIA is left to `nvidia-smi`), the name and at least 4 GB of dedicated memory tell a discrete card from an
/// integrated one (which counts as no GPU). The one with the most memory; `None` when there is none.
pub fn parse_windows_adapters(out: &str) -> Option<Gpu> {
    #[derive(Default)]
    struct Adapter {
        name: String,
        ven: String,
        bytes: u64,
    }
    let mut all: Vec<Adapter> = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if line.starts_with("HKEY_") {
            all.push(Adapter::default());
            continue;
        }
        let Some(a) = all.last_mut() else { continue };
        let mut parts = line.split_whitespace();
        let (Some(key), Some(_kind)) = (parts.next(), parts.next()) else {
            continue;
        };
        let value = parts.collect::<Vec<_>>().join(" ");
        match key {
            "DriverDesc" => a.name = value,
            "MatchingDeviceId" => {
                let id = value.to_ascii_lowercase();
                if let Some(i) = id.find("ven_") {
                    a.ven = id[i + 4..].chars().take(4).collect();
                }
            }
            "HardwareInformation.qwMemorySize" => {
                a.bytes = u64::from_str_radix(value.trim_start_matches("0x"), 16).unwrap_or(0)
            }
            _ => {}
        }
    }
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    all.into_iter()
        .filter_map(|a| {
            let lower = a.name.to_ascii_lowercase();
            let vendor = match a.ven.as_str() {
                // A Radeon with a model: RX …, PRO W… (not the APUs' bare "Radeon(TM) Graphics").
                "1002" if lower.contains(" rx ") || lower.contains("radeon pro") => "amd",
                // An Arc with a model number (A770, B580), not Core Ultra's integrated "Arc(TM) Graphics".
                "8086"
                    if lower
                        .split_once("arc")
                        .is_some_and(|(_, rest)| rest.split_whitespace().any(is_arc_model)) =>
                {
                    "intel"
                }
                _ => return None,
            };
            let vram_gb = (a.bytes as f64 / GIB * 10.0).round() / 10.0;
            (vram_gb >= 4.0).then(|| Gpu {
                vendor: vendor.into(),
                name: a.name,
                vram_gb,
            })
        })
        .max_by(|a, b| a.vram_gb.total_cmp(&b.vram_gb))
}

/// An Intel Arc model: a letter for the generation and three digits (`A770`, `B580`).
fn is_arc_model(w: &str) -> bool {
    let w = w.trim_start_matches("(tm)");
    let mut c = w.chars();
    matches!(c.next(), Some('a'..='z')) && c.clone().count() == 3 && c.all(|d| d.is_ascii_digit())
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

/// The kinds of PC a recipe can speak of.
pub const PLATFORMS: [&str; 7] = [
    "windows-nvidia",
    "windows-amd",
    "windows-none",
    "linux-nvidia",
    "linux-amd",
    "linux-none",
    "mac",
];

/// The recipe `platforms` key for this machine, by the backend models run on: `mac`, `<os>-nvidia`, else
/// `<os>-none` (CPU only, AMD and Intel GPUs included for now).
pub fn platform_key(os: &str, gpu: &Gpu) -> String {
    match (os, gpu.backend()) {
        ("macos", _) => "mac".into(),
        (os, "cuda") => format!("{os}-nvidia"),
        (os, _) => format!("{os}-none"),
    }
}

/// Whether a CPU-only platform's entry lets the recipe run there: `works`, `slower`, or `untested` (a Hugging Face
/// model of a runner that runs on the CPU, not tried there yet). A missing entry does not: image and video generation,
/// and recipes from before CPU entries existed, never land on the CPU by accident.
pub fn runs_on_cpu(status: Option<&String>) -> bool {
    status.is_some_and(|s| s == "works" || s == "slower" || s == "untested")
}

/// Whether the recipe runs here: `fits`, `tight` (runs with weights moved to system memory: slower), `tooBig`,
/// `cpu` (runs on the CPU: slower), or `unsupported` (no GPU it can use, or the recipe says so for this platform).
pub fn fit(r: &Recipe, os: &str, gpu: &Gpu) -> &'static str {
    let key = platform_key(os, gpu);
    if gpu.backend() == "cpu" && os != "macos" {
        return if runs_on_cpu(r.platforms.get(&key)) {
            "cpu"
        } else {
            "unsupported"
        };
    }
    if r.platforms.get(&key).is_some_and(|s| s == "unsupported") || gpu.vendor == "none" {
        return "unsupported";
    }
    if !r.platforms.contains_key(&key) && !r.platforms.is_empty() {
        return "unsupported";
    }
    let need = r.vram_on(&key);
    if gpu.vram_gb >= need {
        "fits"
    } else if gpu.vram_gb >= need * 0.5 && has_own_memory(gpu) && !super::builds::own_env(r) {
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

    /// `reg query <display adapter class> /s` on a PC with an RTX 5090 and an AMD integrated GPU (this PC), cut down.
    const REG_5090_AND_AMD_IGPU: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}
HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0000
    DriverDesc    REG_SZ    Microsoft Basic Display Adapter
    ProviderName    REG_SZ    Microsoft
    MatchingDeviceId    REG_SZ    PCI\CC_0300
    HardwareInformation.MemorySize    REG_DWORD    0x0
HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0001
    DriverDesc    REG_SZ    NVIDIA GeForce RTX 5090
    ProviderName    REG_SZ    NVIDIA
    MatchingDeviceId    REG_SZ    pci\ven_10de&dev_2b85&subsys_53021462
    HardwareInformation.MemorySize    REG_DWORD    0xfff00000
    HardwareInformation.qwMemorySize    REG_QWORD    0x7f5f00000
HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0001\Session
HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0002
    DriverDesc    REG_SZ    AMD Radeon(TM) Graphics
    ProviderName    REG_SZ    Advanced Micro Devices, Inc.
    MatchingDeviceId    REG_SZ    PCI\VEN_1002&DEV_13C0&REV_CB
    HardwareInformation.qwMemorySize    REG_QWORD    0x80000000
    HardwareInformation.MemorySize    REG_DWORD    0x80000000
";

    fn adapter(desc: &str, ven: &str, qw: &str) -> String {
        format!(
            "HKEY_LOCAL_MACHINE\\SYSTEM\\X\\0003\n    DriverDesc    REG_SZ    {desc}\n    MatchingDeviceId    REG_SZ    PCI\\VEN_{ven}&DEV_0001\n    HardwareInformation.qwMemorySize    REG_QWORD    {qw}\n"
        )
    }

    #[test]
    fn reads_discrete_amd_and_intel_gpus_from_the_registry() {
        // NVIDIA is nvidia-smi's (as before), and an integrated GPU is no GPU: here neither counts.
        assert_eq!(parse_windows_adapters(REG_5090_AND_AMD_IGPU), None);
        let rx = adapter("AMD Radeon RX 7900 XTX", "1002", "0x5fe000000");
        assert_eq!(
            parse_windows_adapters(&rx),
            Some(Gpu {
                vendor: "amd".into(),
                name: "AMD Radeon RX 7900 XTX".into(),
                vram_gb: 24.0
            })
        );
        let arc = adapter("Intel(R) Arc(TM) A770 Graphics", "8086", "0x400000000");
        assert_eq!(
            parse_windows_adapters(&arc).map(|g| (g.vendor, g.vram_gb)),
            Some(("intel".into(), 16.0))
        );
        // Integrated ones: Core Ultra's "Arc Graphics" (no model), Intel UHD, an AMD APU with 4 GB set aside.
        for (desc, ven, qw) in [
            ("Intel(R) Arc(TM) Graphics", "8086", "0x100000000"),
            ("Intel(R) UHD Graphics 770", "8086", "0x8000000"),
            ("AMD Radeon(TM) Graphics", "1002", "0x100000000"),
            ("AMD Radeon RX 6400", "1002", "0x80000000"), // under 4 GB: too little to count
        ] {
            assert_eq!(
                parse_windows_adapters(&adapter(desc, ven, qw)),
                None,
                "{desc}"
            );
        }
        // The bigger of two discrete cards; garbage is none.
        let two = format!(
            "{}{}",
            adapter("AMD Radeon RX 6600", "1002", "0x200000000"),
            adapter("AMD Radeon PRO W7900", "1002", "0xc00000000")
        );
        assert_eq!(
            parse_windows_adapters(&two).map(|g| g.name),
            Some("AMD Radeon PRO W7900".into())
        );
        assert_eq!(parse_windows_adapters("ERROR: nothing"), None);
    }

    #[test]
    fn the_backend_follows_the_gpu_and_names_the_platform() {
        let g = |vendor: &str| Gpu {
            vendor: vendor.into(),
            name: "G".into(),
            vram_gb: 16.0,
        };
        assert_eq!(g("nvidia").backend(), "cuda");
        assert_eq!(g("apple").backend(), "mps");
        for v in ["amd", "intel", "none"] {
            assert_eq!(g(v).backend(), "cpu", "{v}");
            // AMD and Intel GPUs run models on the CPU for now, so they are CPU-only platforms.
            assert_eq!(platform_key("windows", &g(v)), "windows-none", "{v}");
            assert_eq!(platform_key("linux", &g(v)), "linux-none", "{v}");
        }
        assert_eq!(platform_key("windows", &g("nvidia")), "windows-nvidia");
        assert_eq!(platform_key("macos", &g("apple")), "mac");
    }

    #[test]
    fn a_macs_gpu_is_its_chip_with_two_thirds_of_the_memory() {
        let g = Gpu::apple("Apple M1 Pro", 32.0).unwrap();
        assert_eq!(
            (g.vendor.as_str(), g.name.as_str(), g.vram_gb),
            ("apple", "Apple M1 Pro", 21.3)
        );
        assert_eq!(g.backend(), "mps");
        // An Intel Mac: PyTorch has no build for it.
        assert_eq!(Gpu::apple("Intel(R) Core(TM) i7-9750H CPU", 16.0), None);
        assert_eq!(Gpu::apple("", 32.0), None);
        assert_eq!(Gpu::apple("Apple M1", 0.0), None);
    }

    #[test]
    fn on_the_cpu_a_recipe_runs_only_where_it_says_so() {
        let cpu: Recipe = serde_json::from_value(json!({
            "id": "x", "name": "X", "kind": "captions", "license": "MIT", "commercial": true, "vramGb": 6, "diskGb": 1,
            "platforms": {"windows-nvidia": "works", "windows-none": "slower", "linux-none": "unsupported"},
            "python": {}, "inputs": [], "output": "captions"
        }))
        .unwrap();
        let amd = Gpu {
            vendor: "amd".into(),
            name: "AMD Radeon RX 7900 XTX".into(),
            vram_gb: 24.0,
        };
        assert_eq!(fit(&cpu, "windows", &Gpu::none()), "cpu");
        // Not tried on the CPU yet (a Hugging Face model of a runner that runs there): it may, so it is offered.
        assert!(runs_on_cpu(Some(&"untested".to_string())));
        assert!(!runs_on_cpu(Some(&"unsupported".to_string())));
        assert!(!runs_on_cpu(None));
        assert_eq!(fit(&cpu, "windows", &amd), "cpu");
        assert_eq!(fit(&cpu, "linux", &Gpu::none()), "unsupported");
        // No entry for the CPU (image and video generation, older recipes): never on the CPU.
        assert_eq!(fit(&r(1.0), "windows", &Gpu::none()), "unsupported");
        let none_ever: Recipe = serde_json::from_value(json!({
            "id": "y", "name": "Y", "kind": "image", "license": "MIT", "commercial": true, "vramGb": 1, "diskGb": 1,
            "platforms": {}, "python": {}, "inputs": [], "output": "image"
        }))
        .unwrap();
        assert_eq!(fit(&none_ever, "windows", &Gpu::none()), "unsupported");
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
        // A Mac has one memory: what does not fit in the models' share has no other to run from.
        let mut mac = r(16.0);
        mac.platforms.insert("mac".into(), "untested".into());
        let of = |ram| fit(&mac, "macos", &Gpu::apple("Apple M1", ram).unwrap());
        assert_eq!((of(32.0), of(18.0)), ("fits", "tooBig"));
        // One that says it needs another amount there is judged by that.
        let mut m = r(4.0);
        m.platforms.insert("mac".into(), "works".into());
        let small = Gpu::apple("Apple M1", 8.0).unwrap();
        assert_eq!((small.vram_gb, fit(&m, "macos", &small)), (5.3, "fits"));
        m.vram_gb_on.insert("mac".into(), 6.0);
        assert_eq!(fit(&m, "macos", &small), "tooBig");
        assert_eq!(fit(&m, "windows", &g(4.0)), "fits");
    }
}
