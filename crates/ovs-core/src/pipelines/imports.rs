//! Whether a pipeline's code can import what it imports, asked of the engine's own Python before the run waits in the
//! queue (`python -m ovs_engine imports`, `engine/ovs_engine/imports.py`): a run that cannot start says so at once, not
//! behind an hour of other work. Asked whoever starts it: a pipeline, a technique, Make again, a step of a chain. Nothing
//! of the code runs. When the question cannot be asked (no environment yet, a slow disk), the run goes ahead and its own
//! error names the line.
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Map, Value, json};

use super::run::Request;
use crate::errors::{ApiError, ApiResult};
use crate::models::Models;
use crate::models::agent::own_env;
use crate::models::install::{Runs, engine_spec_with, env_for, parse_engine_line};
use crate::process::{run_to_end, spawn_with};

/// How long the question may take.
const MOST: Duration = Duration::from_secs(15);

/// The packages agents reach for that are in the engine's Python whatever is installed: the engine's own and what they
/// bring. The pipelines guide names these (a test holds both to the locks).
pub const ALWAYS: [(&str, &str); 9] = [
    ("numpy", "numpy"),
    ("PIL", "pillow"),
    ("torch", "torch"),
    ("torchvision", "torchvision"),
    ("diffusers", "diffusers"),
    ("transformers", "transformers"),
    ("accelerate", "accelerate"),
    ("safetensors", "safetensors"),
    ("networkx", "networkx"),
];

/// Those that come with some of the models OVS ships and may be missing.
pub const PERHAPS: [(&str, &str); 5] = [
    ("scipy", "scipy"),
    ("kornia", "kornia"),
    ("einops", "einops"),
    ("timm", "timm"),
    ("sentencepiece", "sentencepiece"),
];

/// What to do without `module`.
fn instead(module: &str) -> &'static str {
    match module {
        "soundfile" | "librosa" | "torchaudio" | "audioread" | "pydub" | "scikits" => {
            "Read sound with kit.open_audio(path) (or result.audio()) and write it with kit.save_audio(samples, rate)."
        }
        "cv2" | "imageio" | "skimage" | "matplotlib" => {
            "Open pictures with kit.open(path), change them with PIL, numpy or torch, and save them with \
             kit.save_image or kit.save_video."
        }
        "moviepy" | "av" | "decord" | "ffmpeg" | "imageio_ffmpeg" => {
            "Write videos with kit.save_video(frames, fps); OVS's ffmpeg is the program at os.environ[\"OVS_FFMPEG\"]."
        }
        _ => "Do that step with what is there.",
    }
}

/// Refuses `req` when its code is not Python, or imports what is not there.
pub async fn check(m: &Models, req: &Request) -> ApiResult<()> {
    let envs: Map<String, Value> = req
        .models
        .iter()
        .filter(|r| own_env(r))
        .map(|r| (r.name.clone(), json!(env_for(m, r).to_string_lossy())))
        .collect();
    let ask: Vec<&str> = ALWAYS.iter().chain(&PERHAPS).map(|(n, _)| *n).collect();
    let job = json!({"code": req.code, "envs": envs, "ask": ask}).to_string();
    match tokio::time::timeout(MOST, answer(m, job)).await {
        Ok(Some(a)) => refusal(&a).map_or(Ok(()), Err),
        _ => Ok(()),
    }
}

async fn answer(m: &Models, job: String) -> Option<Value> {
    let spec = engine_spec_with(m, &m.paths.python(), "imports", Runs::NoModel).stdin_piped();
    let mut sp = spawn_with(m.spawner.clone(), m.paths.apply_env(spec))
        .await
        .ok()?;
    if let Some(mut w) = sp.stdin.take() {
        use tokio::io::AsyncWriteExt;
        let _ = w.write_all(job.as_bytes()).await;
        let _ = w.shutdown().await;
    }
    let mut result = None;
    // Dropped (too slow), it is ended.
    let cancel = tokio_util::sync::CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let _ = run_to_end(sp, &cancel, |_, l| {
        if let Some(r) = parse_engine_line(&l).and_then(|e| e.result) {
            result = Some(r);
        }
    })
    .await;
    result
}

