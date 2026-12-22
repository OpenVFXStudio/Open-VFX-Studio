//! What a recording is like, for the voice tools of a clip (ovs-render `tone.rs`): the noise under it, band by band, and
//! how loud its speech is. Measured over the whole file, so both halves of a split clip are treated alike.
use std::ffi::OsString;
use std::io::{BufReader, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::fft::Fft;
use crate::{Result, RunOpts, TempDir, ffmpeg_path, run};

/// The centres of the noise bands (Hz): those of ffmpeg's `afftdn`. The last is over what a 48 kHz file holds.
pub const NOISE_BANDS: [f64; 15] = [
    80.0, 125.0, 195.0, 300.0, 455.0, 690.0, 1000.0, 1500.0, 2500.0, 4000.0, 6000.0, 9000.0,
    13500.0, 20500.0, 31000.0,
];

const RATE: u32 = 48000;
const WINDOW: usize = 4096;
/// Under this (dBFS) a stretch is digital silence, not noise.
const SILENT: f64 = -100.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundProfile {
    /// The noise in each band of [`NOISE_BANDS`], in dB: white noise of RMS -50 dBFS has -50 in every one.
    pub noise: Vec<f64>,
    /// The level of the sound itself without its pauses (RMS, dBFS).
    pub level: f64,
    /// How much the noise in the pauses goes up and down (dB), and how loud it is there (dBFS); absent when there is
    /// too little sound to tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pauses: Option<(f64, f64)>,
}

/// Windows needed to say how steady a noise is (about 5 s).
const ENOUGH: usize = 60;
/// Windows left out at either end (about 2.5 s), at most an eighth of the sound.
const ENDS: usize = 30;
/// Over this many dB between neighbouring steps of the quietest windows the noise is not a steady one. A made fan, hum or
/// hiss gives 0.1 to 0.4, gusts of wind over words 1.1 and more. Gusts alone gave 0.7: they are let go, for no word is
/// better than a wrong one.
const SWING: f64 = 0.8;

impl SoundProfile {
    /// Whether the noise under the sound comes and goes (wind, traffic, voices), so that a filter that learns one noise
    /// cannot take it out. False when it is steady, when it is too quiet to matter, and when nobody can tell.
    pub fn unsteady(&self) -> bool {
        self.pauses
            .is_some_and(|(swing, loud)| swing > SWING && loud > -60.0 && loud > self.level - 35.0)
    }
}

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-16).log10()
}

/// Bins of each band: to half way (on a log scale) to its neighbours.
fn bins() -> Vec<(usize, usize)> {
    let bin = |hz: f64| (hz * WINDOW as f64 / f64::from(RATE)).round() as usize;
    (0..14)
        .map(|b| {
            let c = NOISE_BANDS[b];
            let lo = if b == 0 {
                20.0
            } else {
                (c * NOISE_BANDS[b - 1]).sqrt()
            };
            let hi = (c * NOISE_BANDS[b + 1]).sqrt().min(23_500.0);
            let lo = bin(lo).max(1);
            (lo, bin(hi).max(lo))
        })
        .collect()
}

