//! The beats of a piece of music, for the marks on its clip. Onsets (how much louder the spectrum gets, band by band)
//! every 10 ms; the pace they repeat at (autocorrelation, around 120 a minute when several fit); then the row of beats
//! that keeps that pace and falls on the strongest onsets (dynamic programming, after D. Ellis, "Beat Tracking by
//! Dynamic Programming", 2007). Written here, no model and no library.
use std::ffi::OsString;
use std::io::{BufReader, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::fft::Fft;
use crate::sound_place::KEEP_PLACE;
use crate::{Result, RunOpts, TempDir, ffmpeg_path, run};

const RATE: usize = 24_000;
const WINDOW: usize = 1024;
/// 10 ms.
const HOP: usize = 240;
const PER_SEC: f64 = (RATE / HOP) as f64;
const BANDS: usize = 32;
/// Beats between these are looked for: 45 to 210 a minute.
const SHORTEST: usize = 28;
const LONGEST: usize = 133;
/// How firmly the row keeps its pace.
const TIGHT: f64 = 100.0;
/// How much of itself the row of onsets must be again one, two and four beats later (0 to 1). Speech reaches 0.1, noise
/// 0.03; quiet music without drums 0.16, a song with them 0.45 and more.
const STEADY: f64 = 0.13;
/// Seconds of beats that make a rhythm.
const ENOUGH: f64 = 5.0;

/// `beats`: seconds into the file, in order; none when the sound has no steady beat. `bpm`: their pace, 0 without any.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Beats {
    pub bpm: f64,
    pub beats: Vec<f64>,
}

/// How much the sound rises at each hop of mono 16-bit sound at [`RATE`].
fn onsets(mut raw: impl Read) -> std::io::Result<Vec<f64>> {
    let mut fft = Fft::new(WINDOW);
    // Bands from 40 Hz to 11 kHz, each at least one bin.
    let edge = |b: usize| 40.0 * (11_000.0f64 / 40.0).powf(b as f64 / BANDS as f64);
    let bin = |hz: f64| (hz * WINDOW as f64 / RATE as f64).round() as usize;
    let bands: Vec<(usize, usize)> = (0..BANDS)
        .map(|b| {
            (
                bin(edge(b)).max(1),
                bin(edge(b + 1)).max(bin(edge(b)).max(1) + 1),
            )
        })
        .collect();
    // The window stands with its middle on the hop: the first half is before the file.
    let mut x = vec![0f32; WINDOW];
    let mut bytes = vec![0u8; HOP * 2];
    let (mut power, mut was) = (vec![], vec![0f64; BANDS]);
    let mut out = vec![];
    let mut left = WINDOW / 2 / HOP + 1;
    loop {
        let mut got = 0;
        while got < bytes.len() {
            let n = raw.read(&mut bytes[got..])?;
            if n == 0 {
                break;
            }
            got += n;
        }
        if got < bytes.len() {
            if left == 0 {
                break;
            }
            left -= 1;
            bytes[got..].fill(0);
        }
        x.copy_within(HOP.., 0);
        for (s, b) in x[WINDOW - HOP..].iter_mut().zip(bytes.as_chunks::<2>().0) {
            *s = f32::from(i16::from_le_bytes(*b)) / 32768.0;
        }
        fft.power(&x, &mut power);
        let mut rise = 0.0;
        for ((lo, hi), was) in bands.iter().zip(&mut was) {
            let p = power[*lo..*hi].iter().map(|v| f64::from(*v)).sum::<f64>() / (hi - lo) as f64;
            // Loudness as the ear has it: under about -70 dB nothing rises.
            let l = (1.0 + p * 1e7).ln();
            rise += (l - *was).max(0.0);
            *was = l;
        }
        out.push(rise);
    }
    // Hop k read up to sample (k + 1) * HOP: its window's middle is WINDOW / 2 before that.
    Ok(out)
}

