//! The sound of a clip with speed: its source's sound through its time map, pitch kept with `atempo`, exactly the
//! clip's length, cached under `<project>/cache/speed/`. The render plays it for every clip with speed (a constant
//! speed too: stretched per chunk, atempo restarted at every chunk boundary and real sound clicked there); the
//! preview for a ramp or a reversed clip.
//!
//! How the sound is stretched. The plan steered four chained `atempo` with `asendcmd`. A probe on OVS's ffmpeg
//! (`atempo_tempo_through_asendcmd_drops_sound` in this crate's tests) showed `tempo` works as a command but every
//! change throws away part of a window of sound: a ramp (a command every 10 ms) lost over a quarter of its length.
//! The ruling's fallback is pieces: the 10 ms tempo grid ([`tempo_commands`]) cut into pieces of one tempo each,
//! every piece stretched by its own `atempo` chain, the pieces joined with a short crossfade. Two measured details:
//! `atempo` reads its first half window as lead-in (so the chain gets that much silence in front, and its output
//! lines up with its input), and two pieces stretched apart do not line up in phase (a plain crossfade of a steady
//! tone cancelled to silence at some joins). So the joins are made here, not with `acrossfade`: each piece is read
//! with the lag (within 5 ms) that best matches the piece before it, then crossfaded. A constant speed is one piece,
//! streamed by ffmpeg straight into the WAV. A ramp's pieces (none longer than [`MAX_PIECE_OUT_SEC`] of output or
//! [`MAX_PIECE_SRC_SEC`] of source) are rendered in batches of about [`BATCH_SEC`] of output, each ffmpeg run reading
//! only its batch's part of the decoded sound, so neither ffmpeg nor this code ever holds the clip's whole sound and
//! no graph grows with the clip. See "Clip speed" in the stage 2 spec and plan, in Open-VFX-Studio-dev
//! (2026-12-17-effects-keyframes-speed-design, 2026-12-17-clip-speed).
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ovs_media::{ProgressFn, RunOpts, TempDir, ffmpeg_path, probe, run, with_temp_output};
use ovs_project::{SpeedMap, TimeMap};

use crate::js::{js_num, js_round};
use crate::scene::{RenderError, sha};
use crate::speed_media::{bad, made_or_cached, stamp};

/// The sound of one clip with speed.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundReq {
    pub src: PathBuf,
    pub map: SpeedMap,
    /// The clip's timeline length in frames.
    pub len: i64,
    pub fps: f64,
    pub sample_rate: u32,
    /// The source range the clip shows (`in`, `out`, frames, `out` exclusive): no sound from outside it is played.
    pub range: (i64, i64),
}

/// The tempo grid: cells per second of source (10 ms each).
const CELLS_PER_SEC: f64 = 100.0;
/// The shortest piece, in seconds of output: shorter tempo runs are merged (a merged piece takes the average tempo,
/// so the joins stay exactly where the map puts them).
const MIN_PIECE_SEC: f64 = 0.04;
/// Half a join's crossfade, and the furthest a piece is moved to line up with the one before, in seconds.
const JOIN_HALF_SEC: f64 = 0.005;
const SEARCH_SEC: f64 = 0.005;
/// A ramp's longest piece, in seconds of output and of source: a longer run of one tempo is cut in equal parts (its
/// joins line up like any other), so one piece is never much of the clip.
pub const MAX_PIECE_OUT_SEC: f64 = 2.0;
pub const MAX_PIECE_SRC_SEC: f64 = 8.0;
/// About this much output (or four times as much source) per ffmpeg run of a ramp.
pub const BATCH_SEC: f64 = 4.0;

fn os<S: Into<OsString>>(s: S) -> OsString {
    s.into()
}

/// Source frames played from the clip's first frame to the start of each timeline frame `0..=len` (in the playing
/// direction, so it grows for a reversed clip too).
fn played(map: &TimeMap, len: i64) -> Vec<f64> {
    let k0 = map.key_time(0.0);
    (0..=len)
        .map(|t| (map.key_time(t as f64) - k0).abs())
        .collect()
}

fn same_tempo(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(1.0)
}

fn commands_of(q: &[f64], fps: f64) -> Vec<(f64, f64)> {
    let len = q.len().saturating_sub(1);
    let mut out: Vec<(f64, f64)> = vec![];
    if len == 0 {
        return out;
    }
    let total = q[len];
    let mut t = 0;
    for k in 0i64.. {
        let s = k as f64 / CELLS_PER_SEC;
        let pos = s * fps;
        if pos >= total - 1e-9 {
            break;
        }
        while t + 1 < len && q[t + 1] <= pos {
            t += 1;
        }
        let tempo = q[t + 1] - q[t];
        if out.last().is_none_or(|&(_, l)| !same_tempo(tempo, l)) {
            out.push((s, tempo));
        }
    }
    out
}

/// The tempo of a clip's sound along its source: `(seconds of source played from the clip's first frame, tempo)`,
/// on a 10 ms grid of source, only where the tempo changes. The tempo at a point is the speed of the timeline frame
/// playing it (the map is constant within a frame). The first is at 0.
pub fn tempo_commands(map: &TimeMap, len: i64, fps: f64) -> Vec<(f64, f64)> {
    if len < 1 {
        return vec![];
    }
    commands_of(&played(map, len), fps)
}

