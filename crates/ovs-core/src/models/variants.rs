//! Picking each part's variant for this PC and the quality setting (spec 2026-12-09-model-engine-design.md).
//! Pure: no I/O. The installer calls [`pick_install`]; each run calls [`pick_run`] with what is installed.
use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::family::{Family, Precision, Role, Variant};
use super::recipe::ModelFiles;
use super::sysinfo::SystemInfo;
use super::verdict::RamReason;

const EPS: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Best,
    #[default]
    Balanced,
    Fastest,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budget {
    pub vram_gb: f64,
    pub ram_gb: f64,
}

/// GPU memory a pick leaves free: CUDA's own context and fragmentation (an 8.0 GB part does not fit an 8 GB card).
pub const VRAM_MARGIN_GB: f64 = 1.0;
/// GPU memory the desktop and other apps usually hold (the screen, a browser): taken off a card planned for ahead.
pub const DESKTOP_ALLOWANCE_GB: f64 = 0.8;

/// The GPU memory a pick plans with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Vram {
    /// Planning ahead (the install, the store's verdict): a card of this size, the desktop's share taken.
    Card(f64),
    /// A run now: the GPU's free memory plus what the engine itself holds (it moves its own parts).
    FreeNow { free_gb: f64, held_gb: f64 },
}

/// The one budget rule: what `v` has, less [`VRAM_MARGIN_GB`] (and a card less [`DESKTOP_ALLOWANCE_GB`]).
pub fn vram_budget(v: Vram) -> f64 {
    let have = match v {
        Vram::Card(card_gb) => card_gb - DESKTOP_ALLOWANCE_GB,
        Vram::FreeNow { free_gb, held_gb } => free_gb + held_gb,
    };
    (have - VRAM_MARGIN_GB).max(0.0)
}

/// The card a budget of `budget_gb` needs: the inverse of [`vram_budget`] for [`Vram::Card`].
pub fn card_for(budget_gb: f64) -> f64 {
    budget_gb + VRAM_MARGIN_GB + DESKTOP_ALLOWANCE_GB
}

/// What a Mac keeps for macOS and its programs when a model's parts fill its one memory from both sides.
const MAC_SPARE_GB: f64 = 6.0;

/// Why no pick could be made.
#[derive(Debug, Clone, PartialEq)]
pub enum PickError {
    /// A part has no variant installed (an install from before families, or a damaged record).
    NotInstalled(String),
    /// What does not fit on the GPU does not fit the RAM models may use either.
    NoRoom(String),
}

impl std::fmt::Display for PickError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PickError::NotInstalled(s) | PickError::NoRoom(s) => f.write_str(s),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    Gpu,
    RamThenGpu,
    Offload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chosen {
    pub variant: String,
    pub place: Place,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunPick {
    pub parts: BTreeMap<String, Chosen>,
    pub slow: bool,
}

/// One part's allowed variants (best rank first) and where it stands.
#[derive(Clone)]
struct Slot<'a> {
    name: &'a str,
    role: Role,
    allowed: Vec<&'a Variant>,
    at: usize,
}

impl Slot<'_> {
    fn vram(&self) -> f64 {
        self.allowed[self.at].vram_gb
    }
}

/// GPU memory a run keeps free to compute in (activations, attention, the decoder's tiles) when every part sits on the
/// GPU: a tenth of the budget, at least 2 GB. A set that leaves less is placed as if it did not fit (parts park).
pub fn compute_reserve(budget_gb: f64) -> f64 {
    (budget_gb * 0.1).max(2.0)
}

/// Every part on the GPU at once with [`compute_reserve`] left over.
fn all_fit(total: f64, b: Budget) -> bool {
    fits(total + compute_reserve(b.vram_gb), b.vram_gb)
}

fn fits(need: f64, have: f64) -> bool {
    need <= have + EPS
}

/// `f` with the variants a GPU of `backend` can compute: Apple's have no fp8 (torch cannot even unpack it there), so its
/// bf16 or a GGUF is picked in its place. A part with nothing else keeps it.
pub fn on<'a>(f: &'a Family, backend: &str) -> Cow<'a, Family> {
    let fp8 = |v: &Variant| v.precision == Precision::Fp8;
    if backend != "mps" || !f.parts.values().any(|p| p.variants.iter().any(fp8)) {
        return Cow::Borrowed(f);
    }
    let mut f = f.clone();
    for p in f.parts.values_mut() {
        if !p.variants.iter().all(fp8) {
            p.variants.retain(|v| !fp8(v));
        }
    }
    Cow::Owned(f)
}