/// Each onset over what is usual around it, in deviations: a quiet verse counts as a loud chorus does.
fn over_usual(on: &[f64]) -> Vec<f64> {
    let half = (0.5 * PER_SEC) as usize;
    let mut sum = vec![0.0; on.len() + 1];
    for (i, v) in on.iter().enumerate() {
        sum[i + 1] = sum[i] + v;
    }
    let mut x: Vec<f64> = (0..on.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(on.len()));
            on[i] - (sum[b] - sum[a]) / (b - a) as f64
        })
        .collect();
    let dev = (x.iter().map(|v| v * v).sum::<f64>() / x.len().max(1) as f64).sqrt();
    if dev > 1e-6 {
        x.iter_mut().for_each(|v| *v /= dev);
    } else {
        x.fill(0.0);
    }
    // An onset is spread over a few hops: neighbours count a little, so a beat a hop off still finds it.
    let at = |i: isize| x.get(i as usize).copied().unwrap_or(0.0).max(0.0);
    (0..x.len() as isize)
        .map(|i| at(i) + 0.5 * (at(i - 1) + at(i + 1)) + 0.15 * (at(i - 2) + at(i + 2)))
        .collect()
}

/// The pace the onsets repeat at, in hops.
fn pace(x: &[f64]) -> Option<f64> {
    let far = (LONGEST * 4 + 2).min(x.len() / 2);
    if far <= LONGEST {
        return None;
    }
    let mean = x.iter().sum::<f64>() / x.len() as f64;
    let same = |lag: usize| -> f64 {
        x[lag..]
            .iter()
            .zip(x)
            .map(|(a, b)| (a - mean) * (b - mean))
            .sum::<f64>()
            / (x.len() - lag) as f64
    };
    let ac: Vec<f64> = (0..far).map(same).collect();
    // The best near a multiple: a pace is rarely a whole number of hops.
    let near = |lag: usize, by: usize| -> f64 {
        (lag.saturating_sub(by)..=lag + by)
            .filter_map(|l| ac.get(l))
            .fold(0.0, |m: f64, v| m.max(*v))
    };
    let again =
        |lag: usize| (2.0 * ac[lag] + 0.5 * near(lag * 2, 1) + 0.25 * near(lag * 4, 2)) / 2.75;
    let score = |lag: usize| -> f64 {
        let usual = (lag as f64 / (0.5 * PER_SEC)).log2();
        again(lag) * (-0.5 * usual * usual).exp()
    };
    let best = (SHORTEST..=LONGEST).max_by(|a, b| score(*a).total_cmp(&score(*b)))?;
    if ac[best] <= 0.0 || again(best) < STEADY * ac[0] {
        return None;
    }
    // Finer than a hop, from a multiple far out.
    let mut fine = best as f64;
    for times in [2.0, 4.0] {
        let about = (fine * times).round() as usize;
        let peak = (about.saturating_sub(2)..=about + 2)
            .filter(|l| *l + 1 < ac.len())
            .max_by(|a, b| ac[*a].total_cmp(&ac[*b]));
        if let Some(l) = peak
            && ac[l] > 0.0
        {
            fine = top(ac[l - 1], ac[l], ac[l + 1], l) / times;
        }
    }
    Some(fine)
}

/// Where the top of a curve through three neighbours lies.
fn top(a: f64, b: f64, c: f64, at: usize) -> f64 {
    let bend = a - 2.0 * b + c;
    let off = if bend < -1e-12 {
        0.5 * (a - c) / bend
    } else {
        0.0
    };
    at as f64 + off.clamp(-0.5, 0.5)
}

