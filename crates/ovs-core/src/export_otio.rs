//! OTIO export (port of `exportOtio.ts`): renders code-made scenes to clips (cached), then writes the `.otio` file.
//! Runs as a job in the GPU lane, like the TS core.
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State as AxState;
use axum::routing::post;
use axum::{Json, Router};
use indexmap::IndexMap;
use ovs_project::{Item, OtioOptions, SceneItem, State, to_otio};
use ovs_render::scene::SceneBrowser;
use ovs_render::{RenderError, SceneRenderReq, render_scene, unique_out_file};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::import::resolve;
use crate::jobs::{CancellationToken, Job, JobError, JobSpec};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::ProjectService;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/export-otio", post(export))
}

async fn export(AxState(app): AxState<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let sequence = f.opt_str("sequence")?;
    let path = f.str("path")?;
    let sequence = match sequence {
        Some(s) => s,
        None => app.svc.require()?.1.project.main_sequence.clone(),
    };
    Ok(Json(json!(app.svc.export_otio(&sequence, &path)?)))
}

pub type OtioProgress = Arc<dyn Fn(f64) + Send + Sync>;

pub struct ExportOtioOpts {
    pub project_dir: PathBuf,
    pub state: Arc<State>,
    pub sequence_id: String,
    /// Output `.otio` path (absolute, or relative to the project dir). Never overwrites: `-2`, `-3`, … is appended.
    pub out: PathBuf,
    /// The prebuilt scene runtime (P6).
    pub runtime_js: PathBuf,
    pub cancel: Option<CancellationToken>,
    pub on_progress: Option<OtioProgress>,
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("aborted")]
    Cancelled,
    #[error(transparent)]
    Render(RenderError),
    #[error("{0}")]
    Otio(String),
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// Every scene item reachable from the sequence (through nested sequence items, also on muted tracks), once per
/// item id, in timeline order.
fn collect_scenes<'a>(
    state: &'a State,
    id: &str,
    seen: &mut HashSet<String>,
    out: &mut IndexMap<String, &'a SceneItem>,
) {
    if !seen.insert(id.to_string()) {
        return;
    }
    let Some(seq) = state.sequences.get(id) else {
        return;
    };
    for t in &seq.tracks {
        for it in &t.items {
            match it {
                Item::Scene(s) => {
                    out.insert(s.id.clone(), s);
                }
                Item::Sequence(n) => collect_scenes(state, &n.sequence, seen, out),
                _ => {}
            }
        }
    }
}