/// `installed`: part -> variant ids present; `None` means every variant counts (install time).
fn slots<'a>(
    f: &'a Family,
    installed: Option<&BTreeMap<String, Vec<String>>>,
    q: Quality,
) -> Result<Vec<Slot<'a>>, PickError> {
    let mut out = Vec::new();
    for (name, part) in &f.parts {
        let mut allowed: Vec<&Variant> = part
            .variants
            .iter()
            .filter(|v| {
                installed.is_none_or(|m| m.get(name).is_some_and(|ids| ids.contains(&v.id)))
            })
            .collect();
        if allowed.is_empty() {
            return Err(PickError::NotInstalled(format!(
                "{name}: no variant installed"
            )));
        }
        allowed.sort_by_key(|v| v.precision.rank());
        if q == Quality::Best
            && allowed
                .iter()
                .any(|v| v.precision.rank() <= Precision::Q8.rank())
        {
            allowed.retain(|v| v.precision.rank() <= Precision::Q8.rank());
        }
        // Fastest: the denoiser runs every step, so it starts at the smallest format the GPU multiplies as stored: fp8
        // (or int8 the engine makes from it at load), else fp16/bf16. A GGUF, though smaller, is unpacked on every step;
        // the denoiser steps down to one only when none of those fits. Other parts run once per prompt or clip: the
        // smallest loads fastest. `allowed` is in rank order, so the last native one is the smallest.
        let native = allowed
            .iter()
            .rposition(|v| v.precision.rank() <= Precision::Fp8.rank());
        let at = if q == Quality::Fastest && part.role == Role::Denoiser && native.is_some() {
            native.unwrap_or(0)
        } else if q == Quality::Fastest {
            let mut best = 0;
            for (i, v) in allowed.iter().enumerate() {
                if v.vram_gb < allowed[best].vram_gb {
                    best = i;
                }
            }
            best
        } else {
            0
        };
        out.push(Slot {
            name,
            role: part.role,
            allowed,
            at,
        });
    }
    Ok(out)
}

/// Step the part with the largest VRAM that can go to a later allowed variant needing less. Decoders never step.
fn step(s: &mut [Slot]) -> bool {
    let mut pick: Option<(usize, usize)> = None;
    for (i, slot) in s.iter().enumerate() {
        if slot.role == Role::Decoder {
            continue;
        }
        let cur = slot.vram();
        let Some(next) =
            (slot.at + 1..slot.allowed.len()).find(|&j| slot.allowed[j].vram_gb < cur - EPS)
        else {
            continue;
        };
        if pick.is_none_or(|(p, _)| cur > s[p].vram() + EPS) {
            pick = Some((i, next));
        }
    }
    match pick {
        Some((i, next)) => {
            s[i].at = next;
            true
        }
        None => false,
    }
}

fn largest_encoder(s: &[Slot]) -> f64 {
    s.iter()
        .filter(|x| x.role == Role::Encoder)
        .map(|x| x.vram())
        .fold(0.0, f64::max)
}

fn rest_total(s: &[Slot]) -> f64 {
    s.iter()
        .filter(|x| x.role != Role::Encoder)
        .map(|x| x.vram())
        .sum()
}

/// The variants with every part on the GPU at once, stepping down from `s`; `None` when no smaller versions get there.
fn all_on_gpu<'a>(s: &[Slot<'a>], b: Budget) -> Option<Vec<Slot<'a>>> {
    let mut c = s.to_vec();
    loop {
        if all_fit(c.iter().map(|x| x.vram()).sum(), b) {
            return Some(c);
        }
        if !step(&mut c) {
            return None;
        }
    }
}

/// The parts that wait in RAM have no room there.
struct NoRoom {
    need_gb: f64,
    why: String,
}

/// The pick for budget `b`; with it, why it cannot run when the parts that wait in or stream from RAM do not fit the RAM
/// models may use either (the variants are then the smallest the rule steps to).
/// Below Best, a set that is all on the GPU wins over a bigger one that parks or offloads parts in RAM: parked parts
/// fill RAM, and with another model loaded the PC runs out (the user, 2026-12-14: versions that fit this GPU). Only
/// when no smaller versions fit does it park the encoders, then offload.
fn solve(mut s: Vec<Slot>, b: Budget, q: Quality) -> (RunPick, Option<NoRoom>) {
    if q != Quality::Best
        && let Some(c) = all_on_gpu(&s, b)
    {
        return (finish(&c, |_| Place::Gpu, false), None);
    }
    loop {
        let total: f64 = s.iter().map(|x| x.vram()).sum();
        if all_fit(total, b) {
            return (finish(&s, |_| Place::Gpu, false), None);
        }
        let enc_ram: f64 = s
            .iter()
            .filter(|x| x.role == Role::Encoder)
            .map(|x| x.vram())
            .sum();
        if fits(largest_encoder(&s), b.vram_gb)
            && fits(rest_total(&s), b.vram_gb)
            && fits(enc_ram, b.ram_gb)
        {
            let pick = finish(
                &s,
                |x| {
                    if x.role == Role::Encoder {
                        Place::RamThenGpu
                    } else {
                        Place::Gpu
                    }
                },
                false,
            );
            return (pick, None);
        }
        if !step(&mut s) {
            let enc_fits = fits(largest_encoder(&s), b.vram_gb);
            let pick = finish(
                &s,
                |x| match x.role {
                    Role::Denoiser => Place::Offload,
                    Role::Encoder if enc_fits => Place::RamThenGpu,
                    Role::Encoder => Place::Offload,
                    _ => Place::Gpu,
                },
                true,
            );
            // Parked and offloaded parts live in RAM.
            let in_ram: Vec<&Slot> = s
                .iter()
                .filter(|x| pick.parts[x.name].place != Place::Gpu)
                .collect();
            let need: f64 = in_ram.iter().map(|x| x.vram()).sum();
            let why = (!fits(need, b.ram_gb)).then(|| {
                let names: Vec<&str> = in_ram.iter().map(|x| x.name).collect();
                NoRoom {
                    need_gb: need,
                    why: format!(
                        "not enough memory: {} must wait in system RAM ({need:.1} GB) and models may use {:.1} GB of it",
                        names.join(" and "),
                        b.ram_gb
                    ),
                }
            });
            return (pick, why);
        }
    }
}