/// The fewest equal `atempo` factors, each within 0.5..2, whose product is `s`.
pub fn atempo_factors(s: f64) -> Vec<f64> {
    if !(s.is_finite() && s > 0.0) {
        return vec![];
    }
    let n = (s.log2().abs().ceil() as usize).max(1);
    vec![s.powf(1.0 / n as f64); n]
}

/// `atempo`'s window at a sample rate: `rate / 24`, rounded up to a power of two (as ffmpeg's `yae_reset`).
fn atempo_window(sr: u32) -> i64 {
    i64::from((sr / 24).max(1).next_power_of_two())
}

/// The filters that stretch sound at sample rate `sr` by `tempo` (source seconds per output second), its pitch kept:
/// none at 1; else half of `atempo`'s window of silence, then the [`atempo_factors`]. `atempo` reads its first half
/// window as lead-in, so that much silence in front of the chain lines its output up with its input. Measured on OVS's
/// ffmpeg (clicks over noise and over silence): in front of the first stage only, a chain lands within about 20 ms of
/// source; in front of every stage, later ones overshoot.
fn atempo_chain(tempo: f64, sr: u32) -> Vec<String> {
    if same_tempo(tempo, 1.0) {
        return vec![];
    }
    let mut c = vec![format!("adelay=delays={}S:all=1", atempo_window(sr) / 2)];
    c.extend(
        atempo_factors(tempo)
            .into_iter()
            .map(|f| format!("atempo={}", js_num(f))),
    );
    c
}

/// The timeline frame (fractional) at which `pos` source frames have been played.
fn timeline_at(q: &[f64], pos: f64) -> f64 {
    let len = q.len() - 1;
    if pos >= q[len] {
        return len as f64;
    }
    let t = q
        .partition_point(|&x| x <= pos)
        .saturating_sub(1)
        .min(len - 1);
    t as f64 + (pos - q[t]) / (q[t + 1] - q[t])
}

/// One piece of the sound: source samples `src0..src1` (in the playing direction) become output samples
/// `out0..out1`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    src0: i64,
    src1: i64,
    out0: i64,
    out1: i64,
}

impl Piece {
    fn tempo(&self) -> f64 {
        (self.src1 - self.src0) as f64 / (self.out1 - self.out0) as f64
    }
}

/// The pieces of a clip's sound: the tempo grid's runs, merged until each lasts [`MIN_PIECE_SEC`] of output.
fn pieces(q: &[f64], fps: f64, sr: f64, total_out: i64) -> Vec<Piece> {
    let len = q.len() - 1;
    let mut bounds: Vec<(i64, i64)> = commands_of(q, fps)
        .iter()
        .map(|&(s, _)| {
            let out = (timeline_at(q, s * fps) / fps * sr).round() as i64;
            ((s * sr).round() as i64, out)
        })
        .collect();
    let end = ((q[len] / fps * sr).round() as i64, total_out);
    let min = (MIN_PIECE_SEC * sr).round() as i64;
    let mut kept: Vec<(i64, i64)> = vec![];
    for b in bounds.drain(..) {
        match kept.last() {
            None => kept.push((0, 0)),
            Some(&(_, o)) if b.1 - o >= min && end.1 - b.1 >= min => kept.push(b),
            _ => {}
        }
    }
    if kept.is_empty() {
        kept.push((0, 0));
    }
    kept.push(end);
    kept.windows(2)
        .filter(|w| w[1].1 > w[0].1)
        .map(|w| Piece {
            src0: w[0].0,
            src1: w[1].0.max(w[0].0),
            out0: w[0].1,
            out1: w[1].1,
        })
        .collect()
}

/// How a piece is rendered: what of the source it reads and where its core sits in what `atempo` gives back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Render {
    piece: Piece,
    /// Source samples read, `a..b` (a lead-in before the piece, so the core is past `atempo`'s start; a tail after).
    a: i64,
    b: i64,
    /// Output samples before the core, and the samples rendered in all.
    lead: i64,
    len: i64,
}

/// Cuts every piece longer than [`MAX_PIECE_OUT_SEC`] of output or [`MAX_PIECE_SRC_SEC`] of source into equal parts
/// along its own straight line (its ends stay where they were, on the map).
fn split_long(pieces: Vec<Piece>, sr: f64) -> Vec<Piece> {
    let (max_out, max_src) = (MAX_PIECE_OUT_SEC * sr, MAX_PIECE_SRC_SEC * sr);
    let mut out = vec![];
    for p in pieces {
        let (o, s) = ((p.out1 - p.out0) as f64, (p.src1 - p.src0) as f64);
        let n = (o / max_out).ceil().max((s / max_src).ceil()).max(1.0) as i64;
        let at = |k: i64| {
            if k == n {
                (p.src1, p.out1)
            } else {
                let y = p.out0 + ((p.out1 - p.out0) * k) / n;
                let x = p.src0 + ((y - p.out0) as f64 * p.tempo()).round() as i64;
                (x, y)
            }
        };
        for k in 0..n {
            let ((src0, out0), (src1, out1)) = (at(k), at(k + 1));
            out.push(Piece {
                src0,
                src1,
                out0,
                out1,
            });
        }
    }
    out
}