/// The profile of mono 16-bit sound at 48 kHz.
fn profile(mut raw: impl Read) -> std::io::Result<SoundProfile> {
    let bins = bins();
    let mut fft = Fft::new(WINDOW);
    let (mut bytes, mut power) = (vec![0u8; WINDOW * 2], vec![]);
    let mut bands: Vec<Vec<f32>> = vec![vec![]; bins.len()];
    let mut levels: Vec<f64> = vec![];
    loop {
        let mut got = 0;
        while got < bytes.len() {
            let n = raw.read(&mut bytes[got..])?;
            if n == 0 {
                break;
            }
            got += n;
        }
        // The end of the file: too short a window says little, unless it is all there is.
        if got < bytes.len() && (!levels.is_empty() || got == 0) {
            break;
        }
        let x: Vec<f32> = bytes[..got / 2 * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
            .collect();
        let mean = x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len().max(1) as f64;
        levels.push(mean);
        // A window with a cut to digital silence in it holds only part of the noise.
        let whole = x.chunks(WINDOW / 4).all(|q| {
            db(q.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / q.len() as f64) > SILENT
        });
        if whole && !x.is_empty() {
            fft.power(&x, &mut power);
            for (b, &(lo, hi)) in bins.iter().enumerate() {
                let p = power[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32;
                bands[b].push(db(f64::from(p)) as f32);
            }
        }
        if got < bytes.len() {
            break;
        }
    }
    let pauses = pauses(&bands, &levels);
    // The quietest tenth of the windows is the noise between the words.
    let mut noise: Vec<f64> = bands
        .iter_mut()
        .map(|b| {
            b.sort_by(f32::total_cmp);
            b.get(b.len() / 10)
                .map_or(-160.0, |v| (f64::from(*v) * 100.0).round() / 100.0)
        })
        .collect();
    noise.push(noise.last().copied().unwrap_or(-160.0));
    Ok(SoundProfile {
        noise,
        level: gated(&levels),
        pauses,
    })
}

/// [`SoundProfile::pauses`]. Between the words lies the noise alone, so the quietest windows are looked at: their levels
/// at 2, 5 and 10 % of all, band by band. The smaller of the two steps counts: a speaker who hardly pauses makes only the
/// second one big. The bands in the middle have enough bins to hold still for a steady noise. Where the sound begins and
/// ends is left out: a fade there is no change of the noise.
fn pauses(bands: &[Vec<f32>], levels: &[f64]) -> Option<(f64, f64)> {
    let ends = (bands[0].len() / 8).min(ENDS);
    let n = bands[0].len() - 2 * ends;
    if n < ENOUGH {
        return None;
    }
    let mid = &bands[4..12];
    let (mut first, mut second) = (0.0, 0.0);
    for b in mid {
        let mut b = b[ends..ends + n].to_vec();
        b.sort_by(f32::total_cmp);
        let at = |part: f64| f64::from(b[(n as f64 * part) as usize]);
        first += at(0.05) - at(0.02);
        second += at(0.10) - at(0.05);
    }
    let mut loud = levels.to_vec();
    loud.sort_by(f64::total_cmp);
    let two = |v: f64| (v * 100.0).round() / 100.0;
    Some((
        two(f64::min(first, second) / mid.len() as f64),
        two(db(loud[loud.len() / 10])),
    ))
}

/// The mean level of the windows that are not pauses: those within 15 dB of the mean of all over -60 dBFS.
fn gated(levels: &[f64]) -> f64 {
    let over = |least: f64| {
        let kept: Vec<f64> = levels.iter().copied().filter(|p| db(*p) > least).collect();
        (!kept.is_empty()).then(|| db(kept.iter().sum::<f64>() / kept.len() as f64))
    };
    let level = over(-60.0)
        .and_then(|first| over(first - 15.0))
        .unwrap_or(-60.0);
    (level * 100.0).round() / 100.0
}

/// Measures the first sound stream of `src`; `work` is a folder to decode into.
pub async fn sound_profile(src: &Path, work: &Path) -> Result<SoundProfile> {
    let dir = TempDir::new_in(work, "profile").await?;
    let raw = dir.path().join("mono.raw");
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error", "-i"]
        .map(OsString::from)
        .into();
    args.push(src.as_os_str().to_owned());
    args.extend(["-map", "0:a:0", "-vn", "-ac", "1", "-ar"].map(OsString::from));
    args.push(RATE.to_string().into());
    args.extend(["-f", "s16le"].map(OsString::from));
    args.push(raw.as_os_str().to_owned());
    run(&ffmpeg_path()?, &args, RunOpts::default()).await?;
    let read = raw.clone();
    let made =
        tokio::task::spawn_blocking(move || profile(BufReader::new(std::fs::File::open(read)?)))
            .await
            .map_err(std::io::Error::other)??;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(x: impl Iterator<Item = f64>) -> Vec<u8> {
        x.flat_map(|v| ((v * 32768.0) as i16).to_le_bytes())
            .collect()
    }

    /// Words of -20 dBFS over noise of -50, half a second each second.
    #[test]
    fn hears_the_noise_under_the_words_and_the_words_over_it() {
        let mut rng = fastrand::Rng::with_seed(3);
        let noise = 10f64.powf(-50.0 / 20.0) * 3f64.sqrt();
        let x: Vec<u8> = raw((0..480_000).map(|i| {
            let t = i as f64 / 48_000.0;
            let word = if t.fract() < 0.5 {
                0.1 * std::f64::consts::SQRT_2 * (t * 700.0 * std::f64::consts::TAU).sin()
            } else {
                0.0
            };
            word + (rng.f64() * 2.0 - 1.0) * noise
        }));
        let p = profile(x.as_slice()).unwrap();
        assert_eq!(p.noise.len(), NOISE_BANDS.len());
        // The quietest tenth lies under the mean, the more so in the low bands (few bins); `tone.rs` counts on it.
        for (hz, n) in NOISE_BANDS.iter().zip(&p.noise).skip(2) {
            assert!((-54.0..-49.0).contains(n), "{hz} Hz: {n}");
        }
        assert!((p.level + 20.3).abs() < 1.0, "{}", p.level);
    }

    /// 20 s of `word(t) + noise(t) * hiss`, the words -20 dBFS, half a second each second.
    fn over(noise: impl Fn(f64) -> f64, words: bool) -> SoundProfile {
        let mut rng = fastrand::Rng::with_seed(5);
        let x = raw((0..960_000).map(|i| {
            let t = i as f64 / 48_000.0;
            let on = words && t.fract() < 0.5;
            let word = if on {
                0.14 * (t * 700.0 * std::f64::consts::TAU).sin()
            } else {
                0.0
            };
            word + (rng.f64() * 2.0 - 1.0) * noise(t)
        }));
        profile(x.as_slice()).unwrap()
    }

    #[test]
    fn tells_a_steady_noise_from_one_that_comes_and_goes() {
        // Gusts of several seconds, 25 dB from the calm to the gust.
        let gusts = |t: f64| {
            0.03 * 10f64.powf((12.5 * (t * 0.9).sin() * (t * 0.37 + 1.0).cos() - 6.0) / 20.0)
        };
        for (what, p, want) in [
            ("a fan", over(|_| 0.02, true), false),
            ("a fan without a word", over(|_| 0.02, false), false),
            (
                "a fan, faded in and out",
                over(|t| 0.02 * (t / 2.0).min((20.0 - t) / 2.0).min(1.0), true),
                false,
            ),
            ("gusts", over(gusts, true), true),
            ("gusts nobody hears", over(|t| gusts(t) * 0.01, true), false),
        ] {
            assert_eq!(p.unsteady(), want, "{what}: {:?} {}", p.pauses, p.level);
        }
        // Three seconds say nothing.
        let short = raw((0..144_000).map(|i| (i as f64 / 1e4).sin() * 0.1));
        assert_eq!(profile(short.as_slice()).unwrap().pauses, None);
    }

    #[test]
    fn digital_silence_is_not_the_noise_of_a_recording() {
        let mut rng = fastrand::Rng::with_seed(3);
        let x: Vec<u8> = raw((0..480_000).map(|i| {
            if i % 48_000 < 24_000 {
                0.0
            } else {
                (rng.f64() * 2.0 - 1.0) * 0.0173
            }
        }));
        let p = profile(x.as_slice()).unwrap();
        assert!((p.noise[8] + 40.0).abs() < 3.0, "{:?}", p.noise);
        assert_eq!(
            profile(raw((0..9000).map(|_| 0.0)).as_slice())
                .unwrap()
                .noise[8],
            -160.0
        );
        assert_eq!(profile(&[][..]).unwrap().level, -60.0);
    }
}
