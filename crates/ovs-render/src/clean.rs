//! Remove noise (`Tone::clean`): a clip's sound mixed with what a model made of it.
//!
//! OVS brings no model. Whichever one the person has (ovs-core `noise.rs`) gives back the source's sound without its
//! noise, and it is kept here, with the project (`<project>/media/clean/<source and choice>/<model>/<n>.wav`): not in the
//! cache, as it can take minutes to make and undo must find it again. It lies in cells of ten seconds of the source, so
//! only what clips play is made, and a trim, a split or a move inside it costs nothing. The folder is named by what is in the
//! source, not by its time: a source that changed has nothing here, a copied project has all of it.
//!
//! The mix comes before everything else done to a clip's sound (speed, reverse, tone): two sounds that went through
//! `atempo` each on its own would not fit on each other any more.
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use ovs_media::{RunOpts, ffmpeg_path, run};
use sha2::{Digest, Sha256};

use crate::js::js_num;
use crate::scene::RenderError;
use crate::speed_media::bad;
use crate::tone::ClipSoundReq;

/// Samples a second of everything here; two channels of 32-bit float.
pub const RATE: u32 = 48_000;
/// Samples of the source in a cell.
pub const CELL: i64 = 10 * RATE as i64;
/// Samples a cell holds past both its ends: one cell fades into the next there.
pub const EDGE: i64 = RATE as i64 / 20;
/// Samples the model hears on both sides of what is kept.
pub const AROUND: i64 = RATE as i64;
/// Seconds before the clip that must be there too: what runs through the filters first (`tone.rs` `LEAD_SEC`).
const LEAD_SEC: f64 = 1.0;
/// Seconds of the source around the clip in the mixed file, for the leads of speed and tone.
const MARGIN_SEC: f64 = 4.0;
/// How far under the recording's noise what a model left of it is taken to be, at least (dB). "Hum and hiss" on top of a
/// cleaned sound looks for noise there.
pub const LEFT_DB: f64 = 24.0;

const HEADER: u64 = 44;

/// The header of a stereo 32-bit float WAV of `frames` samples.
fn header(frames: i64) -> io::Result<[u8; HEADER as usize]> {
    let data = u32::try_from(frames * 8)
        .ok()
        .filter(|d| *d < u32::MAX - 36)
        .ok_or_else(|| io::Error::other("the sound is too long for a WAV file"))?;
    let mut h = Vec::with_capacity(HEADER as usize);
    h.extend(b"RIFF");
    h.extend((36 + data).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(3u16.to_le_bytes()); // float
    h.extend(2u16.to_le_bytes());
    h.extend(RATE.to_le_bytes());
    h.extend((RATE * 8).to_le_bytes());
    h.extend(8u16.to_le_bytes());
    h.extend(32u16.to_le_bytes());
    h.extend(b"data");
    h.extend(data.to_le_bytes());
    Ok(h.try_into().expect("44 bytes"))
}

/// Left and right in turn as a whole WAV file.
pub fn wav(samples: &[f32]) -> io::Result<Vec<u8>> {
    let mut b = header(samples.len() as i64 / 2)?.to_vec();
    b.extend(samples.iter().flat_map(|v| v.to_le_bytes()));
    Ok(b)
}

fn floats(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// The samples in a raw file ([`decode`]'s).
pub fn raw(f: &Path) -> io::Result<Vec<f32>> {
    Ok(floats(&std::fs::read(f)?))
}

/// Whether `f` is a cell written whole (a power cut can leave zeros under a finished name).
fn whole(f: &Path) -> bool {
    let read = || -> io::Result<bool> {
        let mut file = File::open(f)?;
        let len = file.metadata()?.len();
        let mut h = [0u8; HEADER as usize];
        file.read_exact(&mut h)?;
        Ok(len > HEADER && h == header((len - HEADER) as i64 / 8)?)
    };
    read().unwrap_or(false)
}

/// Up to this many bytes a source is read whole to name it; of a bigger one, `PIECES` pieces.
const WHOLE: u64 = 256 << 20;
const PIECES: u64 = 512;
const PIECE: usize = 64 << 10;

/// What is in `src`, as a name: the same for a copy of it, another once it was edited.
pub fn content(src: &Path) -> io::Result<String> {
    /// (path, bytes, modified) → its name: a file that did not change is read once.
    type Known = HashMap<String, String>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    let stamp = crate::speed_media::stamp(src)?;
    if let Some(k) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).get(&stamp) {
        return Ok(k.clone());
    }
    let mut f = File::open(src)?;
    let len = f.metadata()?.len();
    let mut h = Sha256::new();
    h.update(len.to_le_bytes());
    if len <= WHOLE {
        let mut b = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut b)?;
            if n == 0 {
                break;
            }
            h.update(&b[..n]);
        }
    } else {
        let mut b = vec![0u8; PIECE];
        for i in 0..PIECES {
            f.seek(SeekFrom::Start((len - PIECE as u64) / (PIECES - 1) * i))?;
            f.read_exact(&mut b)?;
            h.update(&b);
        }
    }
    let name: String = h.finalize()[..12]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    KNOWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(stamp, name.clone());
    Ok(name)
}