fn finish(s: &[Slot], place: impl Fn(&Slot) -> Place, slow: bool) -> RunPick {
    RunPick {
        parts: s
            .iter()
            .map(|x| {
                (
                    x.name.to_string(),
                    Chosen {
                        variant: x.allowed[x.at].id.clone(),
                        place: place(x),
                    },
                )
            })
            .collect(),
        slow,
    }
}

/// The variant to download for each part (part -> variant id). When even the smallest do not fit GPU and RAM, those
/// smallest (what a run tries; [`pick_run`] then says what does not fit).
/// Precondition: every part has at least one variant (`load_families` rejects a family that does not); a part
/// without one gives an empty map.
pub fn pick_install(f: &Family, b: Budget, q: Quality) -> BTreeMap<String, String> {
    debug_assert!(f.parts.values().all(|p| !p.variants.is_empty()));
    let Ok(s) = slots(f, None, q) else {
        return BTreeMap::new();
    };
    solve(s, b, q)
        .0
        .parts
        .into_iter()
        .map(|(k, c)| (k, c.variant))
        .collect()
}

/// The variant and place for each part among those installed; `Err` names a part with none installed, or the parts
/// that fit neither the GPU nor the RAM models may use.
pub fn pick_run(
    f: &Family,
    installed: &BTreeMap<String, Vec<String>>,
    b: Budget,
    q: Quality,
) -> Result<RunPick, PickError> {
    match solve(slots(f, Some(installed), q)?, b, q) {
        (pick, None) => Ok(pick),
        (_, Some(e)) => Err(PickError::NoRoom(e.why)),
    }
}

/// The smallest GPU budget (see [`vram_budget`]) the family runs in at this quality without offloading.
/// Precondition: every part has at least one variant (`load_families` rejects a family that does not); a part
/// without one gives 0.0.
pub fn need_gb(f: &Family, q: Quality) -> f64 {
    debug_assert!(f.parts.values().all(|p| !p.variants.is_empty()));
    let Ok(mut s) = slots(f, None, q) else {
        return 0.0;
    };
    let req = |s: &[Slot]| {
        let total: f64 = s.iter().map(|x| x.vram()).sum();
        largest_encoder(s).max(rest_total(s)).min(total)
    };
    let mut need = req(&s);
    while step(&mut s) {
        need = need.min(req(&s));
    }
    need
}

/// What the user chose that shapes a pick: the quality, and the share of system RAM models may use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prefs {
    pub quality: Quality,
    pub ram_share: f64,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            quality: Quality::default(),
            ram_share: crate::settings::DEFAULT_RAM_SHARE,
        }
    }
}

impl From<&crate::settings::Settings> for Prefs {
    fn from(s: &crate::settings::Settings) -> Self {
        Prefs {
            quality: s.model_quality,
            ram_share: s.engine_ram_share,
        }
    }
}

/// What installing a family on this PC takes: the variants picked, the files to fetch and their size.
#[derive(Debug, Clone, PartialEq)]
pub struct InstallPlan {
    /// Part -> picked variant id.
    pub picks: BTreeMap<String, String>,
    /// Exactly what the picked variants' `files` say (identical lists once; the same repository and commit in one entry).
    pub files: Vec<ModelFiles>,
    /// Download size of the picked variants (a variant that shares files with another counts them once).
    pub disk_gb: f64,
    /// The smallest card the family runs on at this quality without offloading: [`need_gb`] as a card ([`card_for`]).
    pub need_gb: f64,
    /// Why no run of it would start, on this card, for want of RAM.
    pub ram: Option<RamReason>,
}

