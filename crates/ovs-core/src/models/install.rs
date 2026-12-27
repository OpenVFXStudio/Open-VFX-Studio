//! Installing a recipe, as one job with progress: OVS's own `uv` (pinned, SHA-256 checked, like ffmpeg), Python
//! 3.12 and one virtual environment under `<OVS home>/engine`, PyTorch for the GPU, the recipe's packages, and its
//! model files (fetched by the engine, which reports bytes). A marker file says it is done.
//!
//! OVS's own packages have fixed versions and hashes ([`super::locks`]) and are wheels only. An environment that is
//! there keeps its versions: an update of OVS changes nothing in it, and a later install adds only what is missing,
//! unless the versions would not go together (`install_locked`).
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::Models;
use super::checked;
use super::engine::EngineHold;
use super::family::Family;
use super::locks::{self, Lock};
use super::recipe::{ModelFiles, Recipe};
use super::release;
use crate::agent_install::{InstallDeps, download_verified, unpack_as};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobCtx, JobError};
use crate::process::{BoxFuture, Ended, SpawnSpec, Stream, run_to_end, spawn_with};

pub const UV_VERSION: &str = "0.13.5";
/// PyTorch's wheels for CUDA 12.8 (the first with RTX 50 / Blackwell support).
pub const TORCH_INDEX_CUDA: &str = "https://download.pytorch.org/whl/cu128";
/// PyTorch's CPU-only wheels (a few hundred MB, not the CUDA build's gigabytes): PCs with no GPU OVS can use.
pub const TORCH_INDEX_CPU: &str = "https://download.pytorch.org/whl/cpu";
/// PyPI's standard build, which has MPS on Apple Silicon.
pub const TORCH_INDEX_PYPI: &str = "https://pypi.org/simple";

/// Where PyTorch comes from for `backend` (`cuda`, `mps` or `cpu`, from [`super::gpu::Gpu::backend`]).
pub fn torch_index(backend: &str) -> &'static str {
    match backend {
        "cuda" => TORCH_INDEX_CUDA,
        "mps" => TORCH_INDEX_PYPI,
        _ => TORCH_INDEX_CPU,
    }
}

/// Whether an environment's PyTorch marker (`have`: the packages, then the index they came from) already holds
/// `want` from `index`. Another index means another backend's build: it is installed again.
fn torch_installed(have: &str, want: &str, index: &str) -> bool {
    have.contains(want) && have.lines().any(|l| l.trim() == index)
}
/// What the env's PyTorch step installs (both from the GPU index, so their versions match).
const TORCH_PACKAGES: &str = "torch torchvision";
/// Python itself, exactly: uv knows the SHA-256 of each build of it.
pub const PYTHON_VERSION: &str = "3.12.15";
/// Installed with every recipe: the engine downloads model files with it.
pub const HF_HUB: &str = "huggingface_hub>=1.0";
/// The oldest huggingface_hub the engine's fetch and `model_dir` work with (for an agent-made model's own environment).
pub const HF_HUB_AGENT: &str = "huggingface_hub>=0.23";

/// The `uv` release archive for a platform: its name, SHA-256 and the folder inside it (`""`: files at the top).
#[derive(Debug, Clone, PartialEq)]
pub struct UvDist {
    pub archive: String,
    pub sha256: String,
    pub inner: String,
}

pub fn uv_dist(os: &str, arch: &str) -> Option<UvDist> {
    let (triple, ext, sha) = match (os, arch) {
        ("windows", "x86_64") => (
            "x86_64-pc-windows-msvc",
            "zip",
            "a38b8d1902b7cfbc76b423ba1bb456f623f42064cdc72628b6075b89afd1019a",
        ),
        ("windows", "aarch64") => (
            "aarch64-pc-windows-msvc",
            "zip",
            "09f47edf90726084a70f9426f6e3ca4f46e9bf7cbf23b1716ec64d60b055fae3",
        ),
        ("linux", "x86_64") => (
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            "f68d291c75783122dad58ab77def0e13f3233f358731db5d6d7e8715603b928f",
        ),
        ("linux", "aarch64") => (
            "aarch64-unknown-linux-gnu",
            "tar.gz",
            "4bb69cf95ed13f23713bb7bc09f241896ea0c75b7c557e615a20604b82f9c403",
        ),
        ("macos", "aarch64") => (
            "aarch64-apple-darwin",
            "tar.gz",
            "743f85035a1996ecb350659e01cd9faea9709829be09b1b4b03c73eaf3c9cd73",
        ),
        ("macos", "x86_64") => (
            "x86_64-apple-darwin",
            "tar.gz",
            "b0f52b0e3945b4107d89024ea38e625683011fbfc05a0d98f9fa2d6dcee28c66",
        ),
        _ => return None,
    };
    Some(UvDist {
        archive: format!("uv-{triple}.{ext}"),
        sha256: sha.into(),
        inner: if ext == "zip" {
            String::new()
        } else {
            format!("uv-{triple}")
        },
    })
}

/// What one line of engine output says: progress (0..=1), a message, a result, or an error.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EngineLine {
    pub progress: Option<f64>,
    pub message: Option<String>,
    pub result: Option<Value>,
    pub error: Option<String>,
    /// Hugging Face refused a repository (`{"gated": {"repo", "status"}}`, with the error): 401 or 403.
    pub gated: Option<(String, u16)>,
}

/// Engine lines are JSON objects (`{"progress":0.4}`, `{"message":"…"}`, `{"result":{…}}`, `{"error":"…"}`); anything
/// else is ordinary log output.
pub fn parse_engine_line(l: &str) -> Option<EngineLine> {
    let v: Value = serde_json::from_str(l.trim()).ok()?;
    let o = v.as_object()?;
    Some(EngineLine {
        progress: o.get("progress").and_then(Value::as_f64),
        message: o.get("message").and_then(Value::as_str).map(str::to_string),
        result: o.get("result").cloned(),
        error: o.get("error").and_then(Value::as_str).map(str::to_string),
        gated: o.get("gated").and_then(|g| {
            Some((
                g.get("repo")?.as_str()?.to_string(),
                u16::try_from(g.get("status")?.as_u64()?).ok()?,
            ))
        }),
    })
}

/// Runs a step: its output goes to the job log (engine JSON lines also move `progress` from `lo` to `hi`). Fails with
/// the last lines when it exits non-zero; a cancel kills it.
pub(crate) async fn run_step(
    m: &Models,
    ctx: &JobCtx,
    spec: SpawnSpec,
    stdin: Option<String>,
    (lo, hi): (f64, f64),
) -> Result<Option<Value>, JobError> {
    // The token this step was handed (the download step only): whatever it prints, the job never shows it.
    let secret: Option<String> = spec
        .env
        .iter()
        .find(|(k, _)| k == "HF_TOKEN")
        .map(|(_, v)| v.to_string_lossy().to_string())
        .filter(|t| !t.is_empty());
    let hide = |s: String| match &secret {
        Some(t) => s.replace(t.as_str(), "[hidden]"),
        None => s,
    };
    let mut spec = m.paths.apply_env(spec);
    if stdin.is_some() {
        spec = spec.stdin_piped();
    }
    let what = spec.program_name();
    let mut sp = spawn_with(m.spawner.clone(), spec)
        .await
        .map_err(|e| JobError::failed(format!("{what}: {e}")))?;
    if let (Some(text), Some(mut w)) = (stdin, sp.stdin.take()) {
        use tokio::io::AsyncWriteExt;
        let _ = w.write_all(text.as_bytes()).await;
        let _ = w.shutdown().await;
    }
    let mut tail: Vec<String> = Vec::new();
    let mut result = None;
    let mut error = None;
    let mut refused = None;
    let ended = run_to_end(
        sp,
        &ctx.cancel_token(),
        |_k: Stream, l| match parse_engine_line(&l) {
            Some(e) => {
                if let Some(p) = e.progress {
                    ctx.progress(lo + (hi - lo) * p.clamp(0.0, 1.0));
                }
                if let Some(msg) = e.message {
                    ctx.log(hide(msg));
                }
                if e.result.is_some() {
                    result = e.result;
                }
                if e.error.is_some() {
                    error = e.error.map(&hide);
                }
                if e.gated.is_some() {
                    refused = e.gated;
                }
            }
            None => {
                if !l.trim().is_empty() {
                    let l = hide(l);
                    ctx.log(l.clone());
                    tail.push(l);
                    if tail.len() > 12 {
                        tail.remove(0);
                    }
                }
            }
        },
    )
    .await
    .map_err(|e| JobError::failed(format!("{what}: {e}")))?;
    match ended {
        Ended::Cancelled => Err(JobError::Cancelled),
        Ended::Exited(Some(0)) if error.is_none() => {
            ctx.progress(hi);
            Ok(result)
        }
        // Hugging Face refused a repository the install needs: the same answers as reading it (connect, accept terms).
        Ended::Exited(_) if refused.is_some() => {
            let (repo, status) = refused.unwrap_or_default();
            // A 403 for a token found unable to read gated repositories: the token is the problem, not the terms.
            let no_gated_read = status == 403
                && secret.is_some()
                && match m.secrets() {
                    Some(s) => {
                        tokio::task::spawn_blocking(move || {
                            crate::secrets::read_hf_now(s.as_ref()).and_then(|c| c.gated_read)
                        })
                        .await
                        .ok()
                        .flatten()
                            == Some(false)
                    }
                    None => false,
                };
            Err(refusal(repo, status, secret.is_some(), no_gated_read))
        }
        Ended::Exited(_) => {
            Err(JobError::failed(error.unwrap_or_else(|| {
                format!("{what} failed: {}", tail.join(" | "))
            })))
        }
    }
}

