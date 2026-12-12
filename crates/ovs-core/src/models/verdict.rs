//! The one verdict for a model on this PC (spec: Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md): a status
//! plus every reason behind it. The studio's store cards and the agent's `find_models` show the same thing, and the
//! core's install rules read it.
use std::collections::BTreeMap;

use serde::Serialize;

use super::gpu::platform_key;
use super::sysinfo::SystemInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ready,
    Installable,
    Slow,
    NeedsAccount,
    NotEnoughDisk,
    TooBig,
    UnsupportedHere,
    UnsupportedModel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Verified,
    HuggingFace,
    /// Made to run here by the user's agent (`write_model`).
    Agent,
}

/// What the verdict needs to know about a model.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub source: Source,
    /// The OVS runner that would run it (`None` for a verified recipe with its own adapter).
    pub runner: Option<String>,
    pub vram_gb: f64,
    pub disk_gb: f64,
    /// Recipe platform map (`windows-nvidia` → works | slower | unsupported | untested); empty = no limits known.
    pub platforms: BTreeMap<String, String>,
    pub gated: bool,
    /// The user's Hugging Face account is connected: a gated model is judged like any other.
    pub account: bool,
    pub license: Option<String>,
    pub commercial: Option<bool>,
    pub installed: bool,
    /// OVS can run this kind of model (a recipe, or a runner for it).
    pub supported: bool,
    /// Its download includes Python code that runs on this PC (allowed by the user before install).
    pub remote_code: bool,
    /// Disk the shared Python environment with PyTorch still needs (0 once it is set up).
    pub env_gb: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuReason {
    pub need_gb: f64,
    pub have_gb: f64,
    pub name: String,
    /// `fits`, `tight` (weights partly in system RAM: slower), `tooBig`, or `none` (no usable GPU).
    pub fit: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskReason {
    /// The model plus, on a first install, the Python environment.
    pub need_gb: f64,
    /// The part of `need_gb` that is the Python environment.
    pub env_gb: f64,
    pub free_gb: f64,
    pub enough: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reasons {
    pub gpu: GpuReason,
    pub ram_gb: f64,
    pub disk: DiskReason,
    pub platform: String,
    /// The recipe's word for this platform (`works`, `slower`, `untested`, `unsupported`), or `unknown`.
    pub platform_status: String,
    pub runner: Option<String>,
    pub gated: bool,
    pub license: Option<String>,
    pub commercial: Option<bool>,
    pub verified: bool,
    pub remote_code: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub status: Status,
    pub reasons: Reasons,
}

/// What a recipe needs on this PC: GPU memory and download size. A family recipe needs what the variants this PC
/// would install need (`need_gb` of the family at the quality in `prefs`), not what the recipe's own figures say.
pub fn needs(
    r: &super::recipe::Recipe,
    family: Option<&super::family::Family>,
    s: &SystemInfo,
    prefs: super::variants::Prefs,
) -> (f64, f64) {
    match family {
        Some(f) => {
            let plan = super::variants::install_plan(f, s, prefs);
            (plan.need_gb, plan.disk_gb)
        }
        None => (r.vram_gb, r.disk_gb),
    }
}

/// The status and its reasons. Precedence: ready → unsupportedModel → unsupportedHere → needsAccount → tooBig →
/// notEnoughDisk → slow → installable.
pub fn verdict(c: &Candidate, s: &SystemInfo) -> Verdict {
    let platform = platform_key(&s.os, &s.gpu);
    let platform_status = c
        .platforms
        .get(&platform)
        .cloned()
        .unwrap_or_else(|| "unknown".into());
    let fit = if s.gpu.vendor == "none" {
        "none"
    } else if s.gpu.vram_gb >= c.vram_gb {
        "fits"
    } else if s.gpu.vram_gb >= 0.5 * c.vram_gb && s.ram_gb >= c.vram_gb {
        "tight"
    } else {
        "tooBig"
    };
    let need_disk = c.disk_gb + c.env_gb;
    let disk_ok = s.free_disk_gb >= 1.1 * need_disk;
    let platform_bad = platform_status == "unsupported"
        || (!c.platforms.is_empty() && platform_status == "unknown");
    let status = if c.installed {
        Status::Ready
    } else if !c.supported {
        Status::UnsupportedModel
    } else if fit == "none" || platform_bad {
        Status::UnsupportedHere
    } else if c.gated && !c.account {
        Status::NeedsAccount
    } else if fit == "tooBig" {
        Status::TooBig
    } else if !disk_ok {
        Status::NotEnoughDisk
    } else if fit == "tight" || platform_status == "slower" {
        Status::Slow
    } else {
        Status::Installable
    };
    Verdict {
        status,
        reasons: Reasons {
            gpu: GpuReason {
                need_gb: c.vram_gb,
                have_gb: s.gpu.vram_gb,
                name: s.gpu.name.clone(),
                fit,
            },
            ram_gb: s.ram_gb,
            disk: DiskReason {
                need_gb: need_disk,
                env_gb: c.env_gb,
                free_gb: s.free_disk_gb,
                enough: disk_ok,
            },
            platform,
            platform_status,
            runner: c.runner.clone(),
            gated: c.gated,
            license: c.license.clone(),
            commercial: c.commercial,
            verified: c.source == Source::Verified,
            remote_code: c.remote_code,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::gpu::Gpu;

    fn sys(vram: f64, ram: f64, disk: f64) -> SystemInfo {
        SystemInfo {
            os: "windows".into(),
            gpu: Gpu {
                vendor: "nvidia".into(),
                name: "RTX".into(),
                vram_gb: vram,
            },
            ram_gb: ram,
            free_disk_gb: disk,
        }
    }
    fn cand(vram: f64, disk: f64) -> Candidate {
        Candidate {
            id: "m".into(),
            source: Source::HuggingFace,
            runner: Some("sam-mask".into()),
            vram_gb: vram,
            disk_gb: disk,
            platforms: BTreeMap::new(),
            gated: false,
            account: false,
            license: Some("apache-2.0".into()),
            commercial: Some(true),
            installed: false,
            supported: true,
            remote_code: false,
            env_gb: 0.0,
        }
    }

    #[test]
    fn a_first_install_counts_the_python_environment() {
        // 1 GB of weights plus the 3.5 GB PyTorch environment does not fit in 4 GB.
        let c = Candidate {
            env_gb: 3.5,
            ..cand(8.0, 1.0)
        };
        let v = verdict(&c, &sys(32.0, 64.0, 4.0));
        assert_eq!(v.status, Status::NotEnoughDisk);
        assert_eq!(v.reasons.disk.need_gb, 4.5);
        assert_eq!(v.reasons.disk.env_gb, 3.5);
        // Once the environment is there, the same model fits.
        let v = verdict(&cand(8.0, 1.0), &sys(32.0, 64.0, 4.0));
        assert_eq!(v.status, Status::Installable);
        assert_eq!(v.reasons.disk.need_gb, 1.0);
    }

    #[test]
    fn verdict_table() {
        let s32 = sys(32.0, 64.0, 300.0);
        let row = |c: Candidate, s: &SystemInfo| verdict(&c, s);
        // installed wins over everything
        assert_eq!(
            row(
                Candidate {
                    installed: true,
                    gated: true,
                    account: false,
                    ..cand(99.0, 999.0)
                },
                &s32
            )
            .status,
            Status::Ready
        );
        assert_eq!(
            row(
                Candidate {
                    supported: false,
                    ..cand(1.0, 1.0)
                },
                &s32
            )
            .status,
            Status::UnsupportedModel
        );
        // AMD with a recipe that says so; no GPU at all
        let amd = SystemInfo {
            gpu: Gpu {
                vendor: "amd".into(),
                name: "RX".into(),
                vram_gb: 24.0,
            },
            ..s32.clone()
        };
        let mut p = BTreeMap::new();
        p.insert("windows-nvidia".to_string(), "works".to_string());
        p.insert("windows-amd".to_string(), "unsupported".to_string());
        assert_eq!(
            row(
                Candidate {
                    platforms: p.clone(),
                    ..cand(4.0, 1.0)
                },
                &amd
            )
            .status,
            Status::UnsupportedHere
        );
        let no_gpu = SystemInfo {
            gpu: Gpu::none(),
            ..s32.clone()
        };
        let v = row(cand(4.0, 1.0), &no_gpu);
        assert_eq!(
            (v.status, v.reasons.gpu.fit),
            (Status::UnsupportedHere, "none")
        );
        assert_eq!(
            row(
                Candidate {
                    gated: true,
                    account: false,
                    ..cand(4.0, 1.0)
                },
                &s32
            )
            .status,
            Status::NeedsAccount
        );
        // too big: 40 GB need, 32 GB GPU, 16 GB RAM
        let v = row(cand(40.0, 10.0), &sys(32.0, 16.0, 300.0));
        assert_eq!(
            (v.status, v.reasons.gpu.fit, v.reasons.gpu.need_gb),
            (Status::TooBig, "tooBig", 40.0)
        );
        // tight: 40 GB need, 24 GB GPU, 64 GB RAM → runs slowly
        let v = row(cand(40.0, 10.0), &sys(24.0, 64.0, 300.0));
        assert_eq!((v.status, v.reasons.gpu.fit), (Status::Slow, "tight"));
        // the recipe itself says slower here
        let mut slower = BTreeMap::new();
        slower.insert("windows-nvidia".to_string(), "slower".to_string());
        assert_eq!(
            row(
                Candidate {
                    platforms: slower,
                    ..cand(4.0, 1.0)
                },
                &s32
            )
            .status,
            Status::Slow
        );
        // disk: 33 GB download, 30 GB free
        let v = row(cand(4.0, 33.0), &sys(32.0, 64.0, 30.0));
        assert_eq!(
            (v.status, v.reasons.disk.free_gb, v.reasons.disk.enough),
            (Status::NotEnoughDisk, 30.0, false)
        );
        let v = row(
            Candidate {
                platforms: p,
                ..cand(4.0, 1.0)
            },
            &s32,
        );
        assert_eq!(
            (
                v.status,
                v.reasons.platform.as_str(),
                v.reasons.platform_status.as_str()
            ),
            (Status::Installable, "windows-nvidia", "works")
        );
    }

    #[test]
    fn a_gated_model_is_judged_like_any_other_once_connected() {
        let gated = |account| Candidate {
            gated: true,
            account,
            ..cand(80.0, 10.0)
        };
        let s = sys(8.0, 16.0, 300.0);
        assert_eq!(verdict(&gated(false), &s).status, Status::NeedsAccount);
        let v = verdict(&gated(true), &s);
        assert_eq!(v.status, Status::TooBig);
        // The gate stays on the card.
        assert!(v.reasons.gated);
    }

    #[test]
    fn precedence() {
        // gated and too big: the account is the first thing to fix
        let v = verdict(
            &Candidate {
                gated: true,
                account: false,
                ..cand(80.0, 10.0)
            },
            &sys(8.0, 16.0, 300.0),
        );
        assert_eq!(v.status, Status::NeedsAccount);
        assert_eq!(v.reasons.gpu.fit, "tooBig");
        // too big and no disk: memory first
        assert_eq!(
            verdict(&cand(80.0, 500.0), &sys(8.0, 16.0, 10.0)).status,
            Status::TooBig
        );
        // reasons carry trust and code
        let v = verdict(
            &Candidate {
                remote_code: true,
                ..cand(1.0, 1.0)
            },
            &sys(8.0, 16.0, 300.0),
        );
        assert!(v.reasons.remote_code && !v.reasons.verified);
    }
}
