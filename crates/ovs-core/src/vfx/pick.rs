//! Picking a subject on the preview (spec § Making masks: Picking is interactive). While the Select tool is open
//! the core keeps one engine process with SAM loaded (`python -m ovs_engine serve`), so after the first click each
//! click answers fast. One session at a time; it ends when the tool closes or after it sits idle.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ovs_project::AssetKind;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::{Found, Target, ffmpeg, find_clip, pick_model, resolve_target};
use crate::errors::{ApiError, ApiResult};
use crate::models::Models;
use crate::process::{BoxRead, BoxWrite, ChildProc, spawn_with};
use crate::service::ProjectService;
use crate::track::steady::Steadying;

/// How long a session may sit unused before its engine stops.
pub const IDLE: Duration = Duration::from_secs(120);

pub struct Session {
    pub id: String,
    found: Found,
    /// The source frame picked on, and its source second.
    frame: PathBuf,
    at_sec: f64,
    /// The time on the timeline it was asked for: where the clip was then is where a click lands.
    asked_at: Option<f64>,
    n: usize,
    last: Instant,
    stdin: BoxWrite,
    stdout: tokio::io::Lines<BufReader<BoxRead>>,
    child: Box<dyn ChildProc>,
    /// How long one click may take before the session is given up.
    limit: Duration,
}

#[derive(Default)]
pub struct Picks {
    session: tokio::sync::Mutex<Option<Session>>,
}

fn failed(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::BAD_GATEWAY,
        "PickFailed",
        e.to_string(),
    )
}

/// How long loading the model may take, and one click by default.
const LOAD_LIMIT: Duration = Duration::from_secs(300);
pub const PICK_LIMIT: Duration = Duration::from_secs(60);

fn stopped(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::BAD_GATEWAY,
        "PickStopped",
        e.to_string(),
    )
}

/// One request and its answer, within `limit`. `PickStopped` means the engine is gone or hung: the session must end.
async fn send(s: &mut Session, v: Value, limit: Duration) -> ApiResult<Value> {
    match tokio::time::timeout(limit, exchange(s, v)).await {
        Ok(r) => r,
        Err(_) => Err(stopped(format!(
            "The model did not answer within {} s; the picking session was closed. Start it again.",
            limit.as_secs_f64().ceil()
        ))),
    }
}

async fn exchange(s: &mut Session, v: Value) -> ApiResult<Value> {
    s.stdin
        .write_all(format!("{v}\n").as_bytes())
        .await
        .map_err(stopped)?;
    s.stdin.flush().await.map_err(stopped)?;
    loop {
        let Some(line) = s.stdout.next_line().await.map_err(stopped)? else {
            return Err(stopped("the model stopped"));
        };
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue; // log output
        };
        if let Some(e) = v.get("error").and_then(Value::as_str) {
            return Err(failed(e));
        }
        if v.get("ready").is_some() || v.get("mask").is_some() {
            return Ok(v);
        }
    }
}

/// A PNG's width and height, from its header.
fn png_size(path: &std::path::Path) -> Option<(f64, f64)> {
    use std::io::Read;
    let mut b = [0u8; 24];
    std::fs::File::open(path).ok()?.read_exact(&mut b).ok()?;
    if &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
    let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
    (w > 0 && h > 0).then_some((f64::from(w), f64::from(h)))
}

/// The session's frame and mask pictures (`cache/pick/<id>-*`).
fn forget_files(s: &Session) {
    let dir = s.found.dir.join("cache").join("pick");
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if e.file_name()
                .to_string_lossy()
                .starts_with(&format!("{}-", s.id))
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

async fn end(mut s: Session) {
    forget_files(&s);
    let _ = s.stdin.write_all(b"{\"op\":\"quit\"}\n").await;
    let _ = s.stdin.shutdown().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), s.child.wait()).await;
    let _ = s.child.kill_tree().await;
}