/// How a job ends when Hugging Face refused `repo` while downloading (401 or 403): the answer reading the repository
/// gives for it (connect, connect again, accept the terms), as fields the studio and agents use (the code, the model
/// page to open, the settings section). Nothing from the request. `no_gated_read`: the token sent was found unable
/// to read gated repositories.
fn refusal(repo: String, status: u16, sent_token: bool, no_gated_read: bool) -> JobError {
    use super::store::RepoError;
    let why = match (status, sent_token) {
        // No token went: only connecting can help, whatever Hugging Face's code.
        (_, false) => RepoError::NeedsAccount(repo),
        (401, true) => RepoError::Reconnect(repo),
        _ if no_gated_read => RepoError::NoGatedAccess(repo),
        _ => RepoError::AcceptTerms(repo),
    };
    let a = why.into_api("HubUnavailable");
    let link = a.link.map(|l| *l);
    JobError::Refused {
        code: a.code,
        message: a.message,
        url: link.as_ref().and_then(|l| l.url.clone()),
        settings: link.and_then(|l| l.settings),
    }
}

/// The token for the download step: only when the account is connected and a repository of the download is gated
/// (marked, or found gated on Hugging Face). A repository that is not marked and cannot be read on Hugging Face
/// fails the install with what went wrong: sending no token would turn a hub outage into a misleading "connect your
/// account" for a user who is connected. Renewing a sign-in blocks, so it runs on a thread of its own.
pub(crate) async fn download_token(
    m: &Models,
    files: &[super::recipe::ModelFiles],
) -> Result<Option<String>, JobError> {
    let Some(secrets) = m.secrets() else {
        return Ok(None);
    };
    // No account: nothing to hand over, whatever the repositories are. (The keychain blocks.)
    let s = secrets.clone();
    let connected = tokio::task::spawn_blocking(move || {
        crate::secrets::read_hf_now(s.as_ref()).is_some_and(|c| !c.dead(crate::secrets::now_ms()))
    })
    .await
    .unwrap_or(false);
    if !connected {
        return Ok(None);
    }
    let mut gated = files.iter().any(|f| f.gated);
    if !gated {
        for f in files {
            match super::store::hub_repo(m, &f.repo).await {
                Ok(r) if r.model.gated => {
                    gated = true;
                    break;
                }
                Ok(_) => {}
                Err(e) => {
                    return Err(JobError::failed(format!(
                        "Could not read {} on Hugging Face: {e}",
                        f.repo
                    )));
                }
            }
        }
    }
    if !gated {
        return Ok(None);
    }
    let fetch = m.fetch.clone();
    // Connected, so a missing token is a renewal that failed (Hugging Face did not answer, or the keychain refused):
    // not "connect your account". One that is expired for good (`Ok(None)`) goes without a token, as before.
    match tokio::task::spawn_blocking(move || {
        crate::accounts::oauth::fresh_hf_token_result(secrets.as_ref(), fetch.as_ref())
    })
    .await
    {
        Ok(Ok(token)) => Ok(token),
        Ok(Err(e)) => Err(JobError::Refused {
            code: e.code().into(),
            message: e.message(),
            url: None,
            settings: None,
        }),
        // A JoinError (the blocking task panicked or was cancelled) is answered like a renewal that failed.
        Err(_) => Err(JobError::Refused {
            code: crate::accounts::oauth::RENEW_FAILED_CODE.into(),
            message: crate::accounts::oauth::RENEW_FAILED.into(),
            url: None,
            settings: None,
        }),
    }
}

/// [`run_step`] for GPU work outside the engine (a per-job generate, a trial, a VFX job): the engine parks its parts
/// in RAM first, so only one process holds GPU memory.
///
/// It runs the files of `r`, which are looked at when it has its turn and not before: the wait may be long.
pub(crate) async fn gpu_step(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    spec: impl FnOnce(Runs) -> SpawnSpec,
    stdin: Option<String>,
    span: (f64, f64),
) -> Result<Option<Value>, JobError> {
    if !m
        .engines
        .make_room_for(&ctx.cancel_token(), |t| ctx.log(t.to_string()))
        .await
    {
        return Err(JobError::Cancelled);
    }
    let runs = Runs::Model(checked::before_run(m, r, None).await?);
    run_step(m, ctx, spec(runs), stdin, span).await
}

/// `r`'s install marker (a JSON object) and the packages it records; `None` when there is none.
fn marker_packages(m: &Models, r: &Recipe) -> Option<(Value, Vec<String>)> {
    let marker = std::fs::read_to_string(m.paths.marker(&r.id))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_object)?;
    let have = marker["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect();
    Some((marker, have))
}

/// The family's packages `r`'s install has not recorded (an install from before the family needed them).
pub(crate) fn missing_family_packages(
    m: &Models,
    r: &Recipe,
    f: &super::family::Family,
) -> Vec<String> {
    let Some((_, have)) = marker_packages(m, r) else {
        return Vec::new();
    };
    f.packages
        .iter()
        .map(|p| p.name.clone())
        .filter(|n| !have.contains(n))
        .collect()
}

/// Installs [`missing_family_packages`] into `r`'s environment as its install would and records them in its marker.
/// The caller stops an engine that has the environment loaded first.
pub(crate) async fn add_family_packages(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    f: &super::family::Family,
) -> Result<(), JobError> {
    let missing = missing_family_packages(m, r, f);
    let Some((mut marker, mut have)) = marker_packages(m, r) else {
        return Ok(());
    };
    if missing.is_empty() {
        return Ok(());
    }
    ctx.log(format!("Installing {} for {}…", missing.join(", "), f.name));
    install_packages(m, ctx, r, &missing, (0.0, 0.0)).await?;
    have.extend(missing);
    marker["packages"] = json!(have);
    ovs_disk::write_whole(
        &m.paths.marker(&r.id),
        serde_json::to_vec_pretty(&marker).unwrap_or_default(),
    )
    .map_err(JobError::failed)?;
    Ok(())
}

/// What a LoRA needs in its family's environment (Decision 12).
pub const PEFT: &str = "peft>=0.17";

/// The name of a package requirement (`peft>=0.17` → `peft`), as PEP 503 compares names.
pub(super) fn requirement_name(req: &str) -> String {
    let name: String = req
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
        .collect();
    super::agent_family::pep503(&name)
}

