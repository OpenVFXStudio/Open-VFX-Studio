//! Saving a stopped recording (and placing an interrupted one from recovery): each source's raw file is remuxed into
//! a seekable file beside it, imported as media and, with the timeline on, placed on new tracks, all in one undoable
//! run named for the local time it started ("Recording 14:32"). The manifest is the record: the request body is not.
//!
//! The result: `{assets: [{source, asset, file}], tracks: [{source, track}], clips: [{source, clip}], micAsset?,
//! skipped: [source], keptRaw?: [source], endedEarly?: [source], muted?: [clip]}` (`endedEarly`: a device that went away
//! while it recorded; `muted`: the older takes a voice silenced). A source with nothing on disk is skipped. One ffmpeg cannot remux is
//! imported as its raw `.mkv`/`.webm` file when ffprobe says it plays (listed in `keptRaw`), else skipped (its raw
//! file is kept); none left is `CannotSave` when a file had bytes that would not remux (the folder stays for recovery),
//! else `NothingRecorded` (the folder is removed when it holds only empty files and the manifest).
//! On any other failure the manifest keeps its state (`recording`/`stopped`), so recovery offers it again; on success
//! it says `done`. The run is begun without the holds on direct edits (a person's recording saved while an agent
//! works); an agent's recording saved after Stop is saved as the user (the studio's default actor).
use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use ovs_project::{Actor, Asset, UndoTarget};
use serde_json::{Value, json};

use super::manifest::{self, MANIFEST};
use super::place::{Placed, place_ops, voice_ops};
use super::project_changed;
use super::state::SourceKind;
use crate::errors::{ApiError, ApiResult};
use crate::server::AppState;
use crate::service::{default_actor, system_actor};

fn kind_name(kind: SourceKind) -> Value {
    serde_json::to_value(kind).unwrap_or(Value::Null)
}

