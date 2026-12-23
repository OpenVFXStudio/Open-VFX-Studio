//! `/media/source-frame`: the whole picture a clip shows at a moment, as it is in its file. What lies outside the frame can
//! only be pointed at there.
use axum::extract::State;
use axum::http::{HeaderMap, Uri, header};
use axum::response::{IntoResponse, Response};
use ovs_media::{TempDir, read_shown};
use ovs_project::AssetKind;

use super::reframe::source_at;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::JobError;
use crate::routes::{Query, media::own_page};
use crate::server::AppState;
use crate::vfx::{ffmpeg_within, find_clip};

/// Its longest side.
const SIDE: u32 = 1280;

/// `?item[&sequence]&at=<timeline frame>` → a JPEG. The file may lie anywhere, so only the studio's page reads it, as
/// `/media/asset`.
pub(super) async fn picture(
    State(app): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Response> {
    own_page(&headers)?;
    let q = Query::of(&uri);
    let item = (q.opt_str("item")?).ok_or_else(|| ApiError::invalid("item is required"))?;
    let at: i64 = (q.get("at")?.and_then(|v| v.parse().ok()))
        .ok_or_else(|| ApiError::invalid("at: a frame of the timeline"))?;
    let f = find_clip(&app.svc, &item, q.opt_str("sequence")?.as_deref())?;
    let at = at.clamp(f.clip.start, f.clip.start + f.clip.len() - 1);
    let mut args: Vec<std::ffi::OsString> = vec![];
    let mut vf = vec![];
    if f.src_kind != AssetKind::Image {
        let grid = (read_shown(&f.src_path, source_at(&f, at), 2, f.fps).await)
            .map_err(|e| ApiError::internal(format!("the picture could not be read: {e}")))?;
        args.extend(["-ss".into(), grid.ss.into(), "-t".into(), grid.t.into()]);
        vf = grid.filters;
    }
    vf.push(format!(
        "scale='min({SIDE},iw)':'min({SIDE},ih)':force_original_aspect_ratio=decrease:force_divisible_by=2"
    ));
    vf.push("format=yuvj420p".into());
    args.extend([
        "-i".into(),
        f.src_path.clone().into(),
        "-map".into(),
        "0:v:0".into(),
        "-an".into(),
        "-vf".into(),
        vf.join(",").into(),
        "-frames:v".into(),
        "1".into(),
        "-q:v".into(),
        "3".into(),
    ]);
    let failed = |e: String| ApiError::internal(format!("the picture could not be read: {e}"));
    let work = (TempDir::new_in(&f.dir.join("cache"), "source-frame").await)
        .map_err(|e| failed(e.to_string()))?;
    let file = work.path().join("frame.jpg");
    (ffmpeg_within(&args, &file, std::time::Duration::from_secs(20)).await).map_err(
        |e| match e {
            JobError::Failed(why) => failed(why),
            _ => failed("it was ended".into()),
        },
    )?;
    let bytes = std::fs::read(&file).map_err(|e| failed(e.to_string()))?;
    let how = [
        (header::CONTENT_TYPE, "image/jpeg"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    Ok((how, bytes).into_response())
}