/// Installs [`PEFT`] into the environment of `r` (an installed family recipe) unless its install marker records peft
/// already, and records it there, so it is installed once. The engine stops while uv runs in the shared environment.
/// `Ok(true)` when it installed.
pub(crate) async fn add_peft(m: &Models, ctx: &JobCtx, r: &Recipe) -> Result<bool, JobError> {
    let Some((mut marker, mut have)) = marker_packages(m, r) else {
        return Err(JobError::failed(format!("{} is not installed.", r.name)));
    };
    if have.iter().any(|p| requirement_name(p) == "peft") {
        return Ok(false);
    }
    // uv cannot replace files the engine has loaded from the shared environment (Windows refuses).
    let hold = if env_for(m, r) == m.paths.env() {
        match m
            .engines
            .stop_for(
                &ctx.cancel_token(),
                || ctx.log("Waiting for the engine to be free…".to_string()),
                || ctx.log("Stopping the engine to install…".to_string()),
            )
            .await
        {
            Some(h) => Some(h),
            None => return Err(JobError::Cancelled),
        }
    } else {
        None
    };
    ctx.log(format!("Installing {PEFT} for {}…", r.name));
    install_packages(m, ctx, r, &[PEFT.to_string()], (0.0, 0.1)).await?;
    drop(hold);
    have.push(PEFT.into());
    marker["packages"] = json!(have);
    ovs_disk::write_whole(
        &m.paths.marker(&r.id),
        serde_json::to_vec_pretty(&marker).unwrap_or_default(),
    )
    .map_err(JobError::failed)?;
    Ok(true)
}

/// `name` as an fnmatch pattern that matches only itself (`[`, `*` and `?` escaped): huggingface_hub's `allow_patterns`
/// are patterns, and an add-on's download must be exactly the files chosen.
fn exact_pattern(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '[' => out.push_str("[[]"),
            '*' => out.push_str("[*]"),
            '?' => out.push_str("[?]"),
            c => out.push(c),
        }
    }
    out
}

/// Downloads exactly the files `files.allow` names (file paths, never patterns) of `files.repo` at `files.revision`
/// into `dir`, with the engine's `fetch` op in the environment of `python`. The account's token goes only for a
/// gated repository, as for models; Hugging Face refusing is answered as for models.
pub(crate) async fn fetch_into(
    m: &Models,
    ctx: &JobCtx,
    python: &Path,
    files: &super::recipe::ModelFiles,
    dir: &Path,
    span: (f64, f64),
) -> Result<(), JobError> {
    let allow: Vec<String> = files.allow.iter().map(|f| exact_pattern(f)).collect();
    let job = json!({ "files": [{
        "repo": files.repo, "revision": files.revision, "allow": allow, "dir": dir.to_string_lossy(),
    }] });
    let mut spec = engine_spec_with(m, python, "fetch", Runs::NoModel);
    if let Some(token) = download_token(m, std::slice::from_ref(files)).await? {
        spec = spec
            .env("HF_TOKEN", token)
            .env("HF_ENDPOINT", super::hub::HF);
    }
    run_step(m, ctx, spec, Some(job.to_string()), span)
        .await
        .map(|_| ())
}

/// Beside uv: its version.
const UV_STAMP: &str = ".ovs-uv-version";

/// The version of the uv that is there. Without a stamp it is the first pinned one (OVS wrote none then).
fn uv_there(uv: &Path) -> Option<String> {
    let stamp = uv.with_file_name(UV_STAMP);
    uv.is_file()
        .then(|| std::fs::read_to_string(stamp).map_or("0.13.5".into(), |v| v.trim().to_string()))
}

/// OVS's own `uv` (downloaded once per pinned version).
async fn ensure_uv(
    m: &Models,
    deps: &InstallDeps,
    ctx: &JobCtx,
    dist: Option<UvDist>,
) -> Result<(), JobError> {
    if uv_there(&m.paths.uv()).as_deref() == Some(UV_VERSION) {
        return Ok(());
    }
    let dist = dist
        .or_else(|| uv_dist(std::env::consts::OS, std::env::consts::ARCH))
        .ok_or_else(|| {
            JobError::failed(format!(
                "Local models aren't available on {} {} yet.",
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        })?;
    ctx.log(format!("Downloading uv {UV_VERSION}…"));
    let url = format!(
        "https://github.com/astral-sh/uv/releases/download/{UV_VERSION}/{}",
        dist.archive
    );
    let bytes = download_verified(deps, &url, &dist.sha256)
        .await
        .map_err(|e| JobError::failed(e.message))?;
    let runtime = m.paths.home.join("runtime");
    std::fs::create_dir_all(&runtime).map_err(JobError::failed)?;
    unpack_as(&runtime, &dist.archive, bytes, &dist.inner, "uv")
        .await
        .map_err(JobError::failed)?;
    // Not flushed: read back wrong, uv is only downloaded again.
    std::fs::write(m.paths.uv().with_file_name(UV_STAMP), UV_VERSION).map_err(JobError::failed)?;
    Ok(())
}

/// About what Python with PyTorch and torchvision for CUDA takes on disk.
pub const ENV_GB: f64 = 3.5;

/// The shared environment with PyTorch is set up.
pub fn env_ready(m: &Models) -> bool {
    m.paths.python().is_file()
        && std::fs::read_to_string(m.paths.env().join(".ovs-torch"))
            .is_ok_and(|have| have.contains(TORCH_PACKAGES))
}

/// What PyTorch a model's environment gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Torch {
    /// None (a model that does not use it).
    None,
    /// OVS's: torch and torchvision for this GPU.
    Default,
    /// `torch==<version>` for this GPU (an agent-made model that needs that one).
    Version(String),
}

/// The PyTorch `r` asks for: OVS's for every model but an agent-made one with its own environment, which says what it
/// needs.
pub fn torch_of(r: &Recipe) -> Torch {
    if !super::agent::own_env(r) {
        Torch::Default
    } else if !r.python.torch {
        Torch::None
    } else if let Some(v) = r.python.torch_version.clone().filter(|v| !v.is_empty()) {
        Torch::Version(v)
    } else {
        Torch::Default
    }
}

/// The Python environment `r` runs in: its own for an agent-made model (its packages never touch the others'),
/// else the shared one (an agent-made family runs in the engine, like every family).
pub fn env_for(m: &Models, r: &Recipe) -> std::path::PathBuf {
    if super::agent::own_env(r) {
        // The version being made installs beside a working one (never into it).
        let being_made = r.dir.file_name().is_some_and(|n| n == "next");
        let working = super::agent::state(&m.paths, &r.id) == super::agent::AgentState::Working;
        // So does an update of a collection entry.
        let update = r.dir.starts_with(m.paths.registry_newer());
        super::agent::next_env_of(&m.paths, &r.id, being_made && working || update)
    } else {
        m.paths.env()
    }
}

/// The python of `r`'s environment.
pub fn python_for(m: &Models, r: &Recipe) -> std::path::PathBuf {
    super::Paths::python_in(&env_for(m, r))
}

/// Python and the environment `env` with the PyTorch `torch` asks for, built for `backend` (once per backend).
async fn ensure_env_at(
    m: &Models,
    ctx: &JobCtx,
    backend: &str,
    env: &Path,
    torch: &Torch,
) -> Result<(), JobError> {
    let uv = m.paths.uv();
    let python = super::Paths::python_in(env);
    if !python.is_file() {
        ctx.log(format!("Setting up Python {PYTHON_VERSION}…"));
        let spec = SpawnSpec::new(&uv).args([
            "venv".to_string(),
            "--python".into(),
            PYTHON_VERSION.into(),
            env.to_string_lossy().to_string(),
        ]);
        run_step(m, ctx, spec, None, (0.03, 0.08)).await?;
    }
    let packages: Vec<String> = match torch {
        Torch::None => return Ok(()),
        Torch::Default => TORCH_PACKAGES.split(' ').map(str::to_string).collect(),
        // torchvision from the same GPU index, matched to that torch by the resolver.
        Torch::Version(v) => vec![format!("torch=={v}"), "torchvision".to_string()],
    };
    // The marker names what was installed; an env from before torchvision was added gets it now.
    let torch_marker = env.join(".ovs-torch");
    let have = std::fs::read_to_string(&torch_marker).unwrap_or_default();
    let want = packages.join(" ");
    let index = torch_index(backend);
    if !torch_installed(&have, &want, index) {
        let what = match backend {
            "cpu" => "the CPU (about 300 MB)",
            "mps" => "your Mac (about 110 MB)",
            _ => "your GPU (about 3 GB)",
        };
        ctx.log(format!("Installing PyTorch for {what}…"));
        let span = (0.08, 0.35);
        if *torch == Torch::Default {
            install_locked(
                m,
                ctx,
                &python,
                lock_here(m, backend)?,
                &packages,
                true,
                span,
            )
            .await?;
        } else {
            let mut args = pip_install(&python);
            args.extend(["--only-binary".to_string(), ":all:".into()]);
            args.extend(packages);
            args.extend(["--index-url".to_string(), index.into()]);
            // Built for another backend before (the same version, another build): replace it, not keep it.
            if !have.trim().is_empty() && !have.lines().any(|l| l.trim() == index) {
                for p in ["torch", "torchvision"] {
                    args.extend(["--reinstall-package".to_string(), p.into()]);
                }
            }
            run_step(m, ctx, SpawnSpec::new(&uv).args(args), None, span).await?;
        }
        // Not flushed: read back wrong, PyTorch is only installed again.
        std::fs::write(
            &torch_marker,
            format!(
                "{want}
{index}"
            ),
        )
        .map_err(JobError::failed)?;
    }
    Ok(())
}

/// `uv pip install --python <python>`: the start of every install.
fn pip_install(python: &Path) -> Vec<String> {
    vec![
        "pip".into(),
        "install".into(),
        "--python".into(),
        python.to_string_lossy().to_string(),
    ]
}

/// The fixed versions for this PC and `backend`.
fn lock_here(m: &Models, backend: &str) -> Result<&'static Lock, JobError> {
    let at = m.place();
    locks::of(at, backend).ok_or_else(|| {
        JobError::failed(format!(
            "Local models aren't available on {} {} yet: PyTorch has no build for it.",
            at.os, at.arch
        ))
    })
}

