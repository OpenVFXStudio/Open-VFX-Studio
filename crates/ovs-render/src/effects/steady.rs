//! A steadied clip in the render: each picture of its span moved as [`ovs_media::track::steady`] works out, before its
//! page effects. The preview plays a proxy made with the same code (`ovs-core`'s `track`), so both show one picture.
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ovs_media::track::{
    Moves, MovesReq, Progress, moves_dir, moves_kept, moves_of, moves_read, steady, warp_rgba,
};
use ovs_media::{CancellationToken, last_frame, picture_facts};

use crate::compose::resolve::{Layer, LayerSource};
use crate::js::{js_num, js_round};
use crate::scene::{RenderError, sha};
use crate::speed_media::stamp;

/// Where the project keeps how `src`'s picture moves at `fps`, as long as the file is the same.
pub fn track_dir(project_dir: &Path, src: &Path, fps: f64) -> io::Result<PathBuf> {
    let stamp = stamp(src)?;
    let fps = js_num(fps);
    let mut of = vec![&b"moves-1"[..], stamp.as_bytes(), fps.as_bytes()];
    if picture_facts(src).is_some_and(|f| f.sparse) {
        // Those measured before could miss the picture that stands still.
        of.push(b"stills");
    }
    let key = sha(&of);
    Ok(moves_dir(project_dir, &key))
}

/// The moves that steadying source frames `range` of `src` needs, measured now where the project has none yet.
pub async fn steady_moves(
    project_dir: &Path,
    src: &Path,
    range: (i64, i64),
    fps: f64,
    cancel: &CancellationToken,
    progress: Option<Progress>,
) -> Result<Moves, RenderError> {
    let dir = track_dir(project_dir, src, fps)?;
    Ok(moves_of(MovesReq {
        dir: &dir,
        src,
        range: steady::needs(range, fps),
        fps,
        cancel,
        progress,
    })
    .await?)
}

/// [`steady_moves`] when the project has them all. Blocking.
pub fn steady_read(project_dir: &Path, src: &Path, range: (i64, i64), fps: f64) -> Option<Moves> {
    moves_read(
        &track_dir(project_dir, src, fps).ok()?,
        steady::needs(range, fps),
    )
}

/// Whether [`steady_moves`] has nothing left to measure. Blocking.
pub fn steady_kept(project_dir: &Path, src: &Path, range: (i64, i64), fps: f64) -> bool {
    track_dir(project_dir, src, fps).is_ok_and(|d| moves_kept(&d, steady::needs(range, fps)))
}

/// The source frame each of the `n` frames of `l` from its frame `from` on shows, as the graph reads them; of a `smooth` clip
/// with its fraction, for a picture between two.
fn shown_frames(l: &Layer, fps: f64, from: i64, n: i64, smooth: bool) -> Vec<f64> {
    let first = match &l.source {
        LayerSource::File { in_sec, .. } => js_round(in_sec * fps) as i64,
        _ => 0,
    };
    (from..from + n)
        .map(|t| match l.time_map() {
            Some(tm) if smooth => crate::smooth::place(tm, t as f64),
            Some(tm) => tm.shown_frame(t as f64) as f64,
            None => (first + t) as f64,
        })
        .map(|f| {
            l.hold
                .map_or(f, |h| f.clamp(h.from as f64, (h.to - 1) as f64))
        })
        .collect()
}

/// What moves the pictures of one span.
pub(super) struct Steadying {
    moves: Moves,
    shown: Vec<f64>,
    steady: steady::Steady,
    fps: f64,
    /// The clip's picture in the frame, and its height over its width.
    rect: [u32; 4],
    tall: f64,
    width: u32,
}

impl Steadying {
    /// For the `n` frames of `l` from its frame `from` on, or `None` when it is not steadied. Its moves are measured
    /// first when the project has none (`progress`), from the file itself, never a proxy.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn of(
        l: &Layer,
        project_dir: &Path,
        (from, n): (i64, i64),
        fps: f64,
        picture: (f64, f64),
        rect: [u32; 4],
        width: u32,
        smooth: bool,
        cancel: &CancellationToken,
        progress: Option<Progress>,
    ) -> Result<Option<Arc<Steadying>>, RenderError> {
        let (Some(s), LayerSource::File { file, .. }) = (l.steady, &l.source) else {
            return Ok(None);
        };
        let mut shown = shown_frames(l, fps, from, n, smooth);
        // After the last picture that one stands still, moved as it was.
        if let Some(end) = picture_facts(Path::new(file)).and_then(|f| f.pictures_end) {
            let last = last_frame(end, fps) as f64;
            shown.iter_mut().for_each(|f| *f = f.min(last));
        }
        let (Some(a), Some(b)) = (
            shown.iter().copied().reduce(f64::min),
            shown.iter().copied().reduce(f64::max),
        ) else {
            return Ok(None);
        };
        let range = (a.floor() as i64, b.ceil() as i64 + 1);
        let moves =
            steady_moves(project_dir, Path::new(file), range, fps, cancel, progress).await?;
        Ok(Some(Arc::new(Steadying {
            moves,
            shown,
            steady: steady::Steady {
                amount: s.amount,
                zoom: s.zoom,
            },
            fps,
            rect,
            tall: picture.1 / picture.0,
            width,
        })))
    }

    /// Frame `k` of the span, steadied. Blocking.
    pub(super) fn frame(&self, k: usize, rgba: Vec<u8>) -> Vec<u8> {
        let m = steady::steadied_at(&self.moves, self.shown[k], self.steady, self.tall, self.fps);
        let mut out = Vec::with_capacity(rgba.len());
        warp_rgba(&rgba, &mut out, self.width, self.rect, &m);
        out
    }
}

/// Waits for `find`, telling `tell` a few times a second that it goes on.
pub(super) async fn watched<T>(find: impl Future<Output = T>, tell: impl Fn()) -> T {
    tokio::pin!(find);
    loop {
        tokio::select! {
            r = &mut find => return r,
            () = tokio::time::sleep(std::time::Duration::from_millis(200)) => tell(),
        }
    }
}