/// The row of beats, in hops.
fn row(x: &[f64], pace: f64) -> Vec<usize> {
    let (near, far) = ((pace / 2.0).round() as usize, (pace * 2.0).round() as usize);
    let cost: Vec<f64> = (0..=far)
        .map(|d| -TIGHT * ((d.max(1) as f64 / pace).ln()).powi(2))
        .collect();
    let mut best = vec![0.0; x.len()];
    let mut from: Vec<Option<usize>> = vec![None; x.len()];
    for i in 0..x.len() {
        let mut won = (0.0, None);
        for d in near.max(1)..=far.min(i) {
            let s = best[i - d] + cost[d];
            if s > won.0 {
                won = (s, Some(i - d));
            }
        }
        best[i] = x[i] + won.0;
        from[i] = won.1;
    }
    let last = x.len().saturating_sub(pace.round() as usize);
    let mut at = (last..x.len()).max_by(|a, b| best[*a].total_cmp(&best[*b]));
    let mut out = vec![];
    while let Some(i) = at {
        out.push(i);
        at = from[i];
    }
    out.reverse();
    out
}

fn beats(raw: impl Read) -> std::io::Result<Beats> {
    let on = onsets(raw)?;
    let x = over_usual(&on);
    let Some(pace) = pace(&x) else {
        return Ok(Beats::default());
    };
    let mut row = row(&x, pace);
    // Before the music starts and after it ends the row only counts on.
    let clear = |i: &usize| x[*i] > 0.5;
    let first = row.iter().position(clear).unwrap_or(row.len());
    let last = row.iter().rposition(clear).map_or(0, |i| i + 1);
    row = row[first.min(last)..last].to_vec();
    if (row.len() as f64 - 1.0) * pace < ENOUGH * PER_SEC {
        return Ok(Beats::default());
    }
    let middle = |i: usize| -> f64 {
        let at = if i > 0 && i + 1 < on.len() && on[i] >= on[i - 1] && on[i] >= on[i + 1] {
            top(on[i - 1], on[i], on[i + 1], i)
        } else {
            i as f64
        };
        // A sound that starts is heard to rise most while its start is a quarter of the window past the middle.
        ((at + 1.0) * HOP as f64 - WINDOW as f64 / 2.0 + LATE) / RATE as f64
    };
    let secs: Vec<f64> = row
        .iter()
        .map(|i| (middle(*i).max(0.0) * 1000.0).round() / 1000.0)
        .collect();
    // The slope of the line through them: one beat a hair off does not change the pace.
    let n = secs.len() as f64;
    let (mid, at) = ((n - 1.0) / 2.0, secs.iter().sum::<f64>() / n);
    let rise: f64 = (secs.iter().enumerate())
        .map(|(i, s)| (i as f64 - mid) * (s - at))
        .sum();
    let bpm = 60.0 / (rise * 12.0 / (n * (n * n - 1.0)));
    Ok(Beats {
        bpm: (bpm * 10.0).round() / 10.0,
        beats: secs,
    })
}

/// Samples from the middle of the window to the start of the sound that makes it rise most.
const LATE: f64 = 230.0;