/// Installs exactly `names` from `lock`: its versions, its hashes, wheels only, nothing else pulled in.
async fn put_locked(
    m: &Models,
    ctx: &JobCtx,
    python: &Path,
    lock: &Lock,
    names: &BTreeSet<String>,
    span: (f64, f64),
) -> Result<(), JobError> {
    let (torch, pypi): (Vec<&String>, Vec<&String>) =
        names.iter().partition(|n| lock.packages[*n].torch_index);
    for (index, names) in [(lock.torch_index.as_str(), torch), (TORCH_INDEX_PYPI, pypi)] {
        if names.is_empty() {
            continue;
        }
        let list = TempList::new("ovs-packages", &lock.requirements(names))?;
        let mut args = pip_install(python);
        args.extend(
            [
                "--no-deps",
                "--require-hashes",
                "--only-binary",
                ":all:",
                "--index-url",
                index,
                "--requirement",
            ]
            .map(String::from),
        );
        args.push(list.0.to_string_lossy().to_string());
        run_step(m, ctx, SpawnSpec::new(m.paths.uv()).args(args), None, span).await?;
    }
    Ok(())
}

/// Installs `reqs` (each one [`Lock::name_of`] knows) and what they need into the environment of `python`, at `lock`'s
/// versions. A new environment gets exactly the lock. One that is there with other versions keeps them: only what is
/// missing is added. When that does not go together (uv checks), or a package there is older than `reqs` ask for, all
/// of OVS's packages in it move to the lock, whose versions are known to go together. `again`: `reqs` themselves move to
/// the lock even when they are there (another build of PyTorch).
async fn install_locked(
    m: &Models,
    ctx: &JobCtx,
    python: &Path,
    lock: &Lock,
    reqs: &[String],
    again: bool,
    span: (f64, f64),
) -> Result<(), JobError> {
    let text = freeze(m, python).await.map_err(|why| {
        JobError::failed(format!(
            "OVS could not read which packages the engine's environment has ({why}), so nothing was installed."
        ))
    })?;
    // One installed from a file or an address has no version to compare: it is there, and not the lock's.
    let there: BTreeMap<String, &str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with(['#', '-']))
        .map(|l| (requirement_name(l), l.split_once("==").map_or("", |x| x.1)))
        .collect();
    let names = lock.with_needs(reqs.iter().filter_map(|r| lock.name_of(r)));
    if let Some(missing) = lock.missing(&there, reqs, again) {
        if missing.is_empty() {
            return Ok(());
        }
        put_locked(m, ctx, python, lock, &missing, span).await?;
        let mixed = names
            .iter()
            .any(|n| !missing.contains(n) && !lock.is_at(&there, n));
        if !mixed || go_together(m, python).await? {
            return Ok(());
        }
    }
    ctx.log(
        "What is installed does not go with what is needed now: OVS's packages move to this release's versions…"
            .to_string(),
    );
    put_locked(m, ctx, python, lock, &lock.moving(&there, reqs), span).await
}

/// Installs `reqs` for `r` into the shared engine environment: OVS's own packages from the lock ([`install_locked`]);
/// any other (a recipe of the online list) from PyPI as wheels, with the packages that are there held at their versions,
/// so it may add packages but not move one. All of an agent-made family's go that second way too, after the lock had its
/// say, and only when every version can be held.
async fn install_packages(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    reqs: &[String],
    span: (f64, f64),
) -> Result<(), JobError> {
    let python = python_for(m, r);
    let lock = lock_here(m, m.gpu().await.backend())?;
    let (ours, mut others): (Vec<String>, Vec<String>) = reqs
        .iter()
        .cloned()
        .partition(|p| lock.name_of(p).is_some());
    let by_agent = agent_family(r);
    if by_agent {
        // Its versions can be held, or nothing installs.
        hold_engine(m, &python, true).await?;
        others = reqs.to_vec();
    }
    if !ours.is_empty() {
        install_locked(m, ctx, &python, lock, &ours, false, span).await?;
    }
    if others.is_empty() {
        return Ok(());
    }
    let held = hold_engine(m, &python, by_agent).await?;
    let mut args = pip_install(&python);
    args.extend(["--only-binary".to_string(), ":all:".into()]);
    args.extend(others);
    args.push("--constraint".into());
    args.push(held.list.0.to_string_lossy().to_string());
    run_step(m, ctx, SpawnSpec::new(m.paths.uv()).args(args), None, span)
        .await
        .map(|_| ())
        .map_err(|e| held_failure(e, &held))
}

/// Installs what the lock of `r` names (an entry of the collection with its own environment): those versions with those
/// hashes, wheels only, nothing else pulled in. The engine's own huggingface_hub comes first, from OVS's lock.
async fn install_lock_of(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    span: (f64, f64),
) -> Result<(), JobError> {
    let python = python_for(m, r);
    let lock = lock_here(m, m.gpu().await.backend())?;
    install_locked(m, ctx, &python, lock, &[HF_HUB.to_string()], false, span).await?;
    if r.python.packages.is_empty() && r.python.lock.is_none() {
        return Ok(());
    }
    let text = r
        .python
        .lock
        .as_deref()
        .filter(|l| super::registry::plain(l))
        .and_then(|l| std::fs::read_to_string(r.dir.join(l)).ok())
        .ok_or_else(|| JobError::failed(format!("{} has no list of package hashes.", r.name)))?;
    let list = TempList::new(
        "ovs-packages",
        &super::locks::plain_lock(&text).map_err(JobError::failed)?,
    )?;
    let mut args = pip_install(&python);
    args.extend(
        [
            "--no-deps",
            "--require-hashes",
            "--only-binary",
            ":all:",
            "--index-url",
            TORCH_INDEX_PYPI,
            "--requirement",
        ]
        .map(String::from),
    );
    args.push(list.0.to_string_lossy().to_string());
    run_step(m, ctx, SpawnSpec::new(m.paths.uv()).args(args), None, span).await?;
    Ok(())
}