/// Where what models made of `src` is kept, a folder each. `one_voice`: only the main voice was kept.
pub fn folder(project_dir: &Path, src: &Path, one_voice: bool) -> io::Result<PathBuf> {
    let kept = if one_voice { "-one" } else { "" };
    Ok(project_dir
        .join("media")
        .join("clean")
        .join(format!("{}{kept}", content(src)?)))
}

fn cell_file(dir: &Path, n: i64) -> PathBuf {
    dir.join(format!("{n}.wav"))
}

/// The cells of seconds `from..to` of a source.
pub fn cells((from, to): (f64, f64)) -> std::ops::Range<i64> {
    let at = |s: f64| s * f64::from(RATE) / CELL as f64;
    let first = at(from.max(0.0)).floor() as i64;
    // Not the next one for a rounding error.
    first..((at(to) - 1e-6).ceil() as i64).max(first + 1)
}

/// Those of `cells` that a model's folder does not have.
pub fn missing(dir: &Path, cells: std::ops::Range<i64>) -> Vec<i64> {
    cells.filter(|n| !whole(&cell_file(dir, *n))).collect()
}

/// The seconds of the source clip `req` plays, with what is read before them.
pub fn heard(req: &ClipSoundReq) -> (f64, f64) {
    let to = match &req.map {
        Some(_) => req.range.1,
        None => req.range.0 + req.len,
    };
    (
        (req.range.0 as f64 / req.fps - LEAD_SEC).max(0.0),
        to as f64 / req.fps,
    )
}

/// The cleaned sound of a clip: a model's folder that has all of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cleaned {
    dir: PathBuf,
    pub amount: f64,
}

/// The folder in `folder` that has every one of `cells`; of several, the one written to last (the model the person has now).
pub fn complete(folder: &Path, cells: std::ops::Range<i64>) -> Option<PathBuf> {
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let at =
                std::fs::metadata(cell_file(&e.path(), cells.start)).and_then(|m| m.modified());
            (at.unwrap_or(std::time::UNIX_EPOCH), e.path())
        })
        .collect();
    dirs.sort_by(|a, b| b.cmp(a));
    dirs.into_iter()
        .map(|(_, d)| d)
        .find(|d| missing(d, cells.clone()).is_empty())
}

/// What `req`'s clip needs of the cleaned sound: none when it does not ask for it, `Err` when some of it is not there.
pub fn of(req: &ClipSoundReq, project_dir: &Path) -> Result<Option<Cleaned>, RenderError> {
    let Some((amount, one)) = req
        .tone
        .and_then(|t| t.set())
        .and_then(|t| Some((t.clean?, t.one_voice == Some(true))))
    else {
        return Ok(None);
    };
    let folder = folder(project_dir, &req.src, one)?;
    let dir = complete(&folder, cells(heard(req)));
    dir.map(|dir| Some(Cleaned { dir, amount })).ok_or_else(|| {
        bad(format!(
            "the noise is not removed yet from all that this clip plays of {}",
            req.src.file_name().unwrap_or_default().to_string_lossy()
        ))
    })
}