/// The variants to install for `sys`'s GPU and RAM at the user's `prefs`, and what that downloads. Planned with the
/// card's budget ([`vram_budget`] of [`Vram::Card`]), as a run on it will find the GPU.
pub fn install_plan(f: &Family, sys: &SystemInfo, prefs: Prefs) -> InstallPlan {
    let f = &*on(f, sys.gpu.backend());
    let q = prefs.quality;
    let b = Budget {
        vram_gb: vram_budget(Vram::Card(sys.gpu.vram_gb)),
        ram_gb: sys.ram_gb * prefs.ram_share,
    };
    let picks = pick_install(f, b, q);
    // The most the settings offer ("More").
    let most = crate::settings::RAM_SHARE_CHOICES
        .into_iter()
        .fold(prefs.ram_share, f64::max);
    let more = Budget {
        ram_gb: sys.ram_gb * most,
        ..b
    };
    let ram = waits(f, b, q).map(|need_gb| {
        // With More another split may do, with less in RAM than the smallest set would take: its number goes with the advice.
        let then = split_with(f, more, q).filter(|s| {
            super::gpu::has_own_memory(&sys.gpu)
                || s.on_gpu_gb + s.in_ram_gb <= sys.ram_gb - MAC_SPARE_GB
        });
        RamReason {
            need_gb: then.as_ref().map_or(need_gb, |s| s.in_ram_gb),
            may_gb: b.ram_gb,
            enough_with_more: then.is_some(),
        }
    });
    let mut seen: Vec<&ModelFiles> = Vec::new();
    let mut disk_gb = 0.0;
    let mut files = Vec::new();
    for (part, id) in &picks {
        let Some(v) = f
            .parts
            .get(part)
            .and_then(|p| p.variants.iter().find(|v| &v.id == id))
        else {
            continue;
        };
        if !seen.contains(&&v.files) {
            seen.push(&v.files);
            disk_gb += v.disk_gb;
            files.push(v.files.clone());
        }
    }
    InstallPlan {
        picks,
        files,
        disk_gb,
        need_gb: card_for(need_gb(f, q)),
        ram,
    }
}

/// The GB that would have to wait in RAM and have no room there: a run with `b` would not start. `None`: it would.
fn waits(f: &Family, b: Budget, q: Quality) -> Option<f64> {
    solve(slots(f, None, q).ok()?, b, q).1.map(|e| e.need_gb)
}

/// What a pick keeps on the GPU and what waits in or streams from RAM.
struct Split {
    on_gpu_gb: f64,
    in_ram_gb: f64,
}

/// How the pick for `b` lies in memory; `None`: it would not start.
fn split_with(f: &Family, b: Budget, q: Quality) -> Option<Split> {
    let (pick, None) = solve(slots(f, None, q).ok()?, b, q) else {
        return None;
    };
    let mut split = Split {
        on_gpu_gb: 0.0,
        in_ram_gb: 0.0,
    };
    for (part, chosen) in &pick.parts {
        let v = f.parts[part]
            .variants
            .iter()
            .find(|v| v.id == chosen.variant)?;
        let side = if chosen.place == Place::Gpu {
            &mut split.on_gpu_gb
        } else {
            &mut split.in_ram_gb
        };
        *side += v.vram_gb;
    }
    Some(split)
}