/// `uv pip <what>` about the environment of `python`: how it ended, and what it printed.
async fn uv_says(m: &Models, python: &Path, what: &str) -> Result<(Ended, String), String> {
    let spec = m.paths.apply_env(SpawnSpec::new(m.paths.uv()).args([
        "pip".to_string(),
        what.into(),
        "--python".into(),
        python.to_string_lossy().to_string(),
    ]));
    let sp = spawn_with(m.spawner.clone(), spec)
        .await
        .map_err(|e| format!("uv: {e}"))?;
    let mut out = String::new();
    let cancel = tokio_util::sync::CancellationToken::new();
    let ended = run_to_end(sp, &cancel, |k, l| {
        if k == Stream::Stdout {
            out.push_str(&l);
            out.push('\n');
        }
    })
    .await
    .map_err(|e| format!("uv: {e}"))?;
    Ok((ended, out))
}

/// Whether the packages in the environment of `python` agree on each other's versions.
async fn go_together(m: &Models, python: &Path) -> Result<bool, JobError> {
    let (ended, _) = uv_says(m, python, "check")
        .await
        .map_err(JobError::failed)?;
    Ok(matches!(ended, Ended::Exited(Some(0))))
}

/// Every package in the environment of `python`, one line each.
async fn freeze(m: &Models, python: &Path) -> Result<String, String> {
    match uv_says(m, python, "freeze").await? {
        (Ended::Exited(Some(0)), out) => Ok(out),
        _ => Err("uv pip freeze failed".into()),
    }
}

/// The exact versions (`name==version`) of every package the environment of `python` has now, from `uv pip freeze`:
/// an agent family's install may add packages but never move one that is there (the engine's own and those shipped
/// families use, e.g. timm, einops, kornia, ftfy). An error when they cannot be read, when the engine's own packages
/// are not among them, or when one is installed from a file or URL or as an editable (`-e`) one (its version cannot be
/// held). huggingface_hub is held only when it already meets OVS's own requirement ([`HF_HUB`]), which otherwise
/// upgrades it. Not `every` (a recipe OVS ships or lists): what cannot be held is passed over.
async fn engine_pins(m: &Models, python: &Path, every: bool) -> Result<Vec<String>, String> {
    let out = freeze(m, python).await?;
    let hub_min = HF_HUB.split(">=").nth(1).unwrap_or("0");
    let mut pins = Vec::new();
    let mut engine_found = false;
    for l in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if l.starts_with('#') {
            continue;
        }
        if l.starts_with('-') {
            if !every {
                continue;
            }
            return Err(format!(
                "a package is installed as \"{l}\" (editable), whose version OVS cannot hold"
            ));
        }
        let name: String = l
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
            .collect();
        let Some(version) = l[name.len()..]
            .trim()
            .strip_prefix("==")
            .map(str::trim)
            .filter(|v| !name.is_empty() && !v.is_empty())
        else {
            if !every {
                continue;
            }
            return Err(format!(
                "its {name} is installed as \"{l}\", whose version OVS cannot hold"
            ));
        };
        let key = super::agent_family::pep503(&name);
        engine_found |= super::agent_family::ENGINE_PACKAGES.contains(&key.as_str());
        if key == "huggingface-hub" && !version_at_least(version, hub_min) {
            continue;
        }
        pins.push(format!("{name}=={version}"));
    }
    if every && !engine_found {
        return Err("none of the engine's packages were found".into());
    }
    Ok(pins)
}

/// A list for one uv command, in the temporary folder (removed when dropped).
struct TempList(std::path::PathBuf);

impl TempList {
    fn new(name: &str, text: &str) -> Result<TempList, JobError> {
        let path = std::env::temp_dir().join(format!("{name}-{}.txt", crate::jobs::random_uuid()));
        // Not flushed: a temporary list for one install.
        std::fs::write(&path, text).map_err(JobError::failed)?;
        Ok(TempList(path))
    }
}

impl Drop for TempList {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A `--constraint` file holding [`engine_pins`] of the environment of `python`.
struct Held {
    list: TempList,
    pins: Vec<String>,
}

/// [`Held`] for packages that go into the shared engine environment and are not in OVS's lock: nothing they pull in may
/// move a package that is there. `every` (an agent-made family's) fails closed: when a version cannot be held, nothing
/// is installed.
async fn hold_engine(m: &Models, python: &Path, every: bool) -> Result<Held, JobError> {
    let pins = engine_pins(m, python, every).await.map_err(|why| {
        JobError::failed(format!(
            "OVS could not hold the engine's own package versions while installing a model's packages ({why}), so nothing was installed."
        ))
    })?;
    let list = TempList::new("ovs-constraints", &(pins.join("\n") + "\n"))?;
    Ok(Held { list, pins })
}

/// Whether `r` is an agent-made family's recipe (its packages share the engine environment).
fn agent_family(r: &Recipe) -> bool {
    r.source.as_deref() == Some("agent") && r.family.is_some()
}

/// Error `e` of a `uv pip install` under `held`'s constraints, saying why such an install can fail: the family must work
/// with the versions the engine environment has (uv's own answer, in the job's log, names the package in the way).
fn held_failure(e: JobError, held: &Held) -> JobError {
    match e {
        JobError::Cancelled => JobError::Cancelled,
        e => JobError::failed(format!(
            "{} (a model in the shared engine must work with the engine's own package versions: it may add packages but not change any of the {} installed; uv's answer above says which one is in the way)",
            e.message().unwrap_or("its packages did not install"),
            held.pins.len()
        )),
    }
}

/// `v` is at least `min`, comparing the leading numbers of each dot-separated part (`1.2.0rc1` ≥ `1.0`).
fn version_at_least(v: &str, min: &str) -> bool {
    let nums = |s: &str| -> Vec<u64> {
        s.split('.')
            .map(|p| {
                p.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
                    .parse()
                    .unwrap_or(0)
            })
            .collect()
    };
    let (a, b) = (nums(v), nums(min));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    true
}

/// Downloads `files` with the environment of `python`.
async fn download(
    m: &Models,
    ctx: &JobCtx,
    python: &Path,
    files: Vec<super::recipe::ModelFiles>,
) -> Result<(), JobError> {
    if files.is_empty() {
        return Ok(());
    }
    let job = json!({ "files": files });
    let mut spec = engine_spec_with(m, python, "fetch", Runs::NoModel);
    // The one step that is handed the user's Hugging Face token (never logged: the job log shows output only), and only
    // for huggingface.co, the host the account was checked with.
    if let Some(token) = download_token(m, &files).await? {
        spec = spec
            .env("HF_TOKEN", token)
            .env("HF_ENDPOINT", super::hub::HF);
    }
    run_step(m, ctx, spec, Some(job.to_string()), (0.45, 0.99))
        .await
        .map(drop)
}

/// What an install of `r` downloads on this PC, and the plan its family gives for it.
pub(super) fn files_of(
    r: &Recipe,
    family: Option<&Family>,
    sys: &super::sysinfo::SystemInfo,
    prefs: super::variants::Prefs,
) -> (
    Vec<super::recipe::ModelFiles>,
    Option<super::variants::InstallPlan>,
) {
    let Some(family) = family else {
        return (r.files.clone(), None);
    };
    let plan = super::variants::install_plan(family, sys, prefs);
    let files = super::variants::merge_files(r.files.iter().chain(&plan.files).cloned());
    (files, Some(plan))
}

/// The whole install of `r`, as a job body.
pub async fn install(
    m: Arc<Models>,
    deps: Arc<InstallDeps>,
    uv: Option<UvDist>,
    r: Recipe,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    install_with(m, deps, uv, r, None, None, ctx).await
}

/// [`install`] of a family recipe whose family is given rather than read (a generated family, kept only once it
/// installed), and `force`: (part, variant) to install for that part instead of the variant this PC would pick.
pub async fn install_with(
    m: Arc<Models>,
    deps: Arc<InstallDeps>,
    uv: Option<UvDist>,
    r: Recipe,
    family: Option<Family>,
    force: Option<(String, String)>,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    let from_list = r.dir.starts_with(m.paths.registry_recipes());
    // Another version of its weights takes the place of the one that is there.
    let other = (m.paths.marked(&r.id) && !super::collection::installed_as(&m, &r))
        .then(|| m.recipe(&r.id))
        .flatten();
    let ready = make_ready(m.clone(), deps, uv, r, family, force, &ctx).await?;
    let done = ready.done();
    if from_list {
        let _one_at_a_time = m.registry_lock.lock().await;
        ready.still_listed(&m, &ready.r.dir)?;
        let now = ready.r.clone();
        ready.write_as_listed(&m)?;
        if let Some(old) = other {
            drop_version(&m, &old, &now);
        }
    } else {
        ready.write(&m)?;
    }
    Ok(done)
}

/// Everything of an install is there but its marker, which says so and is written last.
pub(super) struct Ready {
    r: Recipe,
    /// Of an entry of the list: the version it was installed from ([`super::kept::version`]).
    version: Option<String>,
    marker: Value,
    right: checked::Right,
}

impl Ready {
    /// What the job answers.
    pub fn done(&self) -> Value {
        json!({ "model": self.r.id, "installed": true })
    }

