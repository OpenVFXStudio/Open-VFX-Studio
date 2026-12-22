//! The sound of a clip as it goes into the mix when it is not simply its source's: through its time map
//! (`crate::speed_sound`), with its tone (`ovs_project::sound::Tone`: three bands, evened out, clearer, less noise), or
//! both. Made once for the whole clip and cached under `<project>/cache/speed/`, so the preview plays the file the
//! render mixes, and a render's chunks cut nothing: a compressor or a noise filter that started afresh at every chunk
//! border would be heard there.
//!
//! The tone is ffmpeg's own filters, no model: `afftdn` told the noise measured between the words
//! ([`ovs_media::sound_profile`]), a shelf, a bell and a shelf, `acompressor` set around the recording's own level, and
//! two gentle bells that bring speech forward. The noise and the level are measured over the whole source file, so
//! both halves of a split clip come out alike. What a model cleaned (`Tone::clean`, `crate::clean`) is mixed in before
//! all of it.
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use ovs_media::{ProgressFn, RunOpts, SoundProfile, TempDir, ffmpeg_path, run, with_temp_output};
use ovs_project::SpeedMap;
use ovs_project::cuts::{SoundReach, sound_reach};
use ovs_project::ops::State;
use ovs_project::sound::Tone;

use crate::js::js_num;
use crate::scene::{RenderError, sha};
use crate::speed_media::{bad, made_or_cached, stamp};
use crate::speed_sound::{SoundReq, speed_sound_path, speed_sound_run};

/// How much of the source before the clip runs through the filters first, so they are settled at its first sample.
const LEAD_SEC: f64 = 1.0;

/// The sound of one clip that has a speed, a tone, or both.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipSoundReq {
    pub src: PathBuf,
    pub map: Option<SpeedMap>,
    pub tone: Option<Tone>,
    /// The clip's timeline length in frames.
    pub len: i64,
    pub fps: f64,
    pub sample_rate: u32,
    /// The source range the clip shows (`in`, `out`, frames).
    pub range: (i64, i64),
}

impl ClipSoundReq {
    /// What clip `c` of the project needs made of the sound in `src`, with what its transitions play past its edges; None
    /// when it is played as it is.
    pub fn of(state: &State, c: &ovs_project::ClipItem, src: PathBuf) -> Option<ClipSoundReq> {
        let tone = c.sound.and_then(|s| s.tone.set());
        if c.speed.is_none() && tone.is_none() {
            return None;
        }
        let SoundReach { map, len, range } = sound_reach(state, c);
        Some(ClipSoundReq {
            src,
            map,
            tone,
            len,
            fps: state.project.fps,
            sample_rate: crate::compose::graph::SAMPLE_RATE,
            range,
        })
    }

    /// The first frame of the file in the clip's own time: its `speedCut`, or its `in` without speed.
    pub fn cut(&self) -> i64 {
        self.map.as_ref().map_or(self.range.0, |m| m.cut)
    }

    /// This sound as it is heard where nobody can be asked to have its noise removed first (the preview, a reading of the
    /// mix): without `clean` when that is not there. A render refuses instead (`crate::preflight`).
    pub fn played(mut self, project_dir: &Path) -> ClipSoundReq {
        if crate::clean::of(&self, project_dir).is_err()
            && let Some(t) = &mut self.tone
        {
            (t.clean, t.one_voice) = (None, None);
        }
        self
    }

    /// The part the time map makes: all of it without a tone, what the tone is put on with one.
    fn speed(&self) -> Option<SoundReq> {
        self.map.as_ref().map(|map| SoundReq {
            src: self.src.clone(),
            map: map.clone(),
            len: self.len,
            fps: self.fps,
            sample_rate: self.sample_rate,
            range: self.range,
        })
    }
}