/// Samples `from..from + len` of the first sound of `src` as raw 32-bit float stereo in `dest`: silence before its start
/// and after its end. `dest` is somebody's work file.
pub async fn decode(src: &Path, from: i64, len: i64, dest: &Path) -> Result<(), RenderError> {
    // Read from a whole second on: every reader of this source then gets the same samples, whatever it asks for.
    let rate = i64::from(RATE);
    let at = from.div_euclid(rate).max(0);
    let secs = (from + len).div_euclid(rate) + 1 - at;
    let raw = dest.with_extension("read");
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error"]
        .map(OsString::from)
        .into();
    args.extend(
        ovs_media::sound_from(at as f64)
            .into_iter()
            .map(OsString::from),
    );
    args.push("-t".into());
    args.push(secs.to_string().into());
    args.push("-i".into());
    args.push(src.as_os_str().to_owned());
    args.extend(["-map", "0:a:0", "-vn", "-sn", "-dn", "-af"].map(OsString::from));
    args.push(
        format!(
            "{},aformat=sample_fmts=flt:sample_rates={RATE}:channel_layouts=stereo",
            ovs_media::KEEP_PLACE
        )
        .into(),
    );
    args.extend(["-c:a", "pcm_f32le", "-f", "f32le"].map(OsString::from));
    args.push(raw.as_os_str().to_owned());
    run(&ffmpeg_path()?, &args, RunOpts::default()).await?;
    let dest = dest.to_path_buf();
    blocking(move || {
        let mut r = File::open(&raw)?;
        let have = r.metadata()?.len() as i64 / 8;
        let skip = from - at * rate; // under 0: silence first
        // Not flushed: a work file, thrown away when the job ends.
        let mut w = BufWriter::new(File::create(&dest)?);
        let before = (-skip).clamp(0, len);
        io::copy(&mut io::repeat(0).take(before as u64 * 8), &mut w)?;
        let first = skip.max(0);
        let some = (have - first).clamp(0, len - before);
        if some > 0 {
            r.seek(SeekFrom::Start(first as u64 * 8))?;
            io::copy(&mut r.take(some as u64 * 8), &mut w)?;
        }
        io::copy(
            &mut io::repeat(0).take((len - before - some) as u64 * 8),
            &mut w,
        )?;
        w.flush()?;
        let _ = std::fs::remove_file(&raw);
        Ok(())
    })
    .await
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, RenderError> {
    Ok(tokio::task::spawn_blocking(f)
        .await
        .map_err(io::Error::other)??)
}

/// The samples a model is given to make `cells`, of a source of `end` samples.
pub fn span(cells: &std::ops::Range<i64>, end: i64) -> (i64, i64) {
    (
        (cells.start * CELL - EDGE - AROUND).max(0),
        (cells.end * CELL + EDGE + AROUND).min(end),
    )
}

/// Keeps `cells` in the folder `dir` of a model, out of `made`: what it made of the samples from `from` on.
pub fn keep(dir: &Path, cells: std::ops::Range<i64>, from: i64, made: &[f32]) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let end = from + made.len() as i64 / 2;
    for n in cells {
        let (a, b) = ((n * CELL - EDGE).max(0), ((n + 1) * CELL + EDGE).min(end));
        // A cell past the end of the sound holds one silent sample, so that it is known to be made.
        let part = match a < b && a >= from {
            true => &made[((a - from) * 2) as usize..((b - from) * 2) as usize],
            false => &[0.0, 0.0][..],
        };
        ovs_disk::write_whole(&cell_file(dir, n), wav(part)?)?;
    }
    Ok(())
}

/// The cells of a folder, read as the mix moves on.
struct Cells<'a> {
    dir: &'a Path,
    at: Vec<(i64, Option<Vec<f32>>)>,
}