/// Consecutive rendered pieces in groups of about [`BATCH_SEC`] of output (or four times that of source read), as
/// index ranges into `renders`.
fn batches(renders: &[Render], sr: f64) -> Vec<std::ops::Range<usize>> {
    let mut out = vec![];
    let mut start = 0;
    for i in 0..renders.len() {
        let out_len = renders[i].piece.out1 - renders[start].piece.out0;
        let src_len = renders[i].b - renders[start].a;
        if i + 1 == renders.len()
            || out_len as f64 >= BATCH_SEC * sr
            || src_len as f64 >= 4.0 * BATCH_SEC * sr
        {
            out.push(start..i + 1);
            start = i + 1;
        }
    }
    out
}

fn plan(p: Piece, pcm_len: i64, sr: u32) -> Option<Render> {
    if p.src0 >= pcm_len {
        return None;
    }
    let tempo = p.tempo();
    let win = atempo_window(sr);
    let srf = f64::from(sr);
    let pre = ((2 * win) as f64 * tempo).round() as i64;
    let a = (p.src0 - pre).max(0);
    let lead = ((p.src0 - a) as f64 / tempo).round() as i64;
    let tail = (JOIN_HALF_SEC * srf).round() as i64 + 2 * (SEARCH_SEC * srf).round() as i64 + 1;
    let b = (p.src1 + (((tail + 2 * win) as f64) * tempo).ceil() as i64).min(pcm_len);
    Some(Render {
        piece: p,
        a,
        b,
        lead,
        len: lead + (p.out1 - p.out0) + tail,
    })
}

/// The filter graph that renders every piece and joins them end to end (raw, without crossfades) as `[out]`.
fn pieces_graph(renders: &[Render], sr: u32) -> String {
    let chain = |r: &Render| {
        let mut c = vec![
            format!("atrim=start_sample={}:end_sample={}", r.a, r.b),
            "asetpts=PTS-STARTPTS".to_string(),
        ];
        c.extend(atempo_chain(r.piece.tempo(), sr));
        c.push(format!("apad=whole_len={}", r.len));
        c.push(format!("atrim=end_sample={}", r.len));
        c.join(",")
    };
    if renders.len() == 1 {
        return format!("[0:a]{}[out]", chain(&renders[0]));
    }
    let n = renders.len();
    let mut parts = vec![format!(
        "[0:a]asplit={n}{}",
        (0..n).map(|k| format!("[s{k}]")).collect::<String>()
    )];
    for (k, r) in renders.iter().enumerate() {
        parts.push(format!("[s{k}]{}[p{k}]", chain(r)));
    }
    parts.push(format!(
        "{}concat=n={n}:v=0:a=1[out]",
        (0..n).map(|k| format!("[p{k}]")).collect::<String>()
    ));
    parts.join(";\n")
}

/// A rendered piece (stereo, interleaved) and the lag it is read with.
struct Placed {
    piece: Piece,
    lead: i64,
    buf: Vec<f32>,
    lag: i64,
}

impl Placed {
    /// Channel `ch` of output sample `y` as this piece has it.
    fn at(&self, y: i64, ch: usize) -> f32 {
        let i = y - self.piece.out0 + self.lead + self.lag;
        if i < 0 || (i as usize) * 2 >= self.buf.len() {
            0.0
        } else {
            self.buf[i as usize * 2 + ch]
        }
    }

    fn mono(&self, y: i64) -> f64 {
        f64::from(self.at(y, 0)) + f64::from(self.at(y, 1))
    }
}

/// The lag (within `search`) at which `cur` best continues `prev` over `y0..y1`: the highest correlation, weighed
/// by `cur`'s own level there. 0 when either is silent.
fn best_lag(prev: &Placed, cur: &mut Placed, y0: i64, y1: i64, search: i64) -> i64 {
    let a: Vec<f64> = (y0..y1).map(|y| prev.mono(y)).collect();
    let ea: f64 = a.iter().map(|v| v * v).sum();
    if ea < 1e-12 || cur.buf.is_empty() {
        return 0;
    }
    let mut best: (f64, i64) = (f64::MIN, 0);
    for lag in -search..=search {
        cur.lag = lag;
        let (mut dot, mut eb) = (0.0, 0.0);
        for (i, y) in (y0..y1).enumerate() {
            let b = cur.mono(y);
            dot += a[i] * b;
            eb += b * b;
        }
        if eb < 1e-12 {
            continue;
        }
        let score = dot / eb.sqrt();
        // Ties go to the smaller lag, so a piece that already lines up is not moved.
        if score > best.0 + 1e-12 || (same_tempo(score, best.0) && lag.abs() < best.1.abs()) {
            best = (score, lag);
        }
    }
    if best.0 == f64::MIN { 0 } else { best.1 }
}

fn write_wav_header(w: &mut impl Write, frames: i64, sr: u32) -> io::Result<()> {
    let data = u32::try_from(frames * 4)
        .map_err(|_| io::Error::other("the sound is too long for a WAV file"))?;
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?; // PCM
    w.write_all(&2u16.to_le_bytes())?;
    w.write_all(&sr.to_le_bytes())?;
    w.write_all(&(sr * 4).to_le_bytes())?;
    w.write_all(&4u16.to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data.to_le_bytes())
}