    /// The files in `dir` are the ones this was installed from: a list may have come meanwhile. The caller holds the
    /// list.
    pub fn still_listed(&self, m: &Models, dir: &Path) -> Result<(), JobError> {
        still_listed(m, &self.r, dir, &self.version)
    }

    /// Of an entry of the list in the home: with the files it was installed with beside the marker ([`super::kept`]).
    /// The caller holds the list.
    pub fn write_as_listed(mut self, m: &Models) -> Result<(), JobError> {
        let id = self.r.id.clone();
        let kept = super::kept::prepare(m, &id).map_err(JobError::failed)?;
        kept.name_in(&mut self.marker);
        self.write(m)?;
        kept.done(m, &id);
        Ok(())
    }

    fn write(self, m: &Models) -> Result<(), JobError> {
        let marker = m.paths.marker(&self.r.id);
        // First that the files are right: a marker without it would be of a model to check.
        checked::know(&m.paths.home, &self.r.id, self.right)
            .and_then(|()| std::fs::create_dir_all(marker.parent().unwrap_or(Path::new("."))))
            .and_then(|()| ovs_disk::write_whole(&marker, serde_json::to_vec_pretty(&self.marker)?))
            .map_err(JobError::failed)
    }
}

fn still_listed(
    m: &Models,
    r: &Recipe,
    dir: &Path,
    version: &Option<String>,
) -> Result<(), JobError> {
    if super::kept::version(m, &r.id, dir) == *version {
        return Ok(());
    }
    Err(list_changed(r))
}

pub(super) fn list_changed(r: &Recipe) -> JobError {
    JobError::Refused {
        code: "ModelListChanged".into(),
        message: format!(
            "{} was not installed: a new list of models came with another version of it. Install it again; what was \
             downloaded is used.",
            r.name
        ),
        url: None,
        settings: None,
    }
}

/// [`install_with`] up to the marker.
pub(super) async fn make_ready(
    m: Arc<Models>,
    deps: Arc<InstallDeps>,
    uv: Option<UvDist>,
    r: Recipe,
    family: Option<Family>,
    force: Option<(String, String)>,
    ctx: &JobCtx,
) -> Result<Ready, JobError> {
    // A family recipe needs its family: find out before any environment work.
    let family = match (family, r.family.as_deref()) {
        (Some(f), _) => Some(f),
        (None, None) => None,
        (None, Some(fid)) => Some(m.family_of(&r).ok_or_else(|| {
            JobError::failed(format!(
                "{} needs the model family {fid}, which is missing or unreadable.",
                r.name
            ))
        })?),
    };
    // The family as this install takes it: the forced part with that one variant.
    let take = match (&family, &force) {
        (Some(f), Some((part, id))) => {
            let mut f = f.clone();
            let p = f
                .parts
                .get_mut(part)
                .ok_or_else(|| JobError::failed(format!("{} has no part {part}", r.name)))?;
            p.variants.retain(|v| &v.id == id);
            if p.variants.is_empty() {
                return Err(JobError::failed(format!(
                    "{} has no version {id} of its {part}",
                    r.name
                )));
            }
            Some(f)
        }
        (f, _) => f.clone(),
    };
    let gpu = m.gpu().await;
    // An entry of the collection: only this PC's build of it (when the listing did not know the card yet).
    let r = super::collection::here(&m, r);
    let updates = r.dir.starts_with(m.paths.registry_newer());
    let version = if updates || r.dir.starts_with(m.paths.registry_recipes()) {
        let _one_at_a_time = m.registry_lock.lock().await;
        let version = super::kept::version(&m, &r.id, &r.dir);
        // It may have waited long for its turn: what the list says now is what it was asked for.
        let now = match updates {
            true => super::collection::newer(&m, &r.id),
            false => super::collection::now(&m, &r),
        };
        // (Its parts are read before this: a list that came in between may have others under the same card.)
        let parts = |r: &Recipe| m.family_of(r).map(|f| f.parts);
        if version.is_some()
            && (now.map(|n| super::collection::here(&m, n)).as_ref() != Some(&r)
                || parts(&r) != family.as_ref().map(|f| f.parts.clone()))
        {
            return Err(list_changed(&r));
        }
        version
    } else {
        None
    };
    if m.unchecked(&r.id) {
        checked::can_ask(&m, &r).await?;
    }
    ensure_uv(&m, &deps, ctx, uv).await?;
    ctx.progress(0.03);
    let env = env_for(&m, &r);
    let python = python_for(&m, &r);
    // pip cannot replace files the long-lived engine has loaded from the shared environment (Windows refuses), and a
    // reinstall may change model files it holds: it stops first (after a run it is serving).
    // The engine stays stopped (its slot held) until pip is done; the model files are fetched with the hold dropped
    // (a download does not touch site-packages; it skips files that are already there).
    let hold = if env == m.paths.env() {
        let engines = &m.engines;
        match m
            .engines
            .stop_for(
                &ctx.cancel_token(),
                || {
                    ctx.log(
                        if engines.generation_running() {
                            "Waiting for the running generation to finish…"
                        } else {
                            "Waiting for the engine to be free…"
                        }
                        .to_string(),
                    )
                },
                || ctx.log("Stopping the engine to install…".to_string()),
            )
            .await
        {
            Some(h) => Some(h),
            None => return Err(JobError::Cancelled),
        }
    } else {
        None
    };
    if super::builds::own_env(&r) {
        super::kept::unsay(&env).map_err(JobError::failed)?;
    }
    ensure_env_at(&m, ctx, gpu.backend(), &env, &torch_of(&r)).await?;
    // A family recipe also gets its family's packages (a GGUF part needs `gguf`).
    let mut packages = r.python.packages.clone();
    for p in family.iter().flat_map(|f| &f.packages) {
        if !packages.contains(&p.name) {
            packages.push(p.name.clone());
        }
    }
    {
        // huggingface_hub: the engine fetches model files with it.
        // In an environment of its own a model gets what it names; in the engine's, what this system has for it.
        let named = match super::builds::own_env(&r) || super::agent::own_env(&r) {
            true => packages.join(", "),
            false => lock_here(&m, m.gpu().await.backend())?.said(&packages),
        };
        ctx.log(format!("Installing {named}…"));
        if super::builds::own_env(&r) {
            install_lock_of(&m, ctx, &r, (0.35, 0.45)).await?;
        } else if super::agent::own_env(&r) {
            // In its own environment an agent-made model's packages choose huggingface_hub's version (transformers 4
            // needs one below 1.0); OVS asks only for what its file fetching uses. They are the agent's choice, by
            // name from PyPI; one that PyPI has only as source is built here (many models need such a one).
            let mut args = pip_install(&python);
            args.push(HF_HUB_AGENT.into());
            args.extend(packages.iter().cloned());
            let spec = SpawnSpec::new(m.paths.uv()).args(args);
            run_step(&m, ctx, spec, None, (0.35, 0.45)).await?;
        } else {
            let mut all = vec![HF_HUB.to_string()];
            all.extend(packages.iter().cloned());
            install_packages(&m, ctx, &r, &all, (0.35, 0.45)).await?;
        }
    }
    // pip is done: generations may start an engine again while the model files download.
    drop(hold);
    // A family recipe downloads its shared files and one variant of each part, picked for this PC.
    let (files, plan) = files_of(&r, take.as_ref(), &m.system().await, m.prefs().await);
    let disk_gb = plan.as_ref().map_or(r.disk_gb, |p| p.disk_gb);
    // Of an unchecked model also the variants that are there.
    let there = checked::variants_there(&m, &r, family.as_ref());
    let more = there.iter().map(|(_, _, f)| f.clone());
    let files = match there.is_empty() {
        true => files,
        false => super::variants::merge_files(files.into_iter().chain(more)),
    };
    if !files.is_empty() || !r.releases.is_empty() {
        ctx.log(match disk_gb {
            gb if gb < 1.0 => format!("Downloading the model ({:.0} MB)…", (gb * 1000.0).max(1.0)),
            gb => format!("Downloading the model ({gb:.0} GB)…"),
        });
    }
    let get = |files| -> BoxFuture<'static, Result<(), JobError>> {
        let (m, ctx, python) = (m.clone(), ctx.clone(), python.clone());
        Box::pin(async move { download(&m, &ctx, &python, files).await })
    };
    // Sooner than after the download, when it can be seen now.
    if let Ok(_one_at_a_time) = m.registry_lock.try_lock() {
        still_listed(&m, &r, &r.dir, &version)?;
    }
    let span = if files.is_empty() {
        (0.45, 0.99)
    } else {
        (0.45, 0.45)
    };
    let right = match release::fetch(&m, ctx, &r, span).await {
        Ok(()) => checked::fetch(&m, ctx, &r, files.clone(), get).await,
        Err(e) => Err(e),
    };
    let right = match right {
        Ok(right) => right,
        Err(e) => {
            // Failed or cancelled part-way: give the disk space back, unless this model is there already (a reinstall,
            // or one that is being checked); files other installed models use stay too.
            if !m.paths.marked(&r.id) {
                drop_unused(&m, &r, repos_with(&r, family.as_ref()));
            }
            return Err(e);
        }
    };
    let mut body =
        json!({ "id": r.id, "packages": packages, "files": files, "at": crate::jobs::now_ms() });
    if !r.releases.is_empty() {
        body["releases"] = json!(r.releases);
    }
    if let Some(b) = &r.entry.build {
        body["build"] = json!(b.key);
        if let Some(v) = &b.version {
            body["version"] = json!(v);
        }
    }
    if let Some(plan) = plan {
        // What an earlier install left stays (a reinstall adds the variants picked now).
        let mut variants = if m.unchecked(&r.id) {
            Default::default()
        } else {
            m.installed_variants(&r.id)
        };
        // An update may name other files under the same id: those of the version before are not here then.
        if let Some(old) = m.recipe(&r.id).and_then(|old| m.family_of(&old)) {
            let files = |f: Option<&Family>, part: &str, id: &str| {
                let of = f?.parts.get(part)?.variants.iter().find(|v| v.id == id)?;
                Some(of.files.clone())
            };
            for (part, ids) in &mut variants {
                ids.retain(|id| {
                    let now = files(family.as_ref(), part, id);
                    now.is_some() && now == files(Some(&old), part, id)
                });
            }
        }
        let there = there.into_iter().map(|(part, id, _)| (part, id));
        for (part, id) in there.chain(plan.picks) {
            let have = variants.entry(part).or_default();
            if !have.contains(&id) {
                have.push(id);
            }
        }
        body["variants"] = json!(variants);
    }
    ctx.log(format!("{} is installed.", r.name));
    Ok(Ready {
        r,
        version,
        marker: body,
        right,
    })
}