/// Where the sound of `req` is (or will be) cached: `<project>/cache/speed/<hash>.wav`.
pub fn clip_sound_path(req: &ClipSoundReq, project_dir: &Path) -> Result<PathBuf, RenderError> {
    let speed = req
        .speed()
        .map(|s| speed_sound_path(&s, project_dir))
        .transpose()?;
    let Some(tone) = &req.tone else {
        return speed.ok_or_else(|| bad("a clip without speed or tone has no sound of its own"));
    };
    if req.len < 1 || !(req.fps.is_finite() && req.fps > 0.0) || req.sample_rate == 0 {
        return Err(bad(format!(
            "a clip's sound needs a length of at least 1 frame, fps above 0 and a sample rate, not {}, {} and {}",
            req.len, req.fps, req.sample_rate
        )));
    }
    let from = match &speed {
        Some(p) => p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        None => req.range.0.to_string(),
    };
    let mut parts = vec![
        "clip-tone-1".to_string(),
        stamp(&req.src)?,
        from,
        serde_json::to_string(tone).map_err(|e| bad(e.to_string()))?,
        req.len.to_string(),
        js_num(req.fps),
        req.sample_rate.to_string(),
    ];
    parts.extend(crate::clean::of(req, project_dir)?.map(|c| c.key()));
    let hash = sha(&parts.iter().map(String::as_bytes).collect::<Vec<_>>());
    Ok(project_dir
        .join("cache")
        .join("speed")
        .join(format!("{hash}.wav")))
}

/// Whether the sound of `req` is in the cache already (making it would be no work).
pub async fn clip_sound_cached(
    req: &ClipSoundReq,
    project_dir: &Path,
) -> Result<bool, RenderError> {
    Ok(tokio::fs::try_exists(clip_sound_path(req, project_dir)?).await?)
}

/// The files of `req` a render reads or makes on the way: its own, and the speed sound its tone is put on.
pub fn clip_sound_files(
    req: &ClipSoundReq,
    project_dir: &Path,
) -> Result<Vec<PathBuf>, RenderError> {
    let mut files = vec![clip_sound_path(req, project_dir)?];
    // (What a cleaned sound goes through on the way is in a work folder.)
    let kept = req
        .tone
        .is_some_and(|t| t.set().is_none_or(|t| t.clean.is_none()));
    if let (Some(s), true) = (req.speed(), kept) {
        files.push(speed_sound_path(&s, project_dir)?);
    }
    Ok(files)
}

/// Where the profile of `src` is kept (`<project>/cache/sound/<hash>.json`).
fn profile_file(src: &Path, project_dir: &Path) -> Result<(PathBuf, PathBuf), RenderError> {
    let dir = project_dir.join("cache").join("sound");
    // 2: with how steady the noise is.
    let hash = sha(&[b"sound-profile-2", stamp(src)?.as_bytes()]);
    let file = dir.join(format!("{hash}.json"));
    Ok((dir, file))
}

/// The noise and the level of `src` when they have been measured already (a sound with `denoise` or `even` was made).
pub async fn known_profile(src: &Path, project_dir: &Path) -> Option<SoundProfile> {
    let (_, file) = profile_file(src, project_dir).ok()?;
    serde_json::from_slice(&tokio::fs::read(&file).await.ok()?).ok()
}

/// The noise and the level of `src`, measured once ([`profile_file`]).
async fn profile_of(src: &Path, project_dir: &Path) -> Result<SoundProfile, RenderError> {
    if let Some(p) = known_profile(src, project_dir).await {
        return Ok(p);
    }
    let (dir, file) = profile_file(src, project_dir)?;
    tokio::fs::create_dir_all(&dir).await?;
    let p = ovs_media::sound_profile(src, &dir).await?;
    let json = serde_json::to_vec(&p).map_err(|e| bad(e.to_string()))?;
    let made = with_temp_output(&file, |tmp| async move {
        tokio::fs::write(tmp, json).await?;
        Ok::<_, ovs_media::MediaError>(())
    })
    .await;
    made_or_cached(&file, made).await?;
    Ok(p)
}

/// A number for a filter: four places, no trailing zeros.
fn n4(v: f64) -> String {
    let v = (v * 1e4).round() / 1e4;
    js_num(if v == 0.0 { 0.0 } else { v })
}

/// Samples `afftdn` gives its sound late by: two of its steps of 1/80 s.
fn noise_delay(sr: u32) -> i64 {
    2 * i64::from(sr / 80)
}