fn put(w: &mut impl Write, l: f32, r: f32) -> io::Result<()> {
    for v in [l, r] {
        let s = (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_all(&s.to_le_bytes())?;
    }
    Ok(())
}

/// Files read one after another as one stream, each opened when the one before ends.
struct Files {
    /// Last first.
    rest: Vec<PathBuf>,
    cur: Option<BufReader<File>>,
}

impl Read for Files {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Some(f) = self.cur.as_mut() {
                let n = f.read(buf)?;
                if n > 0 || buf.is_empty() {
                    return Ok(n);
                }
            }
            match self.rest.pop() {
                Some(p) => self.cur = Some(BufReader::new(File::open(p)?)),
                None => return Ok(0),
            }
        }
    }
}

/// Reads the rendered pieces in order and writes the 16-bit stereo WAV: each piece's core, joined to the one before
/// with a raised-cosine crossfade, read at the lag that lines it up.
fn assemble(
    renders: &[(Piece, Option<Render>)],
    raws: &[PathBuf],
    total: i64,
    sr: u32,
    dest: &Path,
) -> io::Result<()> {
    let srf = f64::from(sr);
    let half = (JOIN_HALF_SEC * srf).round() as i64;
    let search = (SEARCH_SEC * srf).round() as i64;
    // The batches' outputs, read as one stream: the rendered pieces end to end.
    let mut reader = (!raws.is_empty()).then(|| Files {
        rest: raws.iter().rev().cloned().collect(),
        cur: None,
    });
    let mut w = BufWriter::new(File::create(dest)?);
    write_wav_header(&mut w, total, sr)?;
    let mut prev: Option<Placed> = None;
    let mut written = 0i64;
    for (piece, render) in renders {
        let buf = match (render, reader.as_mut()) {
            (Some(r), Some(rd)) => {
                let mut bytes = vec![0u8; r.len as usize * 8];
                // A short file (it should not be) leaves the rest silent.
                let mut got = 0;
                while got < bytes.len() {
                    let n = rd.read(&mut bytes[got..])?;
                    if n == 0 {
                        break;
                    }
                    got += n;
                }
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect()
            }
            _ => vec![],
        };
        let mut cur = Placed {
            piece: *piece,
            lead: render.map_or(0, |r| r.lead),
            buf,
            lag: 0,
        };
        if let Some(p) = &prev {
            let j = piece.out0;
            let (y0, y1) = ((j - half).max(written), (j + half).min(piece.out1));
            cur.lag = best_lag(p, &mut cur, y0, y1, search);
            for y in written..y0 {
                put(&mut w, p.at(y, 0), p.at(y, 1))?;
            }
            for y in y0..y1 {
                let x = (y - y0) as f32 + 0.5;
                let k = 0.5 - 0.5 * (std::f32::consts::PI * x / (y1 - y0) as f32).cos();
                let mix = |ch| p.at(y, ch) * (1.0 - k) + cur.at(y, ch) * k;
                put(&mut w, mix(0), mix(1))?;
            }
            written = y1;
        }
        prev = Some(cur);
    }
    if let Some(p) = &prev {
        for y in written..total {
            put(&mut w, p.at(y, 0), p.at(y, 1))?;
        }
    } else {
        for _ in 0..total {
            put(&mut w, 0.0, 0.0)?;
        }
    }
    w.flush()
}

/// Reverses a raw f32le file of `channels` interleaved channels frame by frame, reading 1 MiB blocks from the end.
pub fn reverse_pcm(src: &Path, dest: &Path, channels: u16) -> io::Result<()> {
    let frame = 4 * usize::from(channels.max(1));
    let mut f = File::open(src)?;
    let total = f.metadata()?.len() / frame as u64 * frame as u64;
    let block = ((1usize << 20) / frame * frame) as u64;
    let mut out = BufWriter::new(File::create(dest)?);
    let mut buf = vec![0u8; block as usize];
    let mut rev = vec![0u8; block as usize];
    let mut end = total;
    while end > 0 {
        let start = end.saturating_sub(block);
        let n = (end - start) as usize;
        f.seek(SeekFrom::Start(start))?;
        f.read_exact(&mut buf[..n])?;
        for (i, fr) in buf[..n].chunks_exact(frame).rev().enumerate() {
            rev[i * frame..(i + 1) * frame].copy_from_slice(fr);
        }
        out.write_all(&rev[..n])?;
        end = start;
    }
    out.flush()
}

/// ffmpeg, reporting its progress over `duration_sec` of output when given.
async fn ffmpeg(
    args: Vec<OsString>,
    progress: Option<(f64, ProgressFn)>,
) -> Result<(), RenderError> {
    let mut full: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error"].map(os).into();
    full.extend(args);
    let opts = match progress {
        Some((duration, f)) => RunOpts {
            on_progress: Some(f),
            duration_sec: Some(duration),
            ..Default::default()
        },
        None => RunOpts::default(),
    };
    run(&ffmpeg_path()?, &full, opts).await?;
    Ok(())
}

/// Progress of one sound, as parts of it report theirs.
#[derive(Clone, Default)]
struct Report(Option<Arc<Mutex<ProgressFn>>>);