/// `python -m ovs_engine <cmd>` in the environment, finding the engine package and the recipes.
/// It also gets OVS's own ffmpeg (`OVS_FFMPEG`): adapters never use one from pip (often a GPL build).
pub(crate) fn engine_spec(m: &Models, cmd: &str, runs: Runs) -> SpawnSpec {
    engine_spec_with(m, &m.paths.python(), cmd, runs)
}

/// What a program of the engine loads: whoever starts one says it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Runs {
    /// A model, whose files were looked at just now.
    Model(checked::Checked),
    /// No model's files (or the long-lived engine, whose families are looked at before each run).
    NoModel,
}

/// [`engine_spec`] with the python of a given environment (an agent-made model runs in its own).
pub(crate) fn engine_spec_with(m: &Models, python: &Path, cmd: &str, runs: Runs) -> SpawnSpec {
    let mut s = SpawnSpec::new(python)
        .args(["-m".to_string(), "ovs_engine".into(), cmd.into()])
        .env("PYTHONPATH", m.engine_src.to_string_lossy().to_string())
        .cwd(&m.engine_src)
        .noted();
    // Files that were looked at are the ones it takes: nothing is downloaded beside them.
    if matches!(runs, Runs::Model(c) if c.offline) {
        s = s.env("HF_HUB_OFFLINE", "1");
    }
    if m.place().os == "macos" {
        // An operation Apple's GPU does not have yet runs on the processor, instead of ending the run.
        s = s.env("PYTORCH_ENABLE_MPS_FALLBACK", "1");
    }
    if let Ok(f) = ovs_media::ffmpeg_path() {
        s = s.env("OVS_FFMPEG", f.to_string_lossy().to_string());
    }
    // How its frames are read from an HDR video, so that a model sees what the render shows (`frames.reader`).
    for (name, hdr) in [
        ("OVS_READ_HLG", ovs_media::Hdr::Hlg),
        ("OVS_READ_PQ", ovs_media::Hdr::Pq),
    ] {
        if let Ok(read) = ovs_media::Colours::Hdr(hdr).read(None) {
            s = s.env(name, read);
        }
    }
    s
}

/// Before removing family model `id`: the engine, which may hold its files open, stops (Windows cannot delete open
/// files). The returned hold keeps any run from starting an engine until it is dropped: keep it until the files are
/// gone. Refused with `Busy` while a run holds the engine (it never waits for one). Other models: no hold.
pub async fn stop_engine_to_remove(m: &Models, id: &str) -> ApiResult<Option<EngineHold>> {
    // A family that never worked has no recipe listed yet, but its trial may have left the engine holding its files.
    let unfinished = m.recipe(id).is_none() && super::agent_family::unfinished(&m.paths, id);
    if m.recipe(id).is_none_or(|r| r.family.is_none()) && !unfinished {
        return Ok(None);
    }
    match m
        .engines
        .try_hold_stopped(|| eprintln!("Stopping the engine to remove {id}…"))
        .await
    {
        Some(h) => Ok(Some(h)),
        None => Err(ApiError::new(
            StatusCode::CONFLICT,
            "Busy",
            "A generation is running; remove the model when it ends.",
        )),
    }
}

/// Forgets an install: the marker goes, so the model is offered again. Model files shared with other installed
/// recipes stay; files only this recipe used are removed. A family model: [`stop_engine_to_remove`] first.
pub fn remove(m: &Models, id: &str) -> ApiResult<()> {
    let marker = m.paths.marker(id);
    if !marker.is_file() || m.recipe(id).is_none() {
        // An agent-made model that never worked has nothing installed to go by: clear what it left.
        if m.recipe(id).is_none()
            && (super::agent::remove_unfinished(m, id)
                || super::agent_family::remove_unfinished(m, id))
        {
            return Ok(());
        }
    }
    if !marker.is_file() {
        return Err(ApiError::not_found(format!("{id} is not installed")));
    }
    let r = m.recipe(id);
    std::fs::remove_file(&marker)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal", e.to_string()))?;
    checked::forget(&m.paths.home, id);
    super::kept::drop_kept(m, id, None);
    if let Some(r) = r {
        drop_unused_files(m, &r);
        if super::agent::own_env(&r) {
            // Its environments and its folder (all its versions) go with it, and what a newer version downloaded.
            let by_agent = r.source.as_deref() == Some("agent");
            if let Some((next, _)) = super::agent::next_recipe(&m.paths, &r.id).filter(|_| by_agent)
            {
                drop_unused_files(m, &next);
            }
            for env in [
                m.paths.model_env(&r.id),
                super::agent::next_env_of(&m.paths, &r.id, true),
            ] {
                if super::inside(&m.paths.envs(), &env) {
                    let _ = std::fs::remove_dir_all(&env);
                }
            }
            let dir = m.paths.agent_models().join(&r.id);
            if by_agent && super::inside(&m.paths.agent_models(), &dir) {
                let _ = std::fs::remove_dir_all(&dir);
            }
        } else if super::agent_family::made_by_agent(&r) {
            // An agent-made family goes whole: its family folder (and a version being made), and its recipe.
            super::agent_family::remove_working(m, &r.id);
        }
        if r.dir.starts_with(m.paths.registry_recipes()) {
            super::collection::removed(m, &r.id);
        }
    }
    Ok(())
}