impl Cells<'_> {
    fn load(&mut self, n: i64) {
        if self.at.iter().any(|(k, _)| *k == n) {
            return;
        }
        let f = cell_file(self.dir, n);
        let read = (n >= 0 && whole(&f))
            .then(|| std::fs::read(&f).ok())
            .flatten()
            .map(|b| floats(&b[HEADER as usize..]));
        if self.at.len() > 2 {
            self.at.remove(0);
        }
        self.at.push((n, read));
    }

    /// Channel `ch` of source sample `p` as cell `n` has it; `own` where that cell is not there.
    fn get(&self, n: i64, p: i64, ch: usize, own: f32) -> f32 {
        let first = (n * CELL - EDGE).max(0);
        match self.at.iter().find(|(k, _)| *k == n) {
            Some((_, Some(x))) => x
                .get(((p - first) * 2) as usize + ch)
                .copied()
                .unwrap_or(0.0),
            _ => own,
        }
    }

    /// Both channels of source sample `p` as the model left it, one cell faded into the next; `own` where there is none.
    fn at(&mut self, p: i64, own: [f32; 2]) -> [f32; 2] {
        let c = p.div_euclid(CELL);
        // The border it is near, and how far over it, 0 to 1.
        let border = (p + EDGE).div_euclid(CELL);
        let over = (p - border * CELL + EDGE) as f32 / (2 * EDGE) as f32;
        let fading = border > 0 && over < 1.0;
        self.load(c);
        if fading {
            self.load(border - 1);
            self.load(border);
        }
        [0, 1].map(|ch| {
            if fading {
                let (x, y) = (
                    self.get(border - 1, p, ch, own[ch]),
                    self.get(border, p, ch, own[ch]),
                );
                x + (y - x) * over
            } else {
                self.get(c, p, ch, own[ch])
            }
        })
    }
}