/// A file name the manifest may name: one plain name inside the folder.
fn plain(file: &str) -> bool {
    !file.is_empty()
        && file != "."
        && file != ".."
        && file != MANIFEST
        && !file.contains(['/', '\\', ':', '\0'])
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

async fn len_of(p: &Path) -> Option<u64> {
    tokio::fs::metadata(p)
        .await
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

/// One source ready to import: its seekable file and its recorder-clock start.
struct Ready {
    kind: SourceKind,
    file: PathBuf,
    start_ms: Option<f64>,
}

/// Saves the recording in `dir` (project-relative, `media/recordings/<folder>`) of `project` (absolute): see the
/// module. Claims the folder first (409 `RecordingBusy` while another save or placing of it runs).
pub async fn finish(
    app: &AppState,
    project: &Path,
    dir: &str,
    by: &Actor,
    timeline: bool,
    sequence: &str,
) -> ApiResult<Value> {
    let _claim = app.recording.claim(project.join(dir))?;
    finish_claimed(app, project, dir, by, timeline, sequence).await
}

/// [`finish`], for a caller already holding the folder's claim.
pub async fn finish_claimed(
    app: &AppState,
    project: &Path,
    dir: &str,
    by: &Actor,
    timeline: bool,
    sequence: &str,
) -> ApiResult<Value> {
    // Into the project it was recorded in, and nowhere else.
    let changed = || {
        project_changed(
            "Another project is open. The recording is kept in its own project; OVS offers it there.",
        )
    };
    if !app
        .svc
        .dir()
        .is_some_and(|d| super::same_folder(&d, project))
    {
        return Err(changed());
    }
    let folder = project.join(dir);
    let f = folder.clone();
    let mut m = blocking(move || manifest::read(&f)).await?.map_err(|e| {
        ApiError::new(
            StatusCode::CONFLICT,
            "NoManifest",
            format!("cannot read {dir}/{MANIFEST}: {e}"),
        )
    })?;

    let mut ready: Vec<Ready> = vec![];
    let mut skipped: Vec<SourceKind> = vec![];
    // Sources imported as their raw file: the remux failed but the file plays.
    let mut kept_raw: Vec<SourceKind> = vec![];
    let mut empty: Vec<PathBuf> = vec![];
    // The first remux failure: with nothing else saved, it is what the user is told (not "nothing was recorded").
    let mut unsaved: Option<String> = None;
    for s in &m.sources {
        if !plain(&s.file) || ready.iter().any(|r| r.kind == s.kind) {
            skipped.push(s.kind);
            continue;
        }
        let raw = folder.join(&s.file);
        let mut name = ovs_media::final_name(&s.file);
        if m.voice.is_some() {
            name = manifest::voice_file(&m, &name);
        }
        let fin = folder.join(name);
        // The disk is the record of what was captured (the manifest's byte counts lag behind a crash).
        match len_of(&raw).await {
            // A save cut short after its remux: the seekable file is already there.
            None if raw != fin && len_of(&fin).await.is_some_and(|n| n > 0) => {}
            None => {
                skipped.push(s.kind);
                continue;
            }
            Some(0) => {
                empty.push(raw);
                skipped.push(s.kind);
                continue;
            }
            Some(_) => {
                if let Err(e) = ovs_media::remux(&raw, &fin).await {
                    // The raw file stays: recovery or the user may still get something out of it.
                    eprintln!("warning: recording {dir}: cannot remux {}: {e}", s.file);
                    // Playable as it is (ffprobe finds a duration): import the raw file itself rather than lose the source.
                    if ovs_media::probe(&raw)
                        .await
                        .is_ok_and(|p| p.duration_sec > 0.0)
                    {
                        kept_raw.push(s.kind);
                        ready.push(Ready {
                            kind: s.kind,
                            file: raw,
                            start_ms: s.start_ms,
                        });
                        continue;
                    }
                    unsaved.get_or_insert_with(|| e.to_string());
                    skipped.push(s.kind);
                    continue;
                }
                if raw != fin {
                    let _ = tokio::fs::remove_file(&raw).await;
                }
            }
        }
        ready.push(Ready {
            kind: s.kind,
            file: fin,
            start_ms: s.start_ms,
        });
    }
    if let Some(hook) = app.recording.after_remux() {
        hook().await;
    }
    if ready.is_empty() {
        // A raw file with bytes that would not remux (ffmpeg missing, a broken file): the folder stays (`stopped`),
        // so recovery offers it again.
        if let Some(e) = unsaved {
            return Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CannotSave",
                format!(
                    "OVS could not save the recording ({e}). What was recorded is kept; OVS offers it when the project opens."
                ),
            ));
        }
        // Only empty files (and the manifest): nothing to recover, so recovery never offers it.
        let f = folder.clone();
        blocking(move || manifest::remove_if_unused(&f)).await?;
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "NothingRecorded",
            "Nothing was recorded.",
        ));
    }

    let voice = m.voice_place().filter(|_| timeline);
    let name = format!(
        "{} {}",
        if voice.is_some() {
            "Voice"
        } else {
            "Recording"
        },
        manifest::local_hm(m.started_at, m.utc_offset_min)
    );
    // The recording is the user's media: it lands like a job they started, without the holds on direct edits (a
    // person's while an agent works). An agent the user stopped may not edit: it lands as the user's.
    let by = if app.svc.check_stopped(by).is_err() {
        &default_actor()
    } else {
        by
    };
    // The remux may have taken long: still the same project? (Imports go by absolute path.) The remuxed files stay;
    // recovery places them in their own project.
    if !app
        .svc
        .dir()
        .is_some_and(|d| super::same_folder(&d, project))
    {
        return Err(changed());
    }
    let run = app.svc.begin_job_run(by, &name)?;
    let placed = import_and_place(
        app,
        &run.id,
        &name,
        by,
        &ready,
        timeline.then_some(sequence),
        voice,
    )
    .await;
    let _ = app.svc.end_run(&run.id);
    let (assets, tracks, clips, muted) = match placed {
        Ok(x) => x,
        Err(e) => {
            // Take back what got in, so recovery places it whole later.
            let _ = app.svc.undo(
                &UndoTarget::Run {
                    run_id: run.id.clone(),
                },
                true,
                &system_actor(),
            );
            return Err(e);
        }
    };

    let early: Vec<Value> = m
        .sources
        .iter()
        .filter(|s| s.ended_early)
        .map(|s| kind_name(s.kind))
        .collect();
    m.state = "done".into();
    let f = folder.clone();
    if let Err(e) = blocking(move || {
        for p in empty {
            let _ = std::fs::remove_file(p);
        }
        manifest::write(&f, &m)
    })
    .await?
    {
        eprintln!("warning: recording {dir}: cannot mark {MANIFEST} done: {e}");
    }

    let pairs = |key: &str, list: &[(SourceKind, String)]| -> Vec<Value> {
        list.iter()
            .map(|(k, id)| json!({ "source": kind_name(*k), key: id }))
            .collect()
    };
    let mut result = json!({
        "assets": assets
            .iter()
            .map(|(k, a)| json!({ "source": kind_name(*k), "asset": a.id, "file": a.path }))
            .collect::<Vec<_>>(),
        "tracks": pairs("track", &tracks),
        "clips": pairs("clip", &clips),
        "skipped": skipped.iter().map(|k| kind_name(*k)).collect::<Vec<_>>(),
    });
    if !muted.is_empty() {
        result["muted"] = json!(muted);
    }
    if !kept_raw.is_empty() {
        result["keptRaw"] = json!(kept_raw.iter().map(|k| kind_name(*k)).collect::<Vec<_>>());
    }
    if !early.is_empty() {
        result["endedEarly"] = json!(early);
    }
    if let Some((_, a)) = assets.iter().find(|(k, _)| *k == SourceKind::Mic) {
        result["micAsset"] = json!(a.id);
    }
    Ok(result)
}

