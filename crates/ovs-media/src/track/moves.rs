//! How the whole picture moves from each frame to the next (the camera), measured once a file and kept.
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::fit::{Pair, fit_points};
use super::frames::{grey_frames, small_size};
use super::{Grey, Motion};
use crate::{CancellationToken, MediaError, Result, probe};

/// Hears the share done, 0..1.
pub type Progress = Arc<dyn Fn(f64) + Send + Sync>;

/// How the picture's content went from the frame before to this one, and how sure that is: the share of the places
/// looked at that agree, 0 when nothing could be made out (a cut, a flat or black picture, the file's first frame).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    pub motion: Motion,
    pub sure: f64,
}

impl Move {
    pub const UNKNOWN: Move = Move {
        motion: Motion::STILL,
        sure: 0.0,
    };
}

/// Moves of the frames from `first` on: `moves[k]` is from frame `first + k - 1` to `first + k`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Moves {
    pub first: i64,
    pub moves: Vec<Move>,
}

impl Moves {
    /// The move into `frame`; unknown outside what was measured.
    pub fn at(&self, frame: i64) -> Move {
        usize::try_from(frame - self.first)
            .ok()
            .and_then(|k| self.moves.get(k))
            .copied()
            .unwrap_or(Move::UNKNOWN)
    }
}

/// Cells the picture is looked at in, one place each.
const COLS: usize = 12;
const ROWS: usize = 7;
/// Points agree when they are this near, in measured pixels.
const NEAR: f64 = 0.7;
/// Fewer agreeing places than this say nothing.
const FEWEST: usize = 6;

/// How `b`'s picture lies against `a`'s; `tall` is the true picture's height over its width.
fn between(a: &Grey, b: &Grey, tall: f64) -> Move {
    let (w, h) = a.size();
    let (wf, hf) = (w as f64, h as f64);
    // A pixel's middle, from the picture's, in shares of its width.
    let share = |(x, y): (f32, f32)| {
        (
            (f64::from(x) + 0.5) / wf - 0.5,
            ((f64::from(y) + 0.5) / hf - 0.5) * tall,
        )
    };
    let (cols, rows) = if w >= h { (COLS, ROWS) } else { (ROWS, COLS) };
    let places = a.places([0.0, 0.0, w as f32, h as f32], cols, rows);
    let pairs: Vec<Pair> = places
        .iter()
        .filter_map(|&p| a.follow(b, p, p).map(|(q, _)| (share(p), share(q))))
        .collect();
    match fit_points(&pairs, NEAR / wf) {
        Some(f) if f.agree >= FEWEST => Move {
            motion: f.motion,
            sure: f.agree as f64 / places.len() as f64,
        },
        _ => Move::UNKNOWN,
    }
}

struct Measuring {
    before: Option<(Vec<u8>, Grey)>,
    moves: Vec<Move>,
}

/// Measures the moves into frames `[from, to)` of `src` (at `fps`, on the file's grid), reading the frame before them
/// too. Fewer when the file ends first.
pub async fn picture_moves(
    src: &Path,
    (from, to): (i64, i64),
    fps: f64,
    cancel: &CancellationToken,
    progress: Option<Progress>,
) -> Result<Vec<Move>> {
    let info = probe(src).await?;
    let (Some(w), Some(h)) = (info.width, info.height) else {
        return Err(MediaError::Invalid(format!(
            "{} has no picture",
            src.display()
        )));
    };
    let (w, h) = if info.turned { (h, w) } else { (w, h) };
    let tall = f64::from(h) / f64::from(w);
    let (sw, sh) = small_size(w, h);
    let start = (from - 1).max(0);
    let n = to - start;
    let state = Measuring {
        before: None,
        moves: if from <= 0 {
            vec![Move::UNKNOWN]
        } else {
            vec![]
        },
    };
    let each = move |s: &mut Measuring, k: i64, bytes: Vec<u8>| {
        let grey = |b: &[u8]| Grey::new(sw as usize, sh as usize, b);
        s.before = Some(match s.before.take() {
            Some((was, g)) if was == bytes => {
                // The same picture twice (a slower source on the project's grid).
                s.moves.push(Move {
                    motion: Motion::STILL,
                    sure: 1.0,
                });
                (was, g)
            }
            Some((_, g)) => {
                let now = grey(&bytes);
                s.moves.push(between(&g, &now, tall));
                (bytes, now)
            }
            None => {
                let now = grey(&bytes);
                (bytes, now)
            }
        });
        if let Some(p) = &progress {
            p((k - start + 1) as f64 / n as f64);
        }
        ControlFlow::Continue(())
    };
    let (state, _) = grey_frames(src, (start, n), fps, (sw, sh), cancel, state, each).await?;
    Ok(state.moves)
}

/// Frames a kept file holds.
const BLOCK: i64 = 300;
/// Blocks measured in one go: what a cancelled measuring loses at most.
const AT_ONCE: usize = 8;