/// Every Hugging Face repository `r` may have files in: its own, and for a family recipe each variant's. A file from a
/// GitHub release is among them by its key ([`release`]).
pub(crate) fn repos_of(m: &Models, r: &Recipe) -> Vec<String> {
    let family = m.family_of(r);
    repos_with(r, family.as_ref())
}

/// [`repos_of`], `r`'s family given.
pub(super) fn repos_with(r: &Recipe, family: Option<&Family>) -> Vec<String> {
    let releases = r.releases.iter().map(|f| f.key());
    let mut out: Vec<String> = r.files.iter().map(|f| f.repo.clone()).collect();
    out.extend(releases);
    for v in family
        .iter()
        .flat_map(|f| f.parts.values())
        .flat_map(|p| &p.variants)
    {
        if !out.contains(&v.files.repo) {
            out.push(v.files.repo.clone());
        }
    }
    out
}

/// Removes the downloaded files of `r`'s repositories that no other installed model uses.
pub(crate) fn drop_unused_files(m: &Models, r: &Recipe) {
    drop_unused(m, r, repos_of(m, r));
}

/// [`drop_unused_files`] of a recipe whose family is given (one not kept yet).
pub(crate) fn drop_unused_files_with(m: &Models, r: &Recipe, family: Option<&Family>) {
    drop_unused(m, r, repos_with(r, family));
}

/// Removes the files of `old` that `now`, another version of its weights in its place, does not use. What a run still
/// holds open stays.
fn drop_version(m: &Models, old: &Recipe, now: &Recipe) {
    let mut gone = repos_with(old, None);
    gone.retain(|repo| !now.files.iter().any(|f| &f.repo == repo));
    drop_unused(m, now, gone);
    let unused = super::storage::unused_but_by(m, &now.id);
    for f in &old.files {
        let same = |n: &&ModelFiles| n.repo == f.repo && n.revision == f.revision;
        let kept: Vec<&String> = now
            .files
            .iter()
            .filter(same)
            .flat_map(|n| &n.allow)
            .collect();
        if !now.files.iter().any(|n| n.repo == f.repo) || !unused(&f.repo) {
            continue;
        }
        let (root, dir) = (m.paths.repo_dir(&f.repo), m.snapshot_dir(f));
        for name in f.allow.iter().filter(|n| !kept.contains(n)) {
            let file = dir.join(name);
            if !file.parent().is_some_and(|p| super::inside(&dir, p)) {
                continue;
            }
            // The cache may keep the bytes elsewhere in the repository's folder, with a link to them here. Another
            // commit's folder may have a link to the same ones: they stay then.
            let bytes = file.canonicalize();
            let _ = std::fs::remove_file(&file);
            if let Ok(to) = bytes
                && !leads_to(&root.join("snapshots"), &to)
            {
                // Its entry may be a link to a file beside the repositories, which goes when nothing leads there
                // ([`super::storage::sweep`]).
                let entries = std::fs::read_dir(root.join("blobs")).into_iter();
                for p in entries.flatten().flatten().map(|e| e.path()) {
                    if p.is_symlink() && p.canonicalize().is_ok_and(|p| p == to) {
                        let _ = std::fs::remove_file(p);
                    }
                }
                if super::inside(&root, &to) {
                    let _ = std::fs::remove_file(to);
                }
            }
        }
    }
}

/// Whether a file somewhere in `dir` is `to`, or a link to it.
fn leads_to(dir: &Path, to: &Path) -> bool {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| e.path()).any(|p| match p.is_dir() {
        true => leads_to(&p, to),
        false => p.canonicalize().is_ok_and(|p| p == to),
    })
}

/// Removes the downloaded files of `repos` (`r`'s) that no other installed model uses. None while a model is installed
/// whose recipe is not known: they may be its own.
pub(crate) fn drop_unused(m: &Models, r: &Recipe, repos: Vec<String>) {
    let unused = super::storage::unused_but_by(m, &r.id);
    for repo in repos {
        if !unused(&repo) {
            continue;
        }
        let l = m.paths.downloads();
        let (root, dir) = match release::folder_of(&m.paths, &repo) {
            Some(dir) => (l.files, dir),
            None => (l.hf, m.paths.repo_dir(&repo)),
        };
        if super::inside(&root, &dir) {
            let _ = super::storage::remove_repo(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pytorch_comes_from_the_index_of_the_backend_and_a_new_backend_reinstalls_it() {
        assert_eq!(torch_index("cuda"), TORCH_INDEX_CUDA);
        assert_eq!(torch_index("cpu"), TORCH_INDEX_CPU);
        assert_eq!(torch_index("mps"), TORCH_INDEX_PYPI);
        let cuda_env = format!("torch torchvision\n{TORCH_INDEX_CUDA}");
        assert!(torch_installed(
            &cuda_env,
            "torch torchvision",
            TORCH_INDEX_CUDA
        ));
        // The same packages for another backend: the CUDA build is no use on the CPU (and the other way round).
        assert!(!torch_installed(
            &cuda_env,
            "torch torchvision",
            TORCH_INDEX_CPU
        ));
        assert!(!torch_installed(
            &cuda_env,
            "torch==2.8.0 torchvision",
            TORCH_INDEX_CUDA
        ));
        assert!(!torch_installed("", "torch torchvision", TORCH_INDEX_CPU));
    }

    #[test]
    fn an_add_on_file_name_matches_only_itself() {
        assert_eq!(exact_pattern("style.safetensors"), "style.safetensors");
        assert_eq!(
            exact_pattern("x[ab]*?.safetensors"),
            "x[[]ab][*][?].safetensors"
        );
        assert_eq!(
            exact_pattern("sdxl_models/a b.json"),
            "sdxl_models/a b.json"
        );
    }

    #[test]
    fn requirement_names() {
        assert_eq!(requirement_name("peft>=0.17"), "peft");
        assert_eq!(requirement_name("PEFT"), "peft");
        assert_eq!(requirement_name("diffusers>=0.43"), "diffusers");
    }

    #[test]
    fn reads_engine_lines() {
        assert_eq!(
            parse_engine_line(r#"{"progress":0.5}"#).unwrap().progress,
            Some(0.5)
        );
        assert_eq!(
            parse_engine_line(r#"{"error":"out of memory"}"#)
                .unwrap()
                .error
                .as_deref(),
            Some("out of memory")
        );
        assert_eq!(
            parse_engine_line(r#"{"result":{"files":["a.png"]}}"#)
                .unwrap()
                .result,
            Some(json!({"files":["a.png"]}))
        );
        assert!(parse_engine_line("Loading pipeline components...").is_none());
        assert!(parse_engine_line("[1, 2]").is_none());
    }

    #[test]
    fn has_a_uv_for_each_desktop_platform() {
        let w = uv_dist("windows", "x86_64").unwrap();
        assert_eq!(
            (w.archive.as_str(), w.inner.as_str()),
            ("uv-x86_64-pc-windows-msvc.zip", "")
        );
        let l = uv_dist("linux", "x86_64").unwrap();
        assert_eq!(l.inner, "uv-x86_64-unknown-linux-gnu");
        assert!(uv_dist("macos", "aarch64").is_some());
        assert!(uv_dist("freebsd", "x86_64").is_none());
    }
}