/// Saves the recordings that waited for the open project ([`super::RecorderHub::take_waiting`]) into it, in the
/// background, each as a stopped recording is saved. One that fails stays `stopped`: recovery offers it.
pub fn place_waiting(app: &AppState) {
    let Some(project) = app.svc.dir() else { return };
    for (mut w, claim) in app.recording.take_waiting(&project) {
        // Spelled as the project was opened (imports go by path).
        w.project = project.clone();
        let app = app.clone();
        tokio::spawn(async move {
            let out =
                finish_claimed(&app, &w.project, &w.dir, &w.by, w.timeline, &w.sequence).await;
            match out {
                Ok(_) => {
                    drop(claim);
                    app.svc.emit(&crate::events::CoreEvent::RecordingAdded {
                        id: w.id.clone(),
                        project: w.project.to_string_lossy().into_owned(),
                        project_name: super::project_name(&w.project),
                    })
                }
                // Another project opened meanwhile: it waits for its own again (waiting before the claim goes).
                Err(e) if e.code == "ProjectChanged" => {
                    app.recording.wait_again(w, claim);
                    place_waiting(&app);
                }
                Err(e) => {
                    drop(claim);
                    eprintln!(
                        "warning: recording {}: not added to its project: {}",
                        w.dir, e.message
                    )
                }
            }
        });
    }
}

type Placement = (
    Vec<(SourceKind, Asset)>,
    Vec<(SourceKind, String)>,
    Vec<(SourceKind, String)>,
    // The older takes a voice silenced.
    Vec<String>,
);

/// Imports the files in run `run` and, with a `sequence`, places them on it (the main one if it is gone). `voice`: the
/// frame it began at and the ms of its file before that ([`manifest::Manifest::voice_place`]).
async fn import_and_place(
    app: &AppState,
    run: &str,
    name: &str,
    by: &Actor,
    ready: &[Ready],
    sequence: Option<&str>,
    voice: Option<(i64, f64)>,
) -> ApiResult<Placement> {
    let paths: Vec<String> = ready
        .iter()
        .map(|r| r.file.to_string_lossy().into_owned())
        .collect();
    // A take is known as one by its file: the next take there silences it.
    let meta = voice.map(|_| serde_json::Map::from_iter([("voice".to_string(), json!(true))]));
    let imported =
        crate::import::import_media_with(&app.svc, &paths, by, Some(run), meta.as_ref()).await?;
    let assets: Vec<(SourceKind, Asset)> = ready.iter().map(|r| r.kind).zip(imported).collect();
    let Some(sequence) = sequence else {
        return Ok((assets, vec![], vec![], vec![]));
    };
    // A start time not known (no chunk arrived) lines up with the earliest known one.
    let first = ready
        .iter()
        .filter_map(|r| r.start_ms)
        .fold(f64::INFINITY, f64::min);
    let first = if first.is_finite() { first } else { 0.0 };
    let placed: Vec<Placed> = assets
        .iter()
        .zip(ready)
        .map(|((kind, asset), r)| Placed {
            kind: *kind,
            asset: asset.clone(),
            start_ms: r.start_ms.unwrap_or(first),
        })
        .collect();
    let (_, state) = app.svc.require()?;
    let sequence = if state.sequences.contains_key(sequence) {
        sequence.to_string()
    } else {
        state.project.main_sequence.clone()
    };
    let p = match (voice, assets.first()) {
        (Some((at, before_ms)), Some((_, asset))) => {
            voice_ops(&state, &sequence, asset, at, before_ms)
        }
        _ => place_ops(&state, &sequence, &placed),
    }
    .map_err(ApiError::internal)?;
    app.svc.apply(&p.ops, by, Some(run), Some(name), None)?;
    Ok((assets, p.tracks, p.clips, p.muted))
}