/// The filters of a tone, in the order they work, and how many samples late the sound comes out of them. `profile` is
/// the source's (needed for `denoise` and `even`).
pub fn tone_filters(tone: &Tone, profile: Option<&SoundProfile>, sr: u32) -> (Vec<String>, i64) {
    let set = |v: Option<f64>| v.filter(|v| *v != 0.0);
    let (mut f, mut late) = (vec![], 0);
    if let (Some(d), Some(p)) = (set(tone.denoise), profile) {
        // The noise as measured, a little over it: right at it, some of it flickers through. `afftdn` takes one level
        // and what each band differs from it, 24 dB at most either way.
        let over: Vec<f64> = p.noise.iter().map(|v| v + 5.0).collect();
        let (lo, hi) = over
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        let floor = ((lo + hi) / 2.0).clamp(-80.0, -20.0);
        let bands: Vec<String> = over
            .iter()
            .map(|v| n4((v - floor).clamp(-24.0, 24.0)))
            .collect();
        f.push(format!(
            "afftdn=nr={}:nf={}:nt=c:bn={}",
            n4(4.0 + 20.0 * d),
            n4(floor),
            bands.join("|")
        ));
        late = noise_delay(sr);
    }
    if let Some(g) = set(tone.low) {
        f.push(format!("lowshelf=f=200:t=q:w=0.7:g={}", n4(g)));
    }
    if let Some(g) = set(tone.mid) {
        f.push(format!("equalizer=f=1000:t=o:w=2:g={}", n4(g)));
    }
    if let Some(g) = set(tone.high) {
        f.push(format!("highshelf=f=4000:t=q:w=0.7:g={}", n4(g)));
    }
    if let (Some(e), Some(p)) = (set(tone.even), profile) {
        // Loud words come down and quiet ones up, towards the recording's own level: over a point 10 dB under it the
        // sound changes by 1/ratio, then all of it goes up by what a word at that level lost.
        let ratio = 1.0 + 3.0 * e;
        let from = 10f64.powf((p.level - 10.0).clamp(-60.0, 0.0) / 20.0);
        let up = 10f64.powf(10.0 * (1.0 - 1.0 / ratio) / 20.0);
        f.push(format!(
            "acompressor=threshold={}:ratio={}:attack=5:release=120:makeup={}",
            js_num((from * 1e6).round() / 1e6),
            n4(ratio),
            n4(up)
        ));
    }
    if let Some(c) = set(tone.clarity) {
        f.push(format!("equalizer=f=280:t=o:w=1.2:g={}", n4(-3.0 * c)));
        f.push(format!("equalizer=f=3200:t=o:w=1.4:g={}", n4(5.0 * c)));
    }
    (f, late)
}