fn refusal(a: &Value) -> Option<ApiError> {
    let line = |v: &Value| match v["line"].as_u64() {
        Some(n) => format!("pipeline.py line {n}"),
        None => "pipeline.py".to_string(),
    };
    if let Some(s) = a.get("syntax") {
        let why = s["message"].as_str().unwrap_or("not Python");
        let text = format!("{}: {why}", line(s));
        return Some(ApiError::new(StatusCode::BAD_REQUEST, "PipelineCode", text));
    }
    let missing = a["missing"].as_array().filter(|x| !x.is_empty())?;
    let mut text = String::new();
    let mut names = Vec::new();
    for x in missing {
        let module = x["module"].as_str().unwrap_or_default();
        names.push(module);
        text += &format!("{}: {module} is not in the engine's Python", line(x));
        let models: Vec<&str> = x["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if models.is_empty() {
            text += &format!(". {} ", instead(module));
        } else {
            text += &format!(
                " (only in the environment of {}, which kit.run uses). {} ",
                models.join(" and "),
                instead(module)
            );
        }
    }
    let there: Vec<&str> = a["there"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !there.is_empty() {
        text += &format!("There are: {}. ", there.join(", "));
    }
    text += "Nothing can be installed for a pipeline; an import the code can do without goes in try/except ImportError.";
    Some(
        ApiError::new(StatusCode::BAD_REQUEST, "PipelineImports", text)
            .with_fields(json!({"missing": names})),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{agent_family::ENGINE_PACKAGES, locks};

    /// What the guide and the refusal say is there, is: always with the engine's own packages, or with a model's.
    #[test]
    fn the_packages_the_guide_names_are_in_the_engines_list() {
        let guide = include_str!("../../../../playbooks/guide/pipelines.md");
        let line = |starts: &str| {
            let l = guide.lines().find(|l| l.contains(starts));
            l.unwrap_or_else(|| panic!("no line with {starts:?}"))
                .split('`')
                .skip(1)
                .step_by(2)
                .collect::<Vec<_>>()
        };
        let names = |of: &[(&'static str, &str)]| of.iter().map(|x| x.0).collect::<Vec<_>>();
        assert_eq!(line("Always there:"), names(&ALWAYS));
        assert_eq!(line("With some models:"), names(&PERHAPS));
        for (at, lock) in locks::all() {
            let own = lock.with_needs(ENGINE_PACKAGES.map(String::from));
            for (_, p) in ALWAYS {
                assert!(own.contains(p), "{at}: {p} is not always there");
            }
            for (_, p) in PERHAPS {
                assert!(!own.contains(p), "{at}: {p} is always there");
                assert!(lock.packages.contains_key(p), "{at}: {p}");
            }
            for p in ENGINE_PACKAGES {
                let said = ALWAYS.iter().any(|x| x.1 == p);
                assert!(said || ["gguf", "huggingface-hub"].contains(&p), "{p}");
            }
        }
    }

    #[test]
    fn a_refusal_names_the_line_and_what_to_use_instead() {
        let e = refusal(&json!({
            "missing": [{"module": "soundfile", "line": 3, "models": ["Voice"]}, {"module": "pandas", "line": 4}],
            "there": ["numpy", "PIL"],
        }))
        .unwrap();
        assert_eq!(
            e.message,
            "pipeline.py line 3: soundfile is not in the engine's Python (only in the environment of Voice, which \
             kit.run uses). Read sound with kit.open_audio(path) (or result.audio()) and write it with \
             kit.save_audio(samples, rate). pipeline.py line 4: pandas is not in the engine's Python. Do that step \
             with what is there. There are: numpy, PIL. Nothing can be installed for a pipeline; an import the code \
             can do without goes in try/except ImportError."
        );
        assert!(refusal(&json!({"missing": [], "there": ["numpy"]})).is_none());
        let e = refusal(&json!({"syntax": {"line": 2, "message": "invalid syntax"}})).unwrap();
        assert_eq!(e.message, "pipeline.py line 2: invalid syntax");
    }
}