impl Report {
    fn at(&self, f: f64) {
        if let Some(p) = &self.0 {
            (p.lock().unwrap_or_else(|e| e.into_inner()))(f.clamp(0.0, 1.0));
        }
    }

    /// A part of the work, from `a` to `b` of the whole.
    fn part(&self, a: f64, b: f64) -> Option<ProgressFn> {
        let me = self.clone();
        self.0
            .as_ref()
            .map(|_| Box::new(move |f: f64| me.at(a + (b - a) * f.clamp(0.0, 1.0))) as ProgressFn)
    }

    /// `part` for an ffmpeg run of `duration` seconds of output.
    fn timed(&self, duration: f64, a: f64, b: f64) -> Option<(f64, ProgressFn)> {
        self.part(a, b).map(|f| (duration, f))
    }
}

/// Where the sound of `req` is cached (`<project>/cache/speed/<hash>.wav`; the hash covers how it is made, the
/// source's path, size and time, the map, the length, fps, rate and range) and its prepared map; or why it cannot be
/// made.
fn sound_dest(req: &SoundReq, project_dir: &Path) -> Result<(PathBuf, TimeMap), RenderError> {
    let SoundReq {
        src,
        map,
        len,
        fps,
        sample_rate: sr,
        range,
    } = req;
    let (len, fps, sr) = (*len, *fps, *sr);
    if len < 1 || !(fps.is_finite() && fps > 0.0) || sr == 0 {
        return Err(bad(format!(
            "speed sound needs a length of at least 1 frame, fps above 0 and a sample rate, not {len}, {fps} and {sr}"
        )));
    }
    if range.0 < 0 || range.1 <= range.0 {
        return Err(bad(format!(
            "speed sound needs a range with in < out, not {range:?}"
        )));
    }
    if let Some((path, message)) = ovs_project::timemap::speed_issues(&map.speed)
        .into_iter()
        .next()
    {
        return Err(bad(format!(
            "speed{}{path}: {message}",
            if path.is_empty() { "" } else { "." }
        )));
    }
    let tm = map.try_prepare().map_err(bad)?;
    let hash = sha(&[
        // 2: the clip's first frame comes after a lead of the source before it. 3: on the disk before it got its name
        // (2 could be zeros after a power cut, which no look at it tells from silence). 4: a sound that starts late in
        // its file does so here. 5: a compressed file does not begin with a hole.
        b"speed-sound-5",
        stamp(src)?.as_bytes(),
        serde_json::to_string(map)
            .map_err(|e| bad(e.to_string()))?
            .as_bytes(),
        len.to_string().as_bytes(),
        js_num(fps).as_bytes(),
        sr.to_string().as_bytes(),
        format!("{}-{}", range.0, range.1).as_bytes(),
    ]);
    let dest = project_dir
        .join("cache")
        .join("speed")
        .join(format!("{hash}.wav"));
    Ok((dest, tm))
}

/// Where the sound of `req` is (or will be) cached: `<project>/cache/speed/<hash>.wav`.
pub fn speed_sound_path(req: &SoundReq, project_dir: &Path) -> Result<PathBuf, RenderError> {
    Ok(sound_dest(req, project_dir)?.0)
}

/// Whether the sound of `req` is in the cache already (making it would be no work).
pub async fn speed_sound_cached(req: &SoundReq, project_dir: &Path) -> Result<bool, RenderError> {
    let (dest, _) = sound_dest(req, project_dir)?;
    Ok(tokio::fs::try_exists(&dest).await?)
}

/// Decodes source frames `a..b` (fractional) of `src`'s sound to raw f32le stereo at `sr`; the samples written. Read from
/// a little earlier ([`ovs_media::SOUND_LEAD`]).
async fn decode(
    src: &Path,
    (a, b): (f64, f64),
    fps: f64,
    sr: u32,
    dest: &Path,
    progress: Option<(f64, ProgressFn)>,
) -> Result<i64, RenderError> {
    if b - a <= 1e-9 {
        return Ok(0);
    }
    let lead = (a / fps).clamp(0.0, ovs_media::SOUND_LEAD);
    let mut args: Vec<OsString> = ovs_media::sound_from(a / fps - lead)
        .into_iter()
        .map(os)
        .collect();
    args.extend([os("-t"), os(js_num((b - a) / fps + lead)), os("-i")]);
    args.push(src.as_os_str().to_owned());
    args.extend(["-map", "0:a:0", "-vn", "-sn", "-dn", "-af"].map(os));
    args.push(os(format!(
        "{},aformat=sample_rates={sr},atrim=start_sample={}:end_sample={}",
        ovs_media::KEEP_PLACE,
        js_num(js_round(lead * f64::from(sr))),
        js_num(js_round(((b - a) / fps + lead) * f64::from(sr)))
    )));
    args.extend(["-ac", "2", "-ar"].map(os));
    args.push(os(sr.to_string()));
    args.extend(["-c:a", "pcm_f32le", "-f", "f32le"].map(os));
    args.push(dest.as_os_str().to_owned());
    ffmpeg(args, progress).await?;
    Ok((tokio::fs::metadata(dest).await?.len() / 8) as i64)
}

/// Appends the bytes of `more` to `to`.
fn append(to: &Path, more: &Path) -> io::Result<()> {
    let mut w = std::fs::OpenOptions::new().append(true).open(to)?;
    io::copy(&mut BufReader::new(File::open(more)?), &mut w)?;
    w.flush()
}