/// Writes the WAV `dest`: `own` (raw samples from `from` on) with `amount` of it exchanged for the cells of `dir`.
fn mix(own: &Path, from: i64, dir: &Path, amount: f32, dest: &Path) -> io::Result<()> {
    let mut r = File::open(own)?;
    let len = r.metadata()?.len() as i64 / 8;
    // Not flushed: a work file, thrown away once the clip's sound is made of it.
    let mut w = BufWriter::new(File::create(dest)?);
    w.write_all(&header(len)?)?;
    let mut cells = Cells { dir, at: vec![] };
    let mut b = vec![0u8; 4096 * 8];
    let mut p = from;
    while p < from + len {
        let n = ((from + len - p) as usize).min(4096);
        r.read_exact(&mut b[..n * 8])?;
        for (i, s) in b[..n * 8].as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let own = [0, 4].map(|o| f32::from_le_bytes([s[o], s[o + 1], s[o + 2], s[o + 3]]));
            let clean = cells.at(p + i as i64, own);
            for ch in 0..2 {
                let v = own[ch] + (clean[ch] - own[ch]) * amount;
                s[ch * 4..ch * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        w.write_all(&b[..n * 8])?;
        p += n as i64;
    }
    w.flush()
}

/// How far two sounds may lie apart that are one, as a share of its energy: what an encoder loses. (Noise a sample late: 2.)
const SAME: f64 = 0.25;

fn same(x: &[f32], y: &[f32]) -> bool {
    let sum = |f: &dyn Fn(f64, f64) -> f64| -> f64 {
        (x.iter().zip(y))
            .map(|(a, b)| f(f64::from(*a), f64::from(*b)).powi(2))
            .sum()
    };
    // Under -80 dB it is silence.
    x.len() == y.len() && sum(&|a, b| a - b) <= SAME * sum(&|a, _| a) + 1e-8 * x.len() as f64
}

/// `new` is a file of `long` seconds with the sound of `req`'s source from its second `from_sec` on, encoded again: it gets
/// what was cleaned of that sound, in cells of its own. Only cells that are cleaned whole, and only where the two do sound
/// the same sample by sample; nothing when `req` is not cleaned. `work` is a folder for work files.
pub async fn carry(
    req: &ClipSoundReq,
    project_dir: &Path,
    new: &Path,
    (from_sec, long): (f64, f64),
    work: &Path,
) -> Result<(), RenderError> {
    let (r, project, file) = (req.clone(), project_dir.to_path_buf(), new.to_path_buf());
    let found = blocking(move || {
        let Ok(Some(Cleaned { dir, .. })) = of(&r, &project) else {
            return Ok(None);
        };
        let one = r.tone.is_some_and(|t| t.one_voice == Some(true));
        let to = folder(&project, &file, one)?.join(dir.file_name().unwrap_or_default());
        Ok(Some((dir, to)))
    });
    let Some((dir, to)) = found.await? else {
        return Ok(());
    };
    let samples = |s: f64| s * f64::from(RATE);
    let (shift, end) = (
        samples(from_sec).round() as i64,
        samples(long).ceil() as i64,
    );
    let (own, its) = (work.join("own.raw"), work.join("new.raw"));
    for n in cells((0.0, long)) {
        let (a, b) = ((n * CELL - EDGE).max(0), ((n + 1) * CELL + EDGE).min(end));
        let whole = (a + shift).div_euclid(CELL)..(b + shift - 1).div_euclid(CELL) + 1;
        if a >= b || missing(&to, n..n + 1).is_empty() || !missing(&dir, whole).is_empty() {
            continue;
        }
        decode(&req.src, a + shift, b - a, &own).await?;
        decode(new, a, b - a, &its).await?;
        let (dir, to, own, its) = (dir.clone(), to.clone(), own.clone(), its.clone());
        let kept = blocking(move || {
            let mut x = raw(&own)?;
            if !same(&x, &raw(&its)?) {
                return Ok(false);
            }
            let mut cells = Cells {
                dir: &dir,
                at: vec![],
            };
            for (i, s) in x.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                *s = cells.at(a + shift + i as i64, *s);
            }
            std::fs::create_dir_all(&to)?;
            ovs_disk::write_whole(&cell_file(&to, n), wav(&x)?)?;
            Ok(true)
        });
        if !kept.await? {
            break;
        }
    }
    Ok(())
}

impl Cleaned {
    /// What names it in the key of a file made from it.
    pub(crate) fn key(&self) -> String {
        let part = |p: Option<&Path>| {
            p.and_then(Path::file_name)
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        format!("{}/{}", part(self.dir.parent()), part(Some(&self.dir)))
    }

    /// `req` with its noise removed: the same clip over a file in `work` that holds the part of its source it plays,
    /// mixed.
    pub(crate) async fn mixed(
        &self,
        req: &ClipSoundReq,
        work: &Path,
    ) -> Result<ClipSoundReq, RenderError> {
        let rate = f64::from(RATE);
        let margin = (MARGIN_SEC * req.fps).ceil() as i64;
        let off = (req.range.0 - margin).max(0);
        let to = heard(req).1 + MARGIN_SEC;
        let from = (off as f64 * rate / req.fps).round() as i64;
        let len = (to * rate).ceil() as i64 - from;
        let (own, file) = (work.join("own.raw"), work.join("clean.wav"));
        decode(&req.src, from, len, &own).await?;
        let (dir, amount, dest) = (self.dir.clone(), self.amount as f32, file.clone());
        blocking(move || {
            mix(&own, from, &dir, amount, &dest)?;
            std::fs::remove_file(&own)
        })
        .await?;
        let mut map = req.map.clone();
        if let Some(m) = &mut map {
            m.from -= off;
        }
        let mut tone = req.tone.unwrap_or_default();
        (tone.clean, tone.one_voice) = (None, None);
        Ok(ClipSoundReq {
            src: file,
            map,
            tone: Some(tone),
            range: (req.range.0 - off, req.range.1 - off),
            ..req.clone()
        })
    }

    /// The noise of the source, as it is under the mixed sound: turned down with what of the source is left, and never
    /// more than [`LEFT_DB`], as nobody measured what the model left.
    pub(crate) fn quieter(&self, noise: &[f64]) -> Vec<f64> {
        let left = 20.0 * (1.0 - self.amount).max(10f64.powf(-LEFT_DB / 20.0)).log10();
        noise.iter().map(|v| v + left).collect()
    }
}

/// How late (in samples) `made` has the sound of `own`, both left and right in turn from the same place; None when the two
/// are too unlike to tell. Looked for up to `most` samples either way, in the loudest two seconds of `made`.
pub fn late(own: &[f32], made: &[f32], most: i64) -> Option<i64> {
    const STEP: usize = 8;
    let mono =
        |x: &[f32]| -> Vec<f32> { x.as_chunks::<2>().0.iter().map(|c| c[0] + c[1]).collect() };
    let (own, made) = (mono(own), mono(made));
    let n = own.len().min(made.len());
    let long = (2 * RATE as usize).min(n);
    if long < RATE as usize / 4 {
        return None;
    }
    let power = |x: &[f32]| x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
    let hop = long / 4;
    let start = (0..=(n - long) / hop.max(1))
        .map(|i| (power(&made[i * hop..i * hop + long]), i * hop))
        .max_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    // First roughly, on every eighth sample of a sound without its high notes, then to the sample.
    let thin = |x: &[f32]| -> Vec<f32> {
        x.chunks(STEP)
            .map(|c| c.iter().sum::<f32>() / c.len() as f32)
            .collect()
    };
    let alike = |own: &[f32], made: &[f32], from: usize, len: usize, k: i64| -> f64 {
        // made[i] against own[i - k]
        let (mut xy, mut xx, mut yy) = (0.0f64, 0.0f64, 0.0f64);
        for (i, y) in made.iter().enumerate().skip(from).take(len) {
            let j = i as i64 - k;
            let (y, x) = (
                f64::from(*y),
                f64::from(*own.get(j as usize).filter(|_| j >= 0).unwrap_or(&0.0)),
            );
            xy += x * y;
            xx += x * x;
            yy += y * y;
        }
        xy / (xx * yy).sqrt().max(1e-12)
    };
    let (o, m) = (thin(&own), thin(&made));
    let (f, l) = (start / STEP, (long / STEP).min(m.len() - start / STEP));
    let far = most / STEP as i64;
    let rough =
        (-far..=far).max_by(|a, b| alike(&o, &m, f, l, *a).total_cmp(&alike(&o, &m, f, l, *b)))?;
    let near = rough * STEP as i64;
    let best = (near - 12..=near + 12)
        .map(|k| (alike(&own, &made, start, long, k), k))
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    // A steady tone is nearly as much alike a wave further on: in its place unless another one is clearly better.
    if best.0 - alike(&own, &made, start, long, 0) < 0.05 {
        return (best.0 > 0.4).then_some(0);
    }
    (best.0 > 0.4).then_some(best.1)
}

/// Reads the sound file a model gave back: its samples, left and right in turn, when it is `frames` samples long at
/// [`RATE`] with two channels; else what does not fit, in plain words.
pub async fn read_back(file: &Path, frames: i64, work: &Path) -> Result<Vec<f32>, String> {
    let p = ovs_media::sound_shape(file)
        .await
        .map_err(|e| e.to_string())?;
    if (p.rate, p.channels) != (RATE, 2) {
        return Err(format!(
            "it came back with {} channel(s) at {} Hz; it must be 2 channels at {RATE} Hz, as it was given",
            p.channels, p.rate
        ));
    }
    let raw = work.join("back.raw");
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error", "-i"]
        .map(OsString::from)
        .into();
    args.push(file.as_os_str().to_owned());
    args.extend(["-map", "0:a:0", "-c:a", "pcm_f32le", "-f", "f32le"].map(OsString::from));
    args.push(raw.as_os_str().to_owned());
    let ffmpeg = ffmpeg_path().map_err(|e| e.to_string())?;
    run(&ffmpeg, &args, RunOpts::default())
        .await
        .map_err(|e| e.to_string())?;
    let b = tokio::fs::read(&raw).await.map_err(|e| e.to_string())?;
    let _ = tokio::fs::remove_file(&raw).await;
    let made = floats(&b);
    let got = made.len() as i64 / 2;
    if got != frames {
        return Err(format!(
            "it came back {} samples {} than it was given ({got}, not {frames}); it must be as long to the sample",
            js_num((got - frames).abs() as f64),
            if got < frames { "shorter" } else { "longer" }
        ));
    }
    if made.iter().any(|v| !v.is_finite()) {
        return Err("it came back with samples that are not numbers".into());
    }
    Ok(made)
}