/// `list` with each repository and commit once: its `allow` patterns joined (empty `allow` = all files).
pub fn merge_files(list: impl IntoIterator<Item = ModelFiles>) -> Vec<ModelFiles> {
    let mut out: Vec<ModelFiles> = Vec::new();
    for f in list {
        match out
            .iter_mut()
            .find(|o| o.repo == f.repo && o.revision == f.revision)
        {
            None => out.push(f),
            Some(o) => {
                o.gated |= f.gated;
                o.sha256.extend(f.sha256);
                if o.allow.is_empty() {
                } else if f.allow.is_empty() {
                    o.allow.clear();
                } else {
                    for a in f.allow {
                        if !o.allow.contains(&a) {
                            o.allow.push(a);
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::family::Part;

    fn var(id: &str, p: Precision, vram: f64) -> Variant {
        Variant {
            id: id.into(),
            precision: p,
            format: "safetensors".into(),
            files: ModelFiles {
                repo: "a/b".into(),
                allow: vec![],
                revision: None,
                gated: false,
                sha256: BTreeMap::new(),
            },
            file: None,
            vram_gb: vram,
            disk_gb: vram,
        }
    }

    fn family() -> Family {
        let mut parts = BTreeMap::new();
        parts.insert(
            "text_encoder".to_string(),
            Part {
                role: Role::Encoder,
                precision: None,
                variants: vec![
                    var("bf16", Precision::Bf16, 8.0),
                    var("fp8", Precision::Fp8, 4.0),
                ],
            },
        );
        parts.insert(
            "transformer".to_string(),
            Part {
                role: Role::Denoiser,
                precision: None,
                variants: vec![
                    var("bf16", Precision::Bf16, 12.5),
                    var("fp8", Precision::Fp8, 6.3),
                    var("q8", Precision::Q8, 6.8),
                    var("q4", Precision::Q4, 4.2),
                ],
            },
        );
        parts.insert(
            "vae".to_string(),
            Part {
                role: Role::Decoder,
                precision: None,
                variants: vec![var("bf16", Precision::Bf16, 0.4)],
            },
        );
        Family {
            id: "demo".into(),
            name: "Demo".into(),
            parts,
            packages: vec![],
            pipeline: None,
            task: None,
            addons: None,
            generated: false,
            rules: None,
            dir: Default::default(),
        }
    }

    fn b(vram: f64) -> Budget {
        Budget {
            vram_gb: vram,
            ram_gb: 64.0,
        }
    }

    fn at(r: &RunPick, part: &str) -> (String, Place) {
        let c = &r.parts[part];
        (c.variant.clone(), c.place)
    }

    fn all_installed(f: &Family) -> BTreeMap<String, Vec<String>> {
        f.parts
            .iter()
            .map(|(k, p)| (k.clone(), p.variants.iter().map(|v| v.id.clone()).collect()))
            .collect()
    }

    #[test]
    fn balanced_on_32_gb_keeps_everything_bf16_on_the_gpu() {
        let f = family();
        let r = pick_run(&f, &all_installed(&f), b(32.0), Quality::Balanced).unwrap();
        for p in ["text_encoder", "transformer", "vae"] {
            assert_eq!(at(&r, p), ("bf16".to_string(), Place::Gpu));
        }
        assert!(!r.slow);
    }

    #[test]
    fn balanced_on_8_gb_parks_the_encoder_before_going_below_fp8() {
        let f = family();
        let r = pick_run(&f, &all_installed(&f), b(8.0), Quality::Balanced).unwrap();
        assert_eq!(at(&r, "transformer"), ("fp8".to_string(), Place::Gpu));
        assert_eq!(
            at(&r, "text_encoder"),
            ("bf16".to_string(), Place::RamThenGpu)
        );
        assert_eq!(at(&r, "vae").1, Place::Gpu);
        assert!(!r.slow);
    }

    #[test]
    fn balanced_on_6_gb_goes_to_q4_and_an_fp8_encoder() {
        let f = family();
        let r = pick_run(&f, &all_installed(&f), b(6.0), Quality::Balanced).unwrap();
        assert_eq!(at(&r, "transformer"), ("q4".to_string(), Place::Gpu));
        assert_eq!(
            at(&r, "text_encoder"),
            ("fp8".to_string(), Place::RamThenGpu)
        );
        assert!(!r.slow);
    }

    #[test]
    fn best_on_6_gb_never_goes_below_q8_and_offloads() {
        let f = family();
        let r = pick_run(&f, &all_installed(&f), b(6.0), Quality::Best).unwrap();
        assert_eq!(at(&r, "transformer"), ("fp8".to_string(), Place::Offload));
        assert_eq!(
            at(&r, "text_encoder"),
            ("fp8".to_string(), Place::RamThenGpu)
        );
        assert!(r.slow);
    }

    /// An image-edit model whose bf16 text encoder (16.5 GB) and Q8 transformer (22 GB) never fit a 32 GB card
    /// together: parking the encoder in RAM made it fit on paper, but with another model loaded the PC ran out of RAM
    /// (the user, 2026-12-14: take the versions that fit this GPU). Balanced now steps the transformer down until every
    /// part is on the GPU at once, and parks only when no smaller version gets there; Best keeps its quality floor.
    fn big_edit_model() -> Family {
        let mut f = family();
        f.parts.get_mut("text_encoder").unwrap().variants =
            vec![var("bf16", Precision::Bf16, 16.5)];
        f.parts.get_mut("transformer").unwrap().variants = vec![
            var("q8", Precision::Q8, 22.0),
            var("q6", Precision::Q6, 18.0),
            var("q4", Precision::Q4, 12.8),
        ];
        f.parts.get_mut("vae").unwrap().variants = vec![var("bf16", Precision::Bf16, 0.25)];
        f
    }

    #[test]
    fn balanced_steps_down_until_everything_fits_on_the_gpu_before_parking() {
        // With a 4-bit text encoder listed too, every part fits on the GPU with room left to compute.
        let mut f = big_edit_model();
        f.parts
            .get_mut("text_encoder")
            .unwrap()
            .variants
            .push(var("q4", Precision::Q4, 5.0));
        let r = pick_run(&f, &all_installed(&f), b(30.2), Quality::Balanced).unwrap();
        assert_eq!(at(&r, "transformer"), ("q4".to_string(), Place::Gpu));
        assert_eq!(at(&r, "text_encoder"), ("q4".to_string(), Place::Gpu));
        assert!(!r.slow);
        let plan = pick_install(&f, b(30.2), Quality::Balanced);
        assert_eq!(plan["text_encoder"], "q4");
    }

    /// The Q4 transformer and the bf16 encoder (29.55 GB) squeeze into a 30.2 GB budget but leave nothing to compute
    /// in: a 20-step edit then took 313 s (2026-12-14). A set that fills the card is not "on the GPU".
    #[test]
    fn a_set_that_fills_the_card_leaves_no_room_to_compute_so_it_parks() {
        let f = big_edit_model();
        let r = pick_run(&f, &all_installed(&f), b(30.2), Quality::Balanced).unwrap();
        assert_eq!(at(&r, "text_encoder").1, Place::RamThenGpu);
        assert!(compute_reserve(30.2) >= 2.0);
    }

    #[test]
    fn best_keeps_its_quality_and_parks_the_encoder() {
        let f = big_edit_model();
        let r = pick_run(&f, &all_installed(&f), b(30.2), Quality::Best).unwrap();
        assert_eq!(at(&r, "transformer"), ("q8".to_string(), Place::Gpu));
        assert_eq!(
            at(&r, "text_encoder"),
            ("bf16".to_string(), Place::RamThenGpu)
        );
    }

    #[test]
    fn fastest_takes_fp8_over_a_smaller_gguf_when_fp8_fits() {
        // The denoiser runs every step: fp8 multiplies on the GPU (or is made int8 at load), a GGUF is unpacked on every
        // step, so the smaller GGUF is the slower one (spec 2026-12-19-model-speed-design.md in ovs-dev). Encoders run
        // once per prompt: the smallest still loads fastest.
        let f = family();
        let r = pick_run(&f, &all_installed(&f), b(32.0), Quality::Fastest).unwrap();
        assert_eq!(at(&r, "transformer"), ("fp8".to_string(), Place::Gpu));
        assert_eq!(at(&r, "text_encoder"), ("fp8".to_string(), Place::Gpu));
        assert_eq!(at(&r, "vae").1, Place::Gpu);
    }

    #[test]
    fn fastest_without_fp8_takes_bf16_over_a_smaller_gguf_when_it_fits() {
        // An RTX 30 install, or a model with no fp8: bf16 multiplies on the GPU as it is, a GGUF is unpacked every step.
        let f = family();
        let mut inst = all_installed(&f);
        inst.insert(
            "transformer".to_string(),
            vec!["bf16".to_string(), "q8".to_string(), "q4".to_string()],
        );
        let r = pick_run(&f, &inst, b(32.0), Quality::Fastest).unwrap();
        assert_eq!(at(&r, "transformer"), ("bf16".to_string(), Place::Gpu));
        // and steps down to a GGUF only when bf16 does not fit
        let r = pick_run(&f, &inst, b(6.2), Quality::Fastest).unwrap();
        assert_eq!(at(&r, "transformer").0, "q4");
    }

    #[test]
    fn fastest_goes_to_gguf_when_no_native_format_fits() {
        let f = family();
        // 6.2 GB of an 8 GB card: fp8 (6.3) does not fit beside the decoder, the q4 does.
        let r = pick_run(&f, &all_installed(&f), b(6.2), Quality::Fastest).unwrap();
        assert_eq!(at(&r, "transformer").0, "q4");
    }

    #[test]
    fn run_uses_only_installed_variants() {
        let f = family();
        let inst: BTreeMap<String, Vec<String>> = f
            .parts
            .keys()
            .map(|k| (k.clone(), vec!["bf16".to_string()]))
            .collect();
        let r = pick_run(&f, &inst, b(8.0), Quality::Balanced).unwrap();
        assert_eq!(at(&r, "transformer"), ("bf16".to_string(), Place::Offload));
        assert_eq!(at(&r, "text_encoder").1, Place::RamThenGpu);
        assert!(r.slow);
    }

    #[test]
    fn a_part_with_nothing_installed_is_an_error() {
        let f = family();
        let mut inst = all_installed(&f);
        inst.remove("transformer");
        let e = pick_run(&f, &inst, b(8.0), Quality::Balanced).unwrap_err();
        assert!(
            matches!(&e, PickError::NotInstalled(s) if s.contains("transformer")),
            "{e}"
        );
    }

    #[test]
    fn one_budget_rule_ahead_and_now() {
        // Ahead: the card less the desktop's share and the margin.
        assert!((vram_budget(Vram::Card(8.0)) - 6.2).abs() < 1e-9);
        // Now: free memory plus what the engine holds, less the margin.
        let now = Vram::FreeNow {
            free_gb: 3.3,
            held_gb: 14.7,
        };
        assert!((vram_budget(now) - 17.0).abs() < 1e-9);
        assert_eq!(vram_budget(Vram::Card(1.0)), 0.0);
        // The store's need is a card, and that card's budget runs the family without offloading.
        let f = family();
        for q in [Quality::Best, Quality::Balanced, Quality::Fastest] {
            let card = install_plan(
                &f,
                &pc(32.0, 64.0),
                Prefs {
                    quality: q,
                    ..Prefs::default()
                },
            )
            .need_gb;
            let r = pick_run(&f, &all_installed(&f), b(vram_budget(Vram::Card(card))), q).unwrap();
            assert!(!r.slow, "{q:?}: {r:?}");
            assert!(
                r.parts.values().all(|c| c.place != Place::Offload),
                "{q:?}: {r:?}"
            );
        }
    }

    #[test]
    fn install_picks_by_gpu() {
        let f = family();
        let p = pick_install(&f, b(32.0), Quality::Balanced);
        assert!(p.values().all(|v| v == "bf16"), "{p:?}");
        let p = pick_install(&f, b(8.0), Quality::Balanced);
        assert_eq!(p["transformer"], "fp8");
        let p = pick_install(&f, b(6.0), Quality::Balanced);
        assert_eq!(p["transformer"], "q4");
        assert_eq!(p["text_encoder"], "fp8");
    }

    #[test]
    fn need_is_the_smallest_that_runs_without_offload() {
        let f = family();
        assert!((need_gb(&f, Quality::Balanced) - 4.6).abs() < 1e-9);
    }

    #[test]
    fn a_decoder_with_several_variants_never_steps_down() {
        let mut f = family();
        f.parts
            .get_mut("vae")
            .unwrap()
            .variants
            .push(var("q4", Precision::Q4, 0.2));
        let r = pick_run(&f, &all_installed(&f), b(6.0), Quality::Balanced).unwrap();
        assert_eq!(at(&r, "vae"), ("bf16".to_string(), Place::Gpu));
        assert_eq!(at(&r, "transformer").0, "q4");
        assert_eq!(pick_install(&f, b(6.0), Quality::Balanced)["vae"], "bf16");
    }

    #[test]
    fn ram_can_be_the_limit_so_the_solver_steps_instead_of_parking() {
        let f = family();
        let inst = all_installed(&f);
        let roomy = pick_run(&f, &inst, b(8.0), Quality::Balanced).unwrap();
        assert_eq!(
            at(&roomy, "text_encoder"),
            ("bf16".to_string(), Place::RamThenGpu)
        );
        let tight = Budget {
            vram_gb: 8.0,
            ram_gb: 4.0,
        };
        let r = pick_run(&f, &inst, tight, Quality::Balanced).unwrap();
        assert_eq!(
            at(&r, "text_encoder"),
            ("fp8".to_string(), Place::RamThenGpu)
        );
        assert_eq!(at(&r, "transformer"), ("fp8".to_string(), Place::Gpu));
        assert!(!r.slow);
    }

    #[test]
    fn install_at_best_never_picks_below_q8() {
        let f = family();
        let p = pick_install(&f, b(6.0), Quality::Best);
        assert_eq!(p["transformer"], "fp8");
        assert_eq!(p["text_encoder"], "fp8");
        assert_eq!(p["vae"], "bf16");
    }

    #[test]
    fn need_at_best_and_fastest() {
        let f = family();
        // Best: transformer stops at fp8 6.3 (q8 6.8 is bigger, q4 dropped), encoder fp8 4.0: max(4.0, 6.3 + 0.4) = 6.7.
        assert!((need_gb(&f, Quality::Best) - 6.7).abs() < 1e-9);
        // Fastest starts at the smallest: encoder fp8 4.0, q4 4.2 + vae 0.4 = 4.6, nothing smaller to step to.
        assert!((need_gb(&f, Quality::Fastest) - 4.6).abs() < 1e-9);
    }

    fn pc(vram: f64, ram: f64) -> SystemInfo {
        SystemInfo {
            os: "windows".into(),
            gpu: crate::models::gpu::Gpu {
                vendor: "nvidia".into(),
                name: "RTX".into(),
                vram_gb: vram,
            },
            ram_gb: ram,
            free_disk_gb: 300.0,
        }
    }

    #[test]
    fn installing_plans_with_the_card_less_the_margin_and_the_desktops_share() {
        let f = family();
        // An 8 GB card plans with 8 - 1.0 - 0.8 = 6.2 GB: the encoder steps to fp8 (4.0) and the transformer below
        // fp8 (6.3 + 0.4 VAE = 6.7 > 6.2), past q8 (6.8, bigger) to q4 (4.2 + 0.4 = 4.6). The whole card (8 GB) would
        // pick the fp8 transformer and the bf16 encoder, which a run on a real card (desktop and CUDA holding ~1.8 GB)
        // can only offload.
        let plan = install_plan(&f, &pc(8.0, 32.0), Prefs::default());
        assert_eq!(plan.picks["transformer"], "q4", "{plan:?}");
        assert_eq!(plan.picks["text_encoder"], "fp8", "{plan:?}");
        // The card it needs: the smallest budget that runs without offloading (4.6) plus the same 1.8 GB.
        assert!((plan.need_gb - 6.4).abs() < 1e-9, "{plan:?}");
    }

    /// What a run would refuse is known before the download.
    #[test]
    fn a_plan_says_when_what_waits_in_ram_has_no_room_there() {
        let f = family();
        // 5.5 GB card: 3.7 GB to plan with. The fp8 encoder (4.0) and the q4 transformer (4.2) both wait in RAM: 8.2 GB.
        let plan = |ram| install_plan(&f, &pc(5.5, ram), Prefs::default());
        assert_eq!(plan(32.0).ram, None);
        let short = plan(12.0).ram.unwrap();
        assert!((short.need_gb - 8.2).abs() < 1e-9, "{short:?}");
        assert_eq!((short.may_gb, short.enough_with_more), (6.0, true));
        assert!(!plan(8.0).ram.unwrap().enough_with_more);
        // It agrees with the run.
        for ram in [8.0, 12.0, 16.0, 17.0, 32.0] {
            let b = Budget {
                vram_gb: vram_budget(Vram::Card(5.5)),
                ram_gb: ram * 0.5,
            };
            let run = pick_run(&f, &all_installed(&f), b, Quality::default());
            assert_eq!(run.is_err(), plan(ram).ram.is_some(), "{ram}");
        }
    }

    /// Qwen-Image on a 24 GB card with 32 GB of RAM: at the smallest, encoder and transformer both wait in RAM (30.7 GB);
    /// with More the encoder alone does, and the transformer is on the card.
    fn waits_with_its_encoder_alone() -> Family {
        let mut f = family();
        f.parts.get_mut("text_encoder").unwrap().variants =
            vec![var("bf16", Precision::Bf16, 16.6)];
        f.parts.get_mut("transformer").unwrap().variants = vec![
            var("q6", Precision::Q6, 18.9),
            var("q4", Precision::Q4, 14.1),
        ];
        f
    }

    #[test]
    fn the_advice_to_give_models_more_ram_names_what_waits_then() {
        let f = waits_with_its_encoder_alone();
        let short = install_plan(&f, &pc(24.0, 32.0), Prefs::default())
            .ram
            .unwrap();
        assert_eq!((short.may_gb, short.enough_with_more), (16.0, true));
        assert!(
            (short.need_gb - 16.6).abs() < 1e-9,
            "More is 24 GB: {short:?}"
        );
        // Where More does not do, what the smallest takes.
        let short = install_plan(&f, &pc(24.0, 20.0), Prefs::default())
            .ram
            .unwrap();
        assert!(!short.enough_with_more && short.need_gb > 30.0, "{short:?}");
    }

    /// A Mac's GPU works in the same memory: parts on it and parts that wait must fit the Mac together.
    #[test]
    fn a_mac_is_told_to_give_more_only_when_the_whole_fits_its_memory() {
        let f = waits_with_its_encoder_alone();
        let plan = |gpu, ram, ram_share| {
            let mut mac = pc(gpu, ram);
            mac.gpu.vendor = "apple".into();
            let quality = Quality::default();
            install_plan(&f, &mac, Prefs { quality, ram_share })
                .ram
                .unwrap()
        };
        // 18.9 and 16.6 GB on a Mac with 32.
        let short = plan(24.0, 32.0, 0.5);
        assert!(!short.enough_with_more && short.need_gb > 30.0, "{short:?}");
        assert!(plan(32.0, 48.0, 0.25).enough_with_more);
    }

    /// Apple's GPUs have no fp8: torch stops at the first layer ("Trying to convert Float8_e4m3fn to the MPS backend").
    #[test]
    fn a_mac_gets_no_fp8() {
        let f = family();
        let mut mac = pc(21.3, 32.0);
        mac.gpu.vendor = "apple".into();
        for q in [Quality::Best, Quality::Balanced, Quality::Fastest] {
            let picks = install_plan(
                &f,
                &mac,
                Prefs {
                    quality: q,
                    ..Prefs::default()
                },
            )
            .picks;
            assert!(picks.values().all(|v| v != "fp8"), "{q:?}: {picks:?}");
        }
        assert_eq!(on(&f, "cuda").as_ref(), &f, "an NVIDIA card keeps them all");
        // A part that comes in fp8 only stays: the run says what is wrong with it.
        let mut only = f.clone();
        only.parts.get_mut("text_encoder").unwrap().variants =
            vec![var("fp8", Precision::Fp8, 4.0)];
        assert_eq!(on(&only, "mps").parts["text_encoder"].variants.len(), 1);
    }

    #[test]
    fn parts_that_fit_neither_the_gpu_nor_ram_are_an_error() {
        let f = family();
        let bf16: BTreeMap<String, Vec<String>> = f
            .parts
            .keys()
            .map(|k| (k.clone(), vec!["bf16".to_string()]))
            .collect();
        // 8 GB of GPU: the bf16 transformer (12.5) streams from RAM and the bf16 encoder (8.0) waits there: 20.5 GB of
        // RAM, and models may use 10.
        let tight = Budget {
            vram_gb: 8.0,
            ram_gb: 10.0,
        };
        let e = pick_run(&f, &bf16, tight, Quality::Balanced)
            .unwrap_err()
            .to_string();
        assert!(e.contains("RAM") && e.contains("20.5"), "{e}");
        // With room in RAM the same parts run, slowly.
        assert!(pick_run(&f, &bf16, b(8.0), Quality::Balanced).unwrap().slow);
        // Installing still picks the smallest variants (what a run would try first).
        let p = pick_install(
            &f,
            Budget {
                vram_gb: 3.0,
                ram_gb: 2.0,
            },
            Quality::Balanced,
        );
        assert_eq!(
            (p["transformer"].as_str(), p["text_encoder"].as_str()),
            ("q4", "fp8")
        );
    }

    #[test]
    fn merging_files_joins_one_repository_once() {
        let mf = |repo: &str, rev: &str, allow: &[&str]| ModelFiles {
            repo: repo.into(),
            allow: allow.iter().map(|s| s.to_string()).collect(),
            revision: Some(rev.into()),
            gated: false,
            sha256: BTreeMap::new(),
        };
        let merged = merge_files([
            mf("a/b", "r1", &["x/*"]),
            mf("c/d", "r1", &["f.gguf"]),
            mf("a/b", "r1", &["y/*", "x/*"]),
            mf("a/b", "r2", &["z/*"]),
        ]);
        assert_eq!(
            merged,
            vec![
                mf("a/b", "r1", &["x/*", "y/*"]),
                mf("c/d", "r1", &["f.gguf"]),
                mf("a/b", "r2", &["z/*"]),
            ]
        );
        // Everything of a repository stays everything.
        let all = merge_files([mf("a/b", "r1", &[]), mf("a/b", "r1", &["x/*"])]);
        assert!(all[0].allow.is_empty());
    }
}
