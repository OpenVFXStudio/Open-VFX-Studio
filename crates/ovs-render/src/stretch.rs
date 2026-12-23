//! Sound played slower or faster with its pitch kept, through any map of output to source: overlapping windows of the
//! source, each read where the map puts it, moved a little to continue the one before.
//!
//! ffmpeg's `atempo` did this before. It may move a window by half its length and lets the moves add up, so slowed
//! sound came late: a syllable 30 ms at half speed and 50 ms at a quarter, by another amount for each kind of sound,
//! and in silence the last digits of the level decided, so a Mac and a PC differed. Here a window is never further
//! than [`REACH`] from its place, a move has to earn its way ([`PULL`]), and in silence there is none.
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

/// The furthest a window is moved from its place, in seconds: half a period of the lowest voices and most basses.
const REACH: f64 = 0.01;
/// What moving a window all of [`REACH`] costs, against how alike the joined sounds are (1: the same, 0: not at all).
const PULL: f64 = 0.5;
/// The level (of 1) under which sound counts as silence for a window's place.
const QUIET: f64 = 1e-3;

/// A window at a sample rate: a twenty-fourth of a second, rounded up to a power of two.
fn window(sr: u32) -> i64 {
    i64::from((sr / 24).max(2).next_power_of_two())
}

/// How much source before a clip's first sample and after its last the stretch reads.
pub fn around(sr: u32) -> i64 {
    window(sr) / 2 + reach(sr)
}

fn reach(sr: u32) -> i64 {
    (REACH * f64::from(sr)).round() as i64
}

/// A raw f32le stereo file, read forward a block at a time; silence outside it.
pub struct Raw {
    file: Option<File>,
    len: i64,
    from: i64,
    buf: Vec<[f32; 2]>,
}

/// Samples read at a time.
const BLOCK: i64 = 1 << 16;

impl Raw {
    /// `None`: a source without sound.
    pub fn open(file: Option<File>) -> io::Result<Raw> {
        let len = match &file {
            Some(f) => (f.metadata()?.len() / 8) as i64,
            None => 0,
        };
        Ok(Raw {
            file,
            len,
            from: 0,
            buf: vec![],
        })
    }

    /// Samples `a..a + out.len()`.
    fn read(&mut self, a: i64, out: &mut [[f32; 2]]) -> io::Result<()> {
        out.fill([0.0; 2]);
        let (lo, hi) = (a.max(0), (a + out.len() as i64).min(self.len));
        let Some(file) = self.file.as_mut().filter(|_| lo < hi) else {
            return Ok(());
        };
        if lo < self.from || hi > self.from + self.buf.len() as i64 {
            let n = (hi - lo).max(BLOCK).min(self.len - lo);
            let mut bytes = vec![0u8; n as usize * 8];
            file.seek(SeekFrom::Start(lo as u64 * 8))?;
            file.read_exact(&mut bytes)?;
            let (all, _) = bytes.as_chunks::<8>();
            self.buf.clear();
            self.buf.extend(all.iter().map(|b| {
                [
                    f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
                ]
            }));
            self.from = lo;
        }
        let i = (lo - self.from) as usize;
        let n = (hi - lo) as usize;
        out[(lo - a) as usize..][..n].copy_from_slice(&self.buf[i..i + n]);
        Ok(())
    }
}

fn energy(s: &[[f32; 2]]) -> f64 {
    s.iter()
        .map(|v| f64::from(v[0]).powi(2) + f64::from(v[1]).powi(2))
        .sum()
}

/// How far into `near` (`reach` samples on each side of its place) the sound that best goes on like `like` starts,
/// from its place.
fn best_move(like: &[[f32; 2]], near: &[[f32; 2]], reach: i64) -> i64 {
    let n = like.len();
    let floor = 2.0 * n as f64 * QUIET * QUIET;
    let whole = energy(like);
    // The energy of every window of `near`, from running sums.
    let mut sums = Vec::with_capacity(near.len() + 1);
    sums.push(0.0f64);
    for v in near {
        sums.push(sums[sums.len() - 1] + energy(std::slice::from_ref(v)));
    }
    let worth = |by: i64, step: usize| {
        let i = (reach + by) as usize;
        let dot: f64 = like
            .iter()
            .zip(&near[i..i + n])
            .step_by(step)
            .map(|(a, b)| f64::from(a[0]) * f64::from(b[0]) + f64::from(a[1]) * f64::from(b[1]))
            .sum();
        let there = (sums[i + n] - sums[i]).max(0.0);
        step as f64 * dot / ((whole + floor) * (there + floor)).sqrt()
            - PULL * (by as f64 / reach as f64).powi(2)
    };
    // Roughly first, then to the sample around the best. A tie stays nearer its place.
    let pick = |all: &mut dyn Iterator<Item = i64>, step: usize| {
        let mut best = (f64::MIN, 0i64);
        for by in all {
            let w = worth(by, step);
            if w > best.0 + 1e-9 || (w > best.0 - 1e-9 && by.abs() < best.1.abs()) {
                best = (w, by);
            }
        }
        best.1
    };
    let rough = pick(&mut (-reach / 4..=reach / 4).map(|k| k * 4), 2);
    pick(&mut ((rough - 3).max(-reach)..=(rough + 3).min(reach)), 1)
}

/// Plays `src` through `place` (the source sample that belongs at an output sample; it never falls) for `total`
/// samples. `put` takes them in order; `go_on` is asked every window with how many there are, and `false` ends it.
pub fn stretch(
    src: &mut Raw,
    place: impl Fn(i64) -> f64,
    total: i64,
    sr: u32,
    mut put: impl FnMut([f32; 2]) -> io::Result<()>,
    mut go_on: impl FnMut(i64) -> bool,
) -> io::Result<()> {
    let hop = window(sr) / 2;
    let reach = reach(sr);
    let fade: Vec<f32> = (0..hop)
        .map(|k| {
            let x = (k as f64 + 0.5) / hop as f64;
            (0.5 - 0.5 * (std::f64::consts::PI * x).cos()) as f32
        })
        .collect();
    let mut like = vec![[0.0f32; 2]; hop as usize];
    let mut near = vec![[0.0f32; 2]; (hop + 2 * reach) as usize];
    // The middle of the window before, in the source.
    let mut before = place(0).round() as i64;
    let mut done = 0;
    while done < total {
        if !go_on(done) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        // From the middle of one window to the middle of the next: the first goes on, the second comes in.
        let at = place(done + hop).round() as i64;
        src.read(before, &mut like)?;
        src.read(at - hop - reach, &mut near)?;
        let by = if at == before + hop {
            0
        } else {
            best_move(&like, &near, reach)
        };
        let next = &near[(reach + by) as usize..];
        for k in 0..hop.min(total - done) as usize {
            let (a, b, f) = (like[k], next[k], fade[k]);
            // The same sound on both sides stays the same to the last bit.
            put([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f])?;
        }
        before = at + by;
        done += hop;
    }
    Ok(())
}