/// The clip's sound through its time map, as a 16-bit stereo WAV at `sample_rate`, exactly `len / fps` seconds long
/// (to the sample), cached at `<project>/cache/speed/<hash>.wav` ([`sound_dest`]). The source's sound over the clip's
/// range is decoded to raw PCM, reversed when the clip plays backwards, stretched in pieces (see the module) and padded
/// with silence where the source has no more sound.
pub async fn speed_sound(req: &SoundReq, project_dir: &Path) -> Result<PathBuf, RenderError> {
    speed_sound_run(req, project_dir, None).await
}

/// [`speed_sound`], reporting how far it is (0..1) as it decodes, stretches and joins.
pub async fn speed_sound_run(
    req: &SoundReq,
    project_dir: &Path,
    on_progress: Option<ProgressFn>,
) -> Result<PathBuf, RenderError> {
    let (dest, tm) = sound_dest(req, project_dir)?;
    if tokio::fs::try_exists(&dest).await? {
        crate::speed_media::touch(&dest);
        return Ok(dest);
    }
    let report = Report(on_progress.map(|f| Arc::new(Mutex::new(f))));
    let SoundReq {
        src,
        len,
        fps,
        sample_rate: sr,
        range,
        ..
    } = req;
    let (len, fps, sr) = (*len, *fps, *sr);
    let srf = f64::from(sr);
    let cache = project_dir.join("cache").join("speed");
    // Removed however this ends (done, failed, or the future dropped mid-run), also while a killed ffmpeg holds a file.
    let work = TempDir::new_in(&cache, "work").await?;
    let wd = work.path();

    // 1. The source's sound the clip plays, in the playing direction, after a lead of the source before it (in the
    //    playing direction; as much as the source has, up to two atempo windows of output): atempo starts from
    //    silence and swells in over its first windows, so the clip's own sound starts past them, as a piece after a
    //    join does. The lead is cut off again.
    let q = played(&tm, len);
    let span = q[len as usize];
    let (lo, hi) = if tm.reverse() {
        let hi = tm.key_time(0.0) + 1.0;
        ((hi - span).max(range.0 as f64).max(0.0), hi)
    } else {
        let lo = tm.key_time(0.0);
        (lo, (lo + span).min(range.1 as f64))
    };
    let lead_src = 2.0 * atempo_window(sr) as f64 / srf * (q[1] - q[0]) * fps;
    let pcm = wd.join("source.raw");
    let lead = wd.join("lead.raw");
    let has_audio = probe(src).await?.has_audio;
    let (main_len, off) = if has_audio && hi - lo > 1e-9 {
        let main_len = decode(
            src,
            (lo, hi),
            fps,
            sr,
            &pcm,
            report.timed((hi - lo) / fps, 0.0, 0.2),
        )
        .await?;
        // Forward the lead is the source before the clip; backwards, after it (it plays first once reversed).
        let around = if tm.reverse() {
            (hi, hi + lead_src)
        } else {
            ((lo - lead_src).max(0.0), lo)
        };
        let off = decode(src, around, fps, sr, &lead, None).await?;
        (main_len, off)
    } else {
        (0, 0)
    };
    let pcm = if main_len == 0 {
        pcm
    } else if tm.reverse() {
        // main then what follows it, reversed: the lead first.
        let (a, b) = (pcm.clone(), lead.clone());
        if off > 0 {
            blocking(move || append(&a, &b)).await?;
        }
        let rev = wd.join("source-reversed.raw");
        let (a, b) = (pcm.clone(), rev.clone());
        blocking(move || reverse_pcm(&a, &b, 2)).await?;
        rev
    } else if off > 0 {
        let (a, b) = (lead.clone(), pcm.clone());
        blocking(move || append(&a, &b)).await?;
        lead
    } else {
        pcm
    };
    let (pcm_len, off) = if main_len == 0 {
        (0, 0)
    } else {
        (main_len + off, off)
    };
    report.at(0.25);

    // 2. One piece (a constant speed, forward or back, however long): ffmpeg streams it straight into the WAV.
    let total = (len as f64 * srf / fps).round() as i64;
    let all: Vec<Piece> = pieces(&q, fps, srf, total)
        .into_iter()
        .map(|p| Piece {
            src0: p.src0 + off,
            src1: p.src1 + off,
            ..p
        })
        .collect();
    if let [p] = all.as_slice()
        && let Some(r) = plan(*p, pcm_len, sr)
    {
        let script = wd.join("pieces.txt");
        tokio::fs::write(&script, single_graph(r, total, sr)).await?;
        let mut a = raw_input(&pcm, sr);
        a.extend([os("-/filter_complex"), script.into_os_string()]);
        a.extend(
            [
                "-map",
                "[out]",
                "-map_metadata",
                "-1",
                "-c:a",
                "pcm_s16le",
                "-f",
                "wav",
            ]
            .map(os),
        );
        let progress = report.timed(total as f64 / srf, 0.25, 1.0);
        let made = with_temp_output(&dest, |tmp| async move {
            a.push(tmp.into_os_string());
            ffmpeg(a, progress).await
        })
        .await;
        return made_or_cached(&dest, made).await;
    }

    // 3. Several (a ramp): rendered a batch at a time from the batch's own slice of the sound, then joined here.
    let renders: Vec<(Piece, Option<Render>)> = split_long(all, srf)
        .into_iter()
        .map(|p| (p, plan(p, pcm_len, sr)))
        .collect();
    let rendered: Vec<Render> = renders.iter().filter_map(|(_, r)| *r).collect();
    let mut outs = vec![];
    let groups = batches(&rendered, srf);
    let n = groups.len().max(1) as f64;
    for (k, b) in groups.into_iter().enumerate() {
        let group = &rendered[b];
        let (a0, b1) = (group[0].a, group.iter().map(|r| r.b).max().unwrap_or(0));
        let slice = wd.join(format!("batch-{k:05}.raw"));
        let (from, to) = (pcm.clone(), slice.clone());
        blocking(move || copy_frames(&from, &to, a0, b1)).await?;
        let shifted: Vec<Render> = group
            .iter()
            .map(|r| Render {
                a: r.a - a0,
                b: r.b - a0,
                ..*r
            })
            .collect();
        let script = wd.join(format!("batch-{k:05}.txt"));
        tokio::fs::write(&script, pieces_graph(&shifted, sr)).await?;
        let out = wd.join(format!("batch-{k:05}-out.raw"));
        let mut a = raw_input(&slice, sr);
        a.extend([os("-/filter_complex"), script.into_os_string()]);
        a.extend(["-map", "[out]", "-c:a", "pcm_f32le", "-f", "f32le"].map(os));
        a.push(out.clone().into_os_string());
        let out_sec = shifted.iter().map(|r| r.len).sum::<i64>() as f64 / srf;
        let (from, to) = (0.25 + 0.65 * k as f64 / n, 0.25 + 0.65 * (k + 1) as f64 / n);
        ffmpeg(a, report.timed(out_sec, from, to)).await?;
        tokio::fs::remove_file(&slice).await?;
        outs.push(out);
    }
    let made = with_temp_output(&dest, |tmp| async move {
        blocking(move || assemble(&renders, &outs, total, sr, &tmp)).await
    })
    .await;
    let made = made_or_cached(&dest, made).await;
    report.at(1.0);
    made
}