/// Writes `out` exclusively (create-new); on a name clash tries the next `-N`. Returns the path written.
pub(crate) async fn write_unique(out: &Path, data: &str) -> io::Result<PathBuf> {
    if let Some(dir) = out.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let ext = out
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let stem = out.with_extension("");
    let mut candidate = unique_out_file(out).await;
    for n in 2u64.. {
        // Flushed: below, before its name is told. Never a rename: that would replace a file made meanwhile.
        let opened = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
            .await;
        match opened {
            Ok(mut file) => {
                use tokio::io::AsyncWriteExt;
                file.write_all(data.as_bytes()).await?;
                file.sync_all().await?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let mut name = stem.clone().into_os_string();
                name.push(format!("-{n}{ext}"));
                candidate = PathBuf::from(name);
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!("an unbounded range always finds a free name")
}

/// Renders the sequence's scenes (one shared Chrome) and writes the `.otio` file. Resolves to the written path.
pub async fn export_otio(o: ExportOtioOpts) -> Result<PathBuf, ExportError> {
    let state = o.state.clone();
    if !state.sequences.contains_key(&o.sequence_id) {
        return Err(ExportError::Otio(format!(
            "sequence {} not found",
            o.sequence_id
        )));
    }
    let cancel = o.cancel.clone().unwrap_or_default();
    let mut scenes = IndexMap::new();
    collect_scenes(&state, &o.sequence_id, &mut HashSet::new(), &mut scenes);
    let mut scene_files: HashMap<String, String> = HashMap::new();
    if !scenes.is_empty() {
        let browser = tokio::select! {
            b = SceneBrowser::launch() => Arc::new(b.map_err(ExportError::Render)?),
            () = cancel.cancelled() => return Err(ExportError::Cancelled),
        };
        let count = scenes.len() as f64;
        let p = &state.project;
        let result: Result<(), ExportError> = async {
            for (k, (id, s)) in scenes.iter().enumerate() {
                if cancel.is_cancelled() {
                    return Err(ExportError::Cancelled);
                }
                let mut r = SceneRenderReq::new(
                    &o.project_dir,
                    s.src.clone(),
                    p.fps,
                    p.width as u32,
                    p.height as u32,
                    (s.r#in + s.duration.max(1)) as u32,
                );
                // The item's part of the scene: from its in point, its duration long.
                r.start_frame = s.r#in as u32;
                r.frames = Some(s.duration.max(1) as u32);
                r.props = Value::Object(s.props.clone());
                r.browser = Some(browser.clone());
                r.cancel = Some(cancel.clone());
                r.runtime_js = Some(o.runtime_js.clone());
                if let Some(cb) = o.on_progress.clone() {
                    r.on_progress = Some(Box::new(move |f| cb(0.95 * ((k as f64 + f) / count))));
                }
                // R21: use the returned path.
                let out = render_scene(r).await.map_err(map_render)?;
                scene_files.insert(id.clone(), abs(&out.out_file));
            }
            Ok(())
        }
        .await;
        match Arc::try_unwrap(browser) {
            Ok(b) => b.close().await,
            Err(b) => drop(b),
        }
        result?;
    }
    // Asset paths are resolved against the project dir by `to_otio` (absolute file URLs).
    let opts = OtioOptions {
        scene_files,
        project_dir: Some(o.project_dir.to_string_lossy().into_owned()),
    };
    let seq_id = o.sequence_id.clone();
    let text = tokio::task::spawn_blocking(move || {
        to_otio(&state, &seq_id, &opts)
            .map(|doc| serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n")
    })
    .await
    .map_err(io::Error::other)?
    .map_err(|e| ExportError::Otio(e.to_string()))?;
    if let Some(cb) = &o.on_progress {
        cb(0.98);
    }
    let written = write_unique(&resolve(&o.project_dir, &o.out), &text).await?;
    if let Some(cb) = &o.on_progress {
        cb(1.0);
    }
    Ok(written)
}

fn abs(p: &Path) -> String {
    resolve(Path::new("."), p).to_string_lossy().into_owned()
}

fn map_render(e: RenderError) -> ExportError {
    match e {
        RenderError::Cancelled => ExportError::Cancelled,
        other => ExportError::Render(other),
    }
}

impl ProjectService {
    /// Exports a sequence as an OpenTimelineIO file; scenes are rendered to clips first (GPU lane). The job's result
    /// is the written path.
    pub fn export_otio(&self, sequence_id: &str, out_file: &str) -> ApiResult<Job> {
        let (dir, state) = self.require()?;
        let Some(seq) = state.sequences.get(sequence_id) else {
            return Err(ApiError::not_found(format!(
                "sequence {sequence_id} not found"
            )));
        };
        let out = resolve(&dir, out_file);
        let label = format!(
            "Export {} → {}",
            seq.name,
            out.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        let file = out
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (seq_id, runtime_js) = (sequence_id.to_string(), self.scene_runtime().to_path_buf());
        Ok(self.jobs().add(
            JobSpec::new("export-otio", label, true, move |ctx| async move {
                let c = ctx.clone();
                let r = export_otio(ExportOtioOpts {
                    project_dir: dir,
                    state,
                    sequence_id: seq_id,
                    out,
                    runtime_js,
                    cancel: Some(ctx.cancel_token()),
                    on_progress: Some(Arc::new(move |f| c.progress(f))),
                })
                .await;
                match r {
                    Ok(p) => Ok(json!(p.to_string_lossy())),
                    Err(ExportError::Cancelled) => Err(JobError::Cancelled),
                    Err(e) => Err(JobError::failed(e)),
                }
            })
            .about(file),
        ))
    }
}