/// Where the moves of a file are kept in a project: `key` names the file, its stamp and the frame rate.
pub fn moves_dir(project_dir: &Path, key: &str) -> PathBuf {
    project_dir.join("cache").join("track").join(key)
}

/// What [`moves_of`] is asked for.
pub struct MovesReq<'a> {
    /// [`moves_dir`].
    pub dir: &'a Path,
    pub src: &'a Path,
    /// Frames `[from, to)` of the file at `fps`.
    pub range: (i64, i64),
    pub fps: f64,
    pub cancel: &'a CancellationToken,
    pub progress: Option<Progress>,
}

fn block_file(dir: &Path, block: i64) -> PathBuf {
    dir.join(format!("{block}.json"))
}

fn read_block(file: &Path) -> Option<Vec<Move>> {
    let rows: Vec<[f64; 5]> = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let moves = rows.into_iter().map(|[x, y, turn, size, sure]| Move {
        motion: Motion { x, y, turn, size },
        sure,
    });
    Some(moves.collect())
}

fn write_block(file: &Path, moves: &[Move]) -> Result<()> {
    // Seven places of a share of the width: a five-thousandth of a pixel.
    let short = |v: f64| (v * 1e7).round() / 1e7;
    let row = |m: &Move| {
        let Motion { x, y, turn, size } = m.motion;
        [x, y, turn, size, m.sure].map(short)
    };
    let rows: Vec<[f64; 5]> = moves.iter().map(row).collect();
    let text = serde_json::to_vec(&rows).map_err(std::io::Error::other)?;
    ovs_disk::write_whole(file, text)?;
    Ok(())
}

type Turn = Arc<tokio::sync::Mutex<()>>;

/// One measuring of a folder at a time: a preview and a render asking together measure it once.
fn turn_for(dir: &Path) -> Turn {
    static TURNS: Mutex<Option<HashMap<PathBuf, Turn>>> = Mutex::new(None);
    let mut all = TURNS.lock().unwrap_or_else(|p| p.into_inner());
    let all = all.get_or_insert_default();
    all.retain(|_, t| Arc::strong_count(t) > 1);
    all.entry(dir.to_path_buf()).or_default().clone()
}

/// The blocks of `range` that are not kept in `dir`. Blocking.
fn missing(dir: &Path, (from, to): (i64, i64)) -> Vec<i64> {
    (from.max(0) / BLOCK..=(to - 1).max(0) / BLOCK)
        .filter(|&b| read_block(&block_file(dir, b)).is_none())
        .collect()
}

/// Whether [`moves_of`] would measure nothing: all it needs is kept. Blocking.
pub fn moves_kept(dir: &Path, range: (i64, i64)) -> bool {
    missing(dir, range).is_empty()
}

/// The moves of `range`, read from the project's cache; what is missing is measured first and kept.
pub async fn moves_of(req: MovesReq<'_>) -> Result<Moves> {
    let from = req.range.0.max(0);
    let to = req.range.1.max(from + 1);
    let turn = turn_for(req.dir);
    let _turn = tokio::select! {
        t = turn.lock() => t,
        () = req.cancel.cancelled() => return Err(MediaError::Cancelled),
    };
    let todo = missing(req.dir, (from, to));
    let total = todo.len() as f64;
    let mut done = 0;
    while done < todo.len() {
        // The blocks that follow each other from here, at most AT_ONCE.
        let run = (1..AT_ONCE.min(todo.len() - done))
            .take_while(|&i| todo[done + i] == todo[done] + i as i64)
            .count()
            + 1;
        let first = todo[done];
        let (before, part) = (done as f64, run as f64);
        let progress = req
            .progress
            .clone()
            .map(|p| -> Progress { Arc::new(move |f| p((before + f * part) / total)) });
        let range = (first * BLOCK, (first + run as i64) * BLOCK);
        let found = picture_moves(req.src, range, req.fps, req.cancel, progress).await?;
        tokio::fs::create_dir_all(req.dir).await?;
        for i in 0..run {
            // Past the file's end a block is short or empty, and stays so while the file is the same.
            let a = (i * BLOCK as usize).min(found.len());
            let b = (a + BLOCK as usize).min(found.len());
            write_block(&block_file(req.dir, first + i as i64), &found[a..b])?;
        }
        done += run;
    }
    Ok(read(req.dir, (from, to)))
}

/// The blocks of `range`; what is not kept is unknown.
fn read(dir: &Path, (from, to): (i64, i64)) -> Moves {
    let mut moves = vec![];
    for b in from / BLOCK..=(to - 1) / BLOCK {
        let mut block = read_block(&block_file(dir, b)).unwrap_or_default();
        block.resize(BLOCK as usize, Move::UNKNOWN);
        moves.extend(block);
    }
    Moves {
        first: from / BLOCK * BLOCK,
        moves,
    }
}

/// The moves of `range` when all of them are kept, measuring nothing. Blocking.
pub fn moves_read(dir: &Path, (from, to): (i64, i64)) -> Option<Moves> {
    let range = (from.max(0), to.max(from.max(0) + 1));
    moves_kept(dir, range).then(|| read(dir, range))
}
