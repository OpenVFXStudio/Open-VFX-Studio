//! What this PC is using right now: CPU, RAM and the GPU (the title bar's meters; agents read it in
//! `get_status`). `GET /api/system/usage`.
use std::sync::{Arc, Mutex, OnceLock};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{Value, json};

use crate::errors::ApiResult;
use crate::process::{Ended, SpawnSpec, Spawner, Stream, run_to_end, spawn_with};
use crate::server::AppState;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuUsage {
    pub name: String,
    /// How busy the GPU is (0–100).
    pub percent: f64,
    pub vram_used_gb: f64,
    pub vram_total_gb: f64,
}

/// One line of `nvidia-smi --query-gpu=utilization.gpu,memory.used,memory.total,name --format=csv,noheader,nounits`
/// (memory in MiB). `None` when it reads nothing usable.
pub fn parse_nvidia_usage(out: &str) -> Option<GpuUsage> {
    let line = out.lines().find(|l| !l.trim().is_empty())?;
    let mut f = line.splitn(4, ',').map(str::trim);
    let percent: f64 = f.next()?.parse().ok()?;
    let used: f64 = f.next()?.parse().ok()?;
    let total: f64 = f.next()?.parse().ok()?;
    let name = f.next()?.to_string();
    // GB as the rest of OVS shows memory (1024-based, like "31.8 GB" for a 32 GB card).
    let gb = |mib: f64| (mib / 1024.0 * 100.0).round() / 100.0;
    Some(GpuUsage {
        name,
        percent,
        vram_used_gb: gb(used),
        vram_total_gb: gb(total),
    })
}

/// What `nvidia-smi` is asked for [`parse_nvidia_usage`].
const NVIDIA_USAGE_ARGS: [&str; 2] = [
    "--query-gpu=utilization.gpu,memory.used,memory.total,name",
    "--format=csv,noheader,nounits",
];

/// The GPU's use now, from `nvidia-smi` started through `spawner` (the engine's run budget reads the free memory with
/// it; tests fake it). `None` without an answer within 10 s.
pub async fn gpu_usage_with(spawner: Arc<dyn Spawner>) -> Option<GpuUsage> {
    let spec = SpawnSpec::new("nvidia-smi").args(NVIDIA_USAGE_ARGS);
    let sp = spawn_with(spawner, spec).await.ok()?;
    let mut out = String::new();
    let cancel = tokio_util::sync::CancellationToken::new();
    let run = run_to_end(sp, &cancel, |k, l| {
        if k == Stream::Stdout {
            out.push_str(&l);
            out.push('\n');
        }
    });
    match tokio::time::timeout(std::time::Duration::from_secs(10), run).await {
        Ok(Ok(Ended::Exited(Some(0)))) => parse_nvidia_usage(&out),
        _ => None,
    }
}

/// The GPU's name and how busy it is (0–100), from `ioreg -r -d 1 -w 0 -c IOAccelerator`. `None` when it says no such thing.
pub fn parse_mac_usage(out: &str) -> Option<(String, f64)> {
    let after = |key: &str| Some(&out[out.find(key)? + key.len()..]);
    let name = after("\"model\" = \"")?.split('"').next()?;
    let percent = after("\"Device Utilization %\"=")?
        .split(|c: char| !c.is_ascii_digit())
        .next()?;
    Some((name.to_string(), percent.parse().ok()?))
}

/// A Mac's GPU, from macOS's own `ioreg` (no administrator needed, some 50 ms). It works in the RAM, so there is no
/// memory of its own to tell of. Blocking: call from `spawn_blocking`.
#[cfg(target_os = "macos")]
fn gpu_usage() -> Option<Value> {
    let out = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"])
        .output()
        .ok()?;
    let (name, percent) = parse_mac_usage(&String::from_utf8_lossy(&out.stdout))?;
    Some(json!({ "name": name, "percent": percent }))
}

/// The GPU's use from `nvidia-smi` (NVIDIA only for now). Blocking: call from `spawn_blocking`.
#[cfg(not(target_os = "macos"))]
fn gpu_usage() -> Option<GpuUsage> {
    let exe = crate::process::resolve_program("nvidia-smi".as_ref(), None, None).ok()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(NVIDIA_USAGE_ARGS);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_nvidia_usage(&String::from_utf8_lossy(&out.stdout))
}

/// One `sysinfo::System` kept between calls: CPU use is measured between two reads (the studio asks every 2 s).
/// `None` on a system where it cannot be read (then CPU and RAM are reported as 0).
fn system() -> Option<&'static Mutex<sysinfo::System>> {
    static S: OnceLock<Option<Mutex<sysinfo::System>>> = OnceLock::new();
    S.get_or_init(|| sysinfo::System::new().ok().map(Mutex::new))
        .as_ref()
}

/// CPU, RAM and GPU use now. Blocking (it may run `nvidia-smi` or `ioreg`): call from `spawn_blocking`.
pub fn read() -> Value {
    let (cpu, used, total) = system().map_or((0.0, 0.0, 0.0), |m| {
        let mut s = m.lock().unwrap();
        s.refresh_cpu_usage();
        s.refresh_memory();
        (
            s.global_cpu_usage() as f64,
            s.used_memory() as f64,
            s.total_memory() as f64,
        )
    });
    let gb = |b: f64| (b / 1024f64.powi(3) * 100.0).round() / 100.0;
    json!({
        "cpu": { "percent": (cpu.clamp(0.0, 100.0) * 10.0).round() / 10.0 },
        "ram": { "usedGb": gb(used), "totalGb": gb(total) },
        "gpu": gpu_usage(),
    })
}

/// [`read`] off the async workers.
pub async fn now() -> Value {
    tokio::task::spawn_blocking(read)
        .await
        .unwrap_or(Value::Null)
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/system/usage", get(usage))
}

async fn usage(State(_app): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(now().await))
}