/// The graph of a sound that is one piece: the piece's chain, then its lead cut off and the rest made `total` long.
fn single_graph(r: Render, total: i64, sr: u32) -> String {
    let r = Render {
        len: r.lead + total,
        ..r
    };
    let g = pieces_graph(&[r], sr);
    if r.lead == 0 {
        return g;
    }
    format!(
        "{},atrim=start_sample={},asetpts=PTS-STARTPTS[out]",
        g.strip_suffix("[out]").unwrap_or(&g),
        r.lead
    )
}

/// The arguments that read a raw f32le stereo file at `sr`.
fn raw_input(file: &Path, sr: u32) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["-f", "f32le", "-ar"].map(os).into();
    a.push(os(sr.to_string()));
    a.extend(["-ac", "2", "-i"].map(os));
    a.push(file.as_os_str().to_owned());
    a
}

/// Stereo frames `a..b` of a raw f32le file, copied to `dest`.
fn copy_frames(src: &Path, dest: &Path, a: i64, b: i64) -> io::Result<()> {
    let mut f = File::open(src)?;
    f.seek(SeekFrom::Start(a.max(0) as u64 * 8))?;
    let mut out = BufWriter::new(File::create(dest)?);
    io::copy(&mut f.take((b - a).max(0) as u64 * 8), &mut out)?;
    out.flush()
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, RenderError> {
    Ok(tokio::task::spawn_blocking(f)
        .await
        .map_err(io::Error::other)??)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atempo_factors_are_the_fewest_equal_ones() {
        assert_eq!(atempo_factors(2.0), vec![2.0]);
        assert_eq!(atempo_factors(0.5), vec![0.5]);
        assert_eq!(atempo_factors(16.0), vec![2.0; 4]);
        assert_eq!(atempo_factors(0.25), vec![0.5; 2]);
        let f = atempo_factors(0.1);
        assert_eq!(f.len(), 4);
        assert!(f.iter().all(|&x| (0.5..=2.0).contains(&x)));
        assert!((f.iter().product::<f64>() - 0.1).abs() < 1e-12);
        assert_eq!(atempo_window(48000), 2048);
        assert_eq!(atempo_window(44100), 2048);
        assert_eq!(atempo_window(96000), 4096);
    }

    #[test]
    fn pieces_keep_the_map_at_their_joins_and_last_at_least_40_ms() {
        let map = SpeedMap {
            speed: ovs_project::Keyed::Keys {
                keys: vec![
                    ovs_project::Key {
                        f: 0,
                        v: 1.0,
                        ease: None,
                        ..Default::default()
                    },
                    ovs_project::Key {
                        f: 30,
                        v: 0.25,
                        ease: None,
                        ..Default::default()
                    },
                ],
            },
            from: 0,
            cut: 0,
        }
        .prepare();
        let q = played(&map, 90);
        let total = 144_000;
        let p = pieces(&q, 30.0, 48000.0, total);
        assert_eq!((p[0].src0, p[0].out0), (0, 0));
        assert_eq!(p.last().unwrap().out1, total);
        assert!(
            p.windows(2)
                .all(|w| w[0].out1 == w[1].out0 && w[0].src1 == w[1].src0)
        );
        assert!(p.iter().all(|x| x.out1 - x.out0 >= 1920), "{p:?}");
        for x in &p {
            let t = timeline_at(&q, x.src0 as f64 / 48000.0 * 30.0);
            assert!((t / 30.0 * 48000.0 - x.out0 as f64).abs() <= 1.0);
        }
        // The constant part after the ramp is one piece.
        assert!(same_tempo(p.last().unwrap().tempo(), 0.25));
        assert!(p.iter().filter(|x| (x.tempo() - 0.25).abs() < 1e-3).count() <= 2);
    }

    /// A ramp, then nine and a half minutes at 10 %: no piece longer than two seconds of output or eight of source,
    /// every batch a few seconds, and the joins still on the map (the cut pieces end where the uncut ones did).
    #[test]
    fn a_long_ramp_is_cut_into_bounded_pieces_and_batches() {
        let map = SpeedMap {
            speed: ovs_project::Keyed::Keys {
                keys: vec![
                    ovs_project::Key {
                        f: 0,
                        v: 16.0,
                        ease: None,
                        ..Default::default()
                    },
                    ovs_project::Key {
                        f: 300,
                        v: 0.1,
                        ease: None,
                        ..Default::default()
                    },
                ],
            },
            from: 0,
            cut: 0,
        }
        .prepare();
        let len = 18_000;
        let q = played(&map, len);
        let total = 28_800_000;
        let whole = pieces(&q, 30.0, 48000.0, total);
        let cut = split_long(whole.clone(), 48000.0);
        assert!(cut.len() > whole.len());
        assert!(
            cut.windows(2)
                .all(|w| w[0].out1 == w[1].out0 && w[0].src1 == w[1].src0)
        );
        assert_eq!((cut[0].out0, cut.last().unwrap().out1), (0, total));
        for w in &whole {
            assert!(cut.iter().any(|c| (c.src0, c.out0) == (w.src0, w.out0)));
        }
        assert!(
            cut.iter()
                .all(|p| p.out1 - p.out0 <= 96_000 && p.src1 - p.src0 <= 384_000 + 1)
        );
        let pcm_len = cut.last().unwrap().src1;
        let renders: Vec<Render> = cut
            .iter()
            .filter_map(|&p| plan(p, pcm_len, 48000))
            .collect();
        let b = batches(&renders, 48000.0);
        assert_eq!(b.first().unwrap().start, 0);
        assert_eq!(b.last().unwrap().end, renders.len());
        assert!(b.windows(2).all(|w| w[0].end == w[1].start));
        for r in &b {
            let g = &renders[r.clone()];
            let out = g.last().unwrap().piece.out1 - g[0].piece.out0;
            let src = g.iter().map(|x| x.b).max().unwrap() - g[0].a;
            // At most one piece past the limits.
            assert!(out <= (4.0 + 2.0) as i64 * 48_000, "{out}");
            assert!(src <= (16.0 + 8.0 + 2.0) as i64 * 48_000, "{src}");
        }
        assert!(b.len() > 100, "{}", b.len());
    }

    #[test]
    fn a_constant_speed_is_one_piece_and_one_chain() {
        let map = SpeedMap {
            speed: ovs_project::Keyed::Num(0.5),
            from: 15,
            cut: 0,
        }
        .prepare();
        let q = played(&map, 60);
        let p = pieces(&q, 30.0, 48000.0, 96_000);
        assert_eq!(
            p,
            vec![Piece {
                src0: 0,
                src1: 48_000,
                out0: 0,
                out1: 96_000
            }]
        );
        let r = plan(p[0], 48_000, 48000).unwrap();
        assert_eq!((r.a, r.lead), (0, 0));
        assert_eq!(
            pieces_graph(&[r], 48000),
            format!(
                "[0:a]atrim=start_sample=0:end_sample=48000,asetpts=PTS-STARTPTS,adelay=delays=1024S:all=1,atempo=0.5,apad=whole_len={0},atrim=end_sample={0}[out]",
                r.len
            )
        );
        // After a lead of source (2 windows of output at 0.5x: 2048 samples), the piece starts past atempo's swell and
        // the lead is cut off: exactly the clip's 96 000 samples are left.
        let led = Piece {
            src0: 2048,
            src1: 50_048,
            ..p[0]
        };
        let r = plan(led, 50_048, 48000).unwrap();
        assert_eq!((r.a, r.lead), (0, 4096));
        let g = single_graph(r, 96_000, 48000);
        assert!(
            g.ends_with(
                "atempo=0.5,apad=whole_len=100096,atrim=end_sample=100096,atrim=start_sample=4096,asetpts=PTS-STARTPTS[out]"
            ),
            "{g}"
        );
    }

    #[test]
    fn a_wav_header_says_16_bit_stereo() {
        let mut v = vec![];
        write_wav_header(&mut v, 10, 48000).unwrap();
        assert_eq!(v.len(), 44);
        assert_eq!(&v[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(v[4..8].try_into().unwrap()), 76);
        assert_eq!(u32::from_le_bytes(v[40..44].try_into().unwrap()), 40);
    }
}
