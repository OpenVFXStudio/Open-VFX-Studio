//! The sound of a clip with speed: its source's sound through its time map, pitch kept ([`crate::stretch`]), exactly
//! the clip's length, cached under `<project>/cache/speed/`. The render plays it for every clip with speed (a constant
//! speed too: stretched per chunk, the sound clicked at every chunk boundary); the preview for a ramp or a reversed
//! clip.
//!
//! ffmpeg decodes the sound the clip plays to a raw file; it is stretched here, through the whole map in one pass that
//! holds a second or so of it, straight into the WAV. See "Clip speed" in the stage 2 spec and plan, in
//! Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design, 2026-12-17-clip-speed).
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ovs_media::{ProgressFn, RunOpts, TempDir, ffmpeg_path, probe, run, with_temp_output};
use ovs_project::{SpeedMap, TimeMap};

use crate::js::{js_num, js_round};
use crate::scene::{RenderError, sha};
use crate::speed_media::{bad, made_or_cached, stamp};
use crate::stretch::{self, Raw};

/// The sound of one clip with speed.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundReq {
    pub src: PathBuf,
    pub map: SpeedMap,
    /// The clip's timeline length in frames.
    pub len: i64,
    pub fps: f64,
    pub sample_rate: u32,
    /// The source range the clip shows (`in`, `out`, frames, `out` exclusive). Slowed, its ends blend with a few
    /// hundredths of a second of the source around it.
    pub range: (i64, i64),
}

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

fn put(w: &mut impl Write, s: [f32; 2]) -> io::Result<()> {
    for v in s {
        let s = (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_all(&s.to_le_bytes())?;
    }
    Ok(())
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
        // its file does so here. 5: a compressed file does not begin with a hole. 6: stretched by us, no longer late.
        b"speed-sound-6",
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

/// Decodes source frames `a..b` (fractional) of `src`'s sound to raw f32le stereo at `sr`: all of them, silent where it
/// has none. Read from a little earlier ([`ovs_media::SOUND_LEAD`]).
async fn decode(
    src: &Path,
    (a, b): (f64, f64),
    fps: f64,
    sr: u32,
    dest: &Path,
    progress: Option<(f64, ProgressFn)>,
) -> Result<(), RenderError> {
    let lead = (a / fps).clamp(0.0, ovs_media::SOUND_LEAD);
    let mut args: Vec<OsString> = ovs_media::sound_from(a / fps - lead)
        .into_iter()
        .map(os)
        .collect();
    args.extend([os("-t"), os(js_num((b - a) / fps + lead)), os("-i")]);
    args.push(src.as_os_str().to_owned());
    args.extend(["-map", "0:a:0", "-vn", "-sn", "-dn", "-af"].map(os));
    args.push(os(format!(
        "{},aformat=sample_rates={sr},apad,atrim=start_sample={}:end_sample={}",
        ovs_media::KEEP_PLACE,
        js_num(js_round(lead * f64::from(sr))),
        js_num(js_round(((b - a) / fps + lead) * f64::from(sr)))
    )));
    args.extend(["-ac", "2", "-ar"].map(os));
    args.push(os(sr.to_string()));
    args.extend(["-c:a", "pcm_f32le", "-f", "f32le"].map(os));
    args.push(dest.as_os_str().to_owned());
    ffmpeg(args, progress).await
}

/// The clip's sound through its time map, as a 16-bit stereo WAV at `sample_rate`, exactly `len / fps` seconds long
/// (to the sample), cached at `<project>/cache/speed/<hash>.wav` ([`sound_dest`]). The source's sound over the clip's
/// range is decoded to raw PCM, reversed when the clip plays backwards, stretched ([`crate::stretch`]) and padded with
/// silence where the source has no more sound.
pub async fn speed_sound(req: &SoundReq, project_dir: &Path) -> Result<PathBuf, RenderError> {
    speed_sound_run(req, project_dir, None).await
}

/// [`speed_sound`], reporting how far it is (0..1) as it decodes and stretches.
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

    // 1. The source's sound the clip plays, in the playing direction, with a little of the source on both sides: the
    //    windows of a slowed clip reach past its ends.
    let q = played(&tm, len);
    let span = q[len as usize];
    let (lo, hi) = if tm.reverse() {
        let hi = tm.key_time(0.0) + 1.0;
        ((hi - span).max(range.0 as f64).max(0.0), hi)
    } else {
        let lo = tm.key_time(0.0);
        (lo, (lo + span).min(range.1 as f64))
    };
    let around = stretch::around(sr) as f64 / srf * fps;
    let (a, b) = ((lo - around).max(0.0), hi + around);
    let mut pcm = wd.join("source.raw");
    let sounds = probe(src).await?.has_audio && hi - lo > 1e-9;
    if sounds {
        decode(
            src,
            (a, b),
            fps,
            sr,
            &pcm,
            report.timed((b - a) / fps, 0.0, 0.2),
        )
        .await?;
        if tm.reverse() {
            let (from, to) = (pcm, wd.join("source-reversed.raw"));
            pcm = to.clone();
            blocking(move || reverse_pcm(&from, &to, 2)).await?;
        }
    }
    // Where the clip's first sample is in it.
    let off = (if tm.reverse() { b - hi } else { lo - a }) / fps * srf;
    report.at(0.25);

    // 2. Stretched into the WAV. Nobody waits any more: it stops at the next window.
    let total = (len as f64 * srf / fps).round() as i64;
    let place = move |y: i64| {
        let t = y as f64 / srf * fps;
        let i = (t as usize).min(q.len() - 2);
        off + (q[i] + (q[i + 1] - q[i]) * (t - i as f64)) / fps * srf
    };
    let given_up = GivenUp::default();
    let stop = given_up.0.clone();
    let made = with_temp_output(&dest, |tmp| async move {
        blocking(move || {
            let mut src = Raw::open(sounds.then(|| File::open(&pcm)).transpose()?)?;
            let mut w = BufWriter::new(File::create(&tmp)?);
            write_wav_header(&mut w, total, sr)?;
            let go_on = |done: i64| {
                report.at(0.25 + 0.75 * done as f64 / total as f64);
                !stop.load(Ordering::Relaxed)
            };
            stretch::stretch(&mut src, place, total, sr, |s| put(&mut w, s), go_on)?;
            w.flush()?;
            report.at(1.0);
            Ok(())
        })
        .await
    })
    .await;
    drop(given_up);
    made_or_cached(&dest, made).await
}

/// Says so when it goes.
#[derive(Default)]
struct GivenUp(Arc<AtomicBool>);

impl Drop for GivenUp {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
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
    fn a_wav_header_says_16_bit_stereo() {
        let mut v = vec![];
        write_wav_header(&mut v, 10, 48000).unwrap();
        assert_eq!(v.len(), 44);
        assert_eq!(&v[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(v[4..8].try_into().unwrap()), 76);
        assert_eq!(u32::from_le_bytes(v[40..44].try_into().unwrap()), 40);
    }
}