/// Makes the sound of `req` or finds it in the cache: a stereo WAV at its sample rate, exactly the clip's length to the
/// sample, reporting how far it is (0..1). The file with a tone is 32-bit float, so a band turned up is not cut off
/// before the clip's volume turns it down.
pub async fn clip_sound_run(
    req: &ClipSoundReq,
    project_dir: &Path,
    on_progress: Option<ProgressFn>,
) -> Result<PathBuf, RenderError> {
    let dest = clip_sound_path(req, project_dir)?;
    let Some(tone) = &req.tone else {
        return match &req.speed() {
            Some(s) => speed_sound_run(s, project_dir, on_progress).await,
            None => Err(bad("a clip without speed or tone has no sound of its own")),
        };
    };
    if tokio::fs::try_exists(&dest).await? {
        crate::speed_media::touch(&dest);
        return Ok(dest);
    }
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let sr = f64::from(req.sample_rate);
    let total = (req.len as f64 * sr / req.fps).round() as i64;
    let mut profile = match tone.denoise.is_some() || tone.even.is_some() {
        true => Some(profile_of(&req.src, project_dir).await?),
        false => None,
    };
    // With its noise removed the clip is made of a mixed file, and all that comes of that on the way goes when this ends.
    let work = match crate::clean::of(req, project_dir)? {
        Some(c) => {
            let work = TempDir::new_in(dest.parent().unwrap_or(project_dir), "clean").await?;
            if let Some(p) = &mut profile {
                p.noise = c.quieter(&p.noise);
            }
            Some((c.mixed(req, work.path()).await?, work))
        }
        None => None,
    };
    let (req, project_dir) = match &work {
        Some((r, w)) => (r, w.path()),
        None => (req, project_dir),
    };
    let speed = req.speed();
    // The file read, where the clip starts in it, and the lead of it before the clip, in samples.
    let (file, start, lead) = match &speed {
        Some(s) => (speed_sound_run(s, project_dir, None).await?, 0.0, 0),
        None => {
            let start = req.range.0 as f64 / req.fps;
            let lead = (start.min(LEAD_SEC) * sr).floor();
            (req.src.clone(), start - lead / sr, lead as i64)
        }
    };
    let (filters, late) = tone_filters(tone, profile.as_ref(), req.sample_rate);
    let mut chain = vec![format!(
        "aformat=sample_fmts=fltp:sample_rates={}:channel_layouts=stereo",
        req.sample_rate
    )];
    if lead > 0 {
        // The sound's place in the file is counted from where the reading starts, also when it begins later.
        chain.push("aresample=async=1:first_pts=0".into());
    }
    chain.push(format!("atrim=end_sample={}", lead + total));
    chain.push("asetpts=PTS-STARTPTS".into());
    if late > 0 {
        // The end of the sound comes out of the filter only when more goes in after it.
        chain.push(format!("apad=pad_len={}", late * 2));
    }
    chain.extend(filters);
    chain.push(format!("atrim=start_sample={}", lead + late));
    chain.push("asetpts=PTS-STARTPTS".into());
    chain.push(format!("apad=whole_len={total}"));
    chain.push(format!("atrim=end_sample={total}"));
    let sec = |v: f64| js_num((v * 1e6).round() / 1e6);
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error", "-ss"]
        .map(OsString::from)
        .into();
    args.push(sec(start).into());
    args.push("-t".into());
    args.push(sec((lead + total) as f64 / sr + 0.1).into());
    args.push("-i".into());
    args.push(file.into_os_string());
    args.extend(["-map", "0:a:0", "-vn", "-sn", "-dn", "-af"].map(OsString::from));
    args.push(chain.join(",").into());
    args.extend(["-map_metadata", "-1", "-c:a", "pcm_f32le", "-f", "wav"].map(OsString::from));
    let opts = RunOpts {
        on_progress,
        duration_sec: Some(total as f64 / sr),
        ..Default::default()
    };
    let made = with_temp_output(&dest, |tmp| async move {
        args.push(tmp.into_os_string());
        run(&ffmpeg_path()?, &args, opts).await?;
        Ok::<_, RenderError>(())
    })
    .await;
    made_or_cached(&dest, made).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_the_filters_of_what_it_sets() {
        let none = tone_filters(&Tone::default(), None, 48000);
        assert_eq!(none, (vec![], 0));
        let zero = Tone {
            low: Some(0.0),
            even: Some(0.0),
            ..Default::default()
        };
        assert_eq!(tone_filters(&zero, None, 48000), (vec![], 0));
        let p = SoundProfile {
            noise: vec![-45.0; 15],
            level: -20.0,
            pauses: None,
        };
        let all = Tone {
            clean: None,
            one_voice: None,
            low: Some(3.0),
            mid: Some(-1.25),
            high: Some(12.0),
            even: Some(1.0),
            clarity: Some(0.5),
            denoise: Some(0.5),
        };
        let (f, late) = tone_filters(&all, Some(&p), 48000);
        assert_eq!(late, 1200);
        let zeros = vec!["0"; 15].join("|");
        assert_eq!(
            f,
            [
                &format!("afftdn=nr=14:nf=-40:nt=c:bn={zeros}"),
                "lowshelf=f=200:t=q:w=0.7:g=3",
                "equalizer=f=1000:t=o:w=2:g=-1.25",
                "highshelf=f=4000:t=q:w=0.7:g=12",
                "acompressor=threshold=0.031623:ratio=4:attack=5:release=120:makeup=2.3714",
                "equalizer=f=280:t=o:w=1.2:g=-1.5",
                "equalizer=f=3200:t=o:w=1.4:g=2.5",
            ]
        );
    }
}