/// Finds the beats of the first sound stream of `src`; `work` is a folder to decode into.
pub async fn find_beats(src: &Path, work: &Path) -> Result<Beats> {
    let dir = TempDir::new_in(work, "beats").await?;
    let raw = dir.path().join("mono.raw");
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error", "-i"]
        .map(OsString::from)
        .into();
    args.push(src.as_os_str().to_owned());
    args.extend(["-map", "0:a:0", "-vn", "-af", KEEP_PLACE, "-ac", "1", "-ar"].map(OsString::from));
    args.push(RATE.to_string().into());
    args.extend(["-f", "s16le"].map(OsString::from));
    args.push(raw.as_os_str().to_owned());
    run(&ffmpeg_path()?, &args, RunOpts::default()).await?;
    let read = raw.clone();
    let made =
        tokio::task::spawn_blocking(move || beats(BufReader::new(std::fs::File::open(read)?)))
            .await
            .map_err(std::io::Error::other)??;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn raw(x: &[f64]) -> Vec<u8> {
        x.iter()
            .flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
            .collect()
    }

    /// Drums at `bpm` from `from` seconds on: a kick on 1 and 3, a snare on 2 and 4, a quiet hat on every eighth, over
    /// a chord that changes every bar and a little noise. Returns the sound and where its beats are.
    fn song(bpm: f64, from: f64, sec: f64) -> (Vec<f64>, Vec<f64>) {
        let mut rng = fastrand::Rng::with_seed(7);
        let n = (sec * RATE as f64) as usize;
        let beat = 60.0 / bpm;
        let mut x: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let bar = ((t - from) / beat / 4.0).floor();
                let root = [220.0, 174.6, 261.6, 196.0][bar.rem_euclid(4.0) as usize];
                let chord = if t < from {
                    0.0
                } else {
                    (t * root * TAU).sin() + (t * root * 1.5 * TAU).sin()
                };
                0.06 * chord + 0.004 * (rng.f64() - 0.5)
            })
            .collect();
        let mut truth = vec![];
        for k in 0.. {
            let at = from + k as f64 * beat / 2.0;
            if at >= sec - 0.3 {
                break;
            }
            let i0 = (at * RATE as f64).round() as usize;
            for j in 0..(RATE / 5).min(n - i0) {
                let t = j as f64 / RATE as f64;
                let noise = rng.f64() * 2.0 - 1.0;
                x[i0 + j] += match k % 4 {
                    0 => {
                        0.6 * (-t * 25.0).exp()
                            * ((55.0 * t + 1.5 * (1.0 - (-t * 40.0).exp())) * TAU).sin()
                    }
                    2 => 0.35 * (-t * 30.0).exp() * noise,
                    _ => 0.0,
                } + 0.06 * (-t * 90.0).exp() * noise;
            }
            if k % 2 == 0 {
                truth.push(at);
            }
        }
        (x, truth)
    }

    #[test]
    fn finds_the_beats_of_a_song_to_a_frame() {
        // Twice as slow is the same beat, counted the way people do.
        for (bpm, from) in [
            (128.0, 0.37),
            (90.0, 1.2),
            (74.0, 0.0),
            (117.3, 0.8),
            (172.0, 0.1),
        ] {
            let (x, mut truth) = song(bpm, from, 24.0);
            let bpm = if bpm > 160.0 { bpm / 2.0 } else { bpm };
            let b = beats(raw(&x).as_slice()).unwrap();
            assert!((b.bpm - bpm).abs() < 0.2, "{bpm}: {}", b.bpm);
            if bpm == 86.0 {
                truth = truth.into_iter().skip(1).step_by(2).collect();
            }
            let near = |t: &f64| {
                b.beats
                    .iter()
                    .map(|v| v - t)
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                    .unwrap()
            };
            let off: Vec<f64> = truth.iter().map(near).collect();
            let good = off.iter().filter(|o| o.abs() <= 0.015).count();
            assert!(good as f64 > truth.len() as f64 * 0.95, "{bpm}: {off:.3?}");
            assert!(
                b.beats.len() <= truth.len() + 1,
                "{bpm}: {} beats",
                b.beats.len()
            );
        }
    }

    #[test]
    fn a_sound_without_a_beat_has_none() {
        let mut rng = fastrand::Rng::with_seed(5);
        let noise: Vec<f64> = (0..RATE * 20).map(|_| 0.2 * (rng.f64() - 0.5)).collect();
        assert_eq!(beats(raw(&noise).as_slice()).unwrap(), Beats::default());
        // Words of uneven length at uneven times.
        let (mut words, mut at) = (vec![0.0; RATE * 20], 0.2);
        while at < 19.0 {
            let len = 0.12 + 0.5 * rng.f64();
            for j in 0..(len * RATE as f64) as usize {
                let t = j as f64 / RATE as f64;
                let i = (at * RATE as f64) as usize + j;
                if let Some(s) = words.get_mut(i) {
                    *s = 0.3 * (t / len * TAU / 2.0).sin() * (t * 180.0 * TAU).sin();
                }
            }
            at += len + 0.05 + 0.6 * rng.f64();
        }
        assert_eq!(beats(raw(&words).as_slice()).unwrap(), Beats::default());
        assert_eq!(beats([].as_slice()).unwrap(), Beats::default());
        assert_eq!(
            beats(vec![0u8; 960_000].as_slice()).unwrap(),
            Beats::default()
        );
    }
}
