//! How fast each model ran last on this PC: seconds per denoiser step and the size it made, from the engine's timing of
//! a real generation (trials run at a tiny size and are never recorded). Kept in `<models>/speed.json` and shown with
//! the model in `inspect_model` (spec 2026-12-19-model-speed-design.md in ovs-dev).
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Speed {
    /// Seconds per denoiser step (the median after the first).
    #[serde(rename = "stepS")]
    pub step_s: f64,
    pub steps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames: Option<u32>,
    /// The aspect and length inputs a recipe takes instead of a size (`9:16`, 5 seconds).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// The variant each part ran as (an fp8 run and a GGUF run of one model differ in speed).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variants: BTreeMap<String, String>,
    /// When it ran (Unix seconds).
    pub at: u64,
}

fn file(models: &Path) -> PathBuf {
    models.join("speed.json")
}

fn read_all(models: &Path) -> BTreeMap<String, Speed> {
    std::fs::read_to_string(file(models))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Records `model`'s speed from a run's `timing` (the engine's `{stepS, steps, ...}`), the `inputs` it ran with and
/// the `variants` it loaded. Nothing when the run reported no steps. A failed write is ignored: speed is a hint, never a
/// reason to fail a job.
pub fn record(
    models: &Path,
    model: &str,
    timing: &Value,
    inputs: &Map<String, Value>,
    variants: BTreeMap<String, String>,
) {
    let (Some(step_s), Some(steps)) = (
        timing.get("stepS").and_then(Value::as_f64),
        timing.get("steps").and_then(Value::as_u64),
    ) else {
        return;
    };
    let num = |k: &str| inputs.get(k).and_then(Value::as_u64).map(|n| n as u32);
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut all = read_all(models);
    all.insert(
        model.to_string(),
        Speed {
            step_s,
            steps: steps as u32,
            width: num("width"),
            height: num("height"),
            frames: num("frames"),
            aspect: inputs
                .get("aspect")
                .and_then(Value::as_str)
                .map(str::to_string),
            seconds: inputs.get("seconds").and_then(Value::as_f64),
            variants,
            at,
        },
    );
    if let Ok(text) = serde_json::to_string_pretty(&all) {
        let _ = write_whole(&file(models), &text);
    }
}

/// Writes beside `path` and renames over it, so a crash mid-write leaves the old file, never half of a new one.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// `model`'s last recorded speed.
pub fn of(models: &Path, model: &str) -> Option<Speed> {
    read_all(models).remove(model)
}