impl Picks {
    /// Starts a session on the clip's frame at `at_sec` (timeline seconds; none = the clip's middle).
    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        self: &Arc<Self>,
        m: &Arc<Models>,
        svc: &ProjectService,
        item: &str,
        sequence: Option<&str>,
        at_sec: Option<f64>,
        idle: Option<Duration>,
        limit: Option<Duration>,
    ) -> ApiResult<Value> {
        let mut f = find_clip(svc, item, sequence)?;
        let recipe = pick_model(m, "sam-mask")?;
        self.stop(None).await;
        let id = crate::jobs::random_uuid();
        let src_at = f.source_sec(at_sec);
        let dir = f.dir.join("cache").join("pick");
        std::fs::create_dir_all(&dir).map_err(|e| ApiError::internal(e.to_string()))?;
        let frame = dir.join(format!("{id}-frame.png"));
        let mut args: Vec<std::ffi::OsString> = ovs_media::KEEP_FILTERS.map(Into::into).into();
        let mut vf = vec![];
        if f.src_kind != AssetKind::Image {
            // The picture shown at that frame, which in a still stretch is an earlier one.
            let first = (src_at * f.fps).round() as i64;
            let grid = ovs_media::read_shown(&f.src_path, first, 1, f.fps)
                .await
                .map_err(|e| failed(e.to_string()))?;
            args.extend(["-ss".into(), grid.ss.into(), "-t".into(), grid.t.into()]);
            vf = grid.filters;
        }
        args.extend(["-i".into(), f.src_path.clone().into_os_string()]);
        // Its colours as they are shown: an HDR recording's own signal is pale, and the objects in it harder to tell apart.
        if let Ok(p) = ovs_media::probe(&f.src_path).await {
            vf.push((p.colours().read_picture()).map_err(|e| failed(e.to_string()))?);
        }
        if !vf.is_empty() {
            args.extend(["-vf".into(), vf.join(",").into()]);
        }
        args.extend(["-frames:v".into(), "1".into()]);
        ffmpeg(&args, &frame)
            .await
            .map_err(|e| failed(format!("{e:?}")))?;
        // Clicks land on this frame as decoded (a phone video's turn applied), whatever size the asset says.
        if let Some(size) = png_size(&frame) {
            f.src_size = size;
        }
        // SAM needs the GPU: the engine parks its parts first. A model install holding the engine is not waited for.
        if m.engines.installing() {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "Busy",
                "A model is being installed; pick again when it finishes.",
            ));
        }
        m.engines.make_room().await;
        let checked = crate::models::checked::before_run(m, &recipe, None).await;
        let checked = checked.map_err(|e| {
            use crate::jobs::JobError;
            let code = match &e {
                JobError::Refused { code, .. } => code.clone(),
                _ => "PickFailed".into(),
            };
            let words = e.message().unwrap_or_default();
            ApiError::new(axum::http::StatusCode::CONFLICT, &code, words)
        })?;
        let runs = crate::models::install::Runs::Model(checked);
        let mut spec = crate::models::install::engine_spec(m, "serve", runs).stdin_piped();
        spec = m.paths.apply_env(spec);
        let mut sp = spawn_with(m.spawner.clone(), spec).await.map_err(failed)?;
        let (Some(stdin), Some(stdout)) = (sp.stdin.take(), sp.stdout.take()) else {
            return Err(failed("the model could not be started"));
        };
        let steadied = f.clip.steady.map(|_| {
            let (s, frame) = Steadying::at(&f, src_at);
            let m = s.motion(frame);
            json!({ "x": m.x, "y": m.y / s.tall(), "turn": m.turn, "size": m.size })
        });
        let mut s = Session {
            id: id.clone(),
            found: f,
            frame,
            at_sec: src_at,
            asked_at: at_sec,
            n: 0,
            last: Instant::now(),
            stdin,
            stdout: BufReader::new(stdout).lines(),
            child: sp.child,
            limit: limit.unwrap_or(PICK_LIMIT),
        };
        if let Err(e) = send(
            &mut s,
            json!({ "op": "load", "repo": recipe.repo, "revision": recipe.revision, "remoteCode": recipe.remote_code }),
            LOAD_LIMIT,
        )
        .await
        {
            end(s).await;
            return Err(e);
        }
        *self.session.lock().await = Some(s);
        let me = Arc::downgrade(self);
        let sid = id.clone();
        tokio::spawn(async move {
            let limit = idle.unwrap_or(IDLE);
            loop {
                tokio::time::sleep(limit / 4).await;
                let Some(p) = me.upgrade() else { return };
                let mut g = p.session.lock().await;
                let expired = match g.as_ref() {
                    Some(s) if s.id == sid => s.last.elapsed() >= limit,
                    _ => return,
                };
                if expired {
                    let s = g.take();
                    drop(g);
                    if let Some(s) = s {
                        end(s).await;
                    }
                    return;
                }
            }
        });
        // The frame, so the studio shows what is picked on under the tool.
        // A steadied clip shows it moved: the studio draws the frame and the mask so too.
        Ok(
            json!({ "session": id, "atSec": src_at, "frame": format!("cache/pick/{id}-frame.png"),
            "steadied": steadied }),
        )
    }

    /// One click or box on the session's frame → the mask picture (project path, for /media).
    pub async fn point(
        &self,
        svc: &ProjectService,
        session: &str,
        target: &Target,
    ) -> ApiResult<Value> {
        let mut g = self.session.lock().await;
        let s = g
            .as_mut()
            .filter(|s| s.id == session)
            .ok_or_else(|| ApiError::not_found("that picking session ended; start it again"))?;
        s.last = Instant::now();
        let hint = resolve_target(svc, &s.found, Some(target), s.asked_at)?;
        s.n += 1;
        let rel = format!("cache/pick/{}-{}.png", s.id, s.n);
        let out = s.found.dir.join(&rel);
        let mut req = json!({ "op": "pick", "image": s.frame.to_string_lossy(), "out": out.to_string_lossy() });
        if let Some(b) = hint.r#box {
            req["box"] = json!(b);
        }
        if !hint.points.is_empty() {
            req["points"] = json!(
                hint.points
                    .iter()
                    .map(|(x, y, k)| json!({ "x": x, "y": y, "keep": k }))
                    .collect::<Vec<_>>()
            );
        }
        let limit = s.limit;
        match send(s, req, limit).await {
            Ok(_) => Ok(json!({ "mask": rel, "atSec": s.at_sec })),
            Err(e) => {
                // A hung or stopped engine ends the session (its GPU memory is freed, the tool can start again).
                if e.code == "PickStopped"
                    && let Some(mut s) = g.take()
                {
                    // Hung: no polite quit, it would not be read.
                    forget_files(&s);
                    let _ = s.child.kill_tree().await;
                }
                Err(e)
            }
        }
    }

    /// Ends the session (`None`: whichever is open).
    pub async fn stop(&self, session: Option<&str>) {
        let mut g = self.session.lock().await;
        if g.as_ref()
            .is_some_and(|s| session.is_none_or(|id| id == s.id))
            && let Some(s) = g.take()
        {
            end(s).await;
        }
    }
}
