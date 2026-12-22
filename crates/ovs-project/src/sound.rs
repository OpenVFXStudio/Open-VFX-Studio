//! How loud and where in the stereo picture a sound is: the strips it passes on its way out (its track, its sequence's
//! master, and the track and master of every sequence it is nested in). TS `sound.ts`, rule for rule.
use serde::{Deserialize, Serialize};

use crate::schema::{num, present};

/// A fader: decibels, least and most.
pub const FADER_DB: (f64, f64) = (-60.0, 12.0);

/// One strip a sound passes: only what it changes is written, and a strip that changes nothing is left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixStep {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "num::ser_opt"
    )]
    pub volume_db: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "num::ser_opt"
    )]
    pub pan: Option<f64>,
}

impl MixStep {
    /// The strip of a track or a master, or `None` when it changes nothing.
    pub fn new(volume_db: Option<f64>, pan: Option<f64>) -> Option<MixStep> {
        let some = |v: Option<f64>| v.filter(|v| *v != 0.0);
        let step = MixStep {
            volume_db: some(volume_db),
            pan: some(pan),
        };
        (step != MixStep::default()).then_some(step)
    }
}

/// A band of a clip's tone: decibels, least and most.
pub const BAND_DB: (f64, f64) = (-12.0, 12.0);

/// A clip's own sound settings (`ClipItem::sound`): where it is in the stereo picture, three bands in decibels, how much
/// of each voice tool (0..1), and how much of it is a model's cleaned sound. Each absent (or 0) one leaves the sound as
/// it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipSound {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub pan: Option<f64>,
    #[serde(flatten)]
    pub tone: Tone,
}

/// Everything of a clip's sound settings but its pan, which is a strip ([`MixStep`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tone {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub low: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub mid: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub high: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub even: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub clarity: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub denoise: Option<f64>,
    /// How much of the sound is exchanged for what a model made of it without its noise (0..1).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub clean: Option<f64>,
    /// That of the main voice alone (absent: of everyone who speaks).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub one_voice: Option<bool>,
}

impl Tone {
    fn each(self, f: impl Fn(f64) -> Option<f64>) -> Tone {
        let g = |v: Option<f64>| v.and_then(&f);
        Tone {
            low: g(self.low),
            mid: g(self.mid),
            high: g(self.high),
            even: g(self.even),
            clarity: g(self.clarity),
            denoise: g(self.denoise),
            clean: g(self.clean),
            // Whose voice to keep says nothing without an amount.
            one_voice: self.one_voice.filter(|v| *v && g(self.clean).is_some()),
        }
    }

    /// The settings that change something, or `None` when none does.
    pub fn set(self) -> Option<Tone> {
        let t = self.each(|v| (v != 0.0).then_some(v));
        (t != Tone::default()).then_some(t)
    }

    /// The settings that change something without the noise tools ("before", one press in the Sound tab).
    pub fn without_noise(self) -> Option<Tone> {
        Tone {
            denoise: None,
            clean: None,
            ..self
        }
        .set()
    }
}

impl ClipSound {
    /// Every setting with its name and its range.
    pub(crate) fn fields(&self) -> [(&'static str, Option<f64>, (f64, f64)); 8] {
        let t = &self.tone;
        [
            ("pan", self.pan, (-1.0, 1.0)),
            ("low", t.low, BAND_DB),
            ("mid", t.mid, BAND_DB),
            ("high", t.high, BAND_DB),
            ("even", t.even, (0.0, 1.0)),
            ("clarity", t.clarity, (0.0, 1.0)),
            ("denoise", t.denoise, (0.0, 1.0)),
            ("clean", t.clean, (0.0, 1.0)),
        ]
    }
}

/// Ducking: a track (music) that steps back while others speak: by how many decibels, how many seconds it takes to go
/// down and to come back, and for which tracks (absent: every other track with sound that does not step back itself).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Duck {
    #[serde(serialize_with = "num::ser")]
    pub by: f64,
    #[serde(serialize_with = "num::ser")]
    pub fade: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub under: Option<Vec<String>>,
}

pub const DUCK_BY: (f64, f64) = (1.0, 40.0);
pub const DUCK_FADE: (f64, f64) = (0.05, 3.0);

/// A ducked track a sound passes: frame `f` of the root timeline is frame `f - shift` of that track's sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuckRef {
    pub sequence: String,
    pub track: String,
    pub shift: i64,
}

/// What a ducked track does along its sequence: (frame, decibels) points, 0 outside them (ovs-render `duck.rs`).
pub type DuckPoints = Vec<(f64, f64)>;

/// How many decibels a line of points adds at `frame` (0 or less).
pub fn duck_db(points: &[(f64, f64)], frame: f64) -> f64 {
    let i = points.partition_point(|p| p.0 <= frame);
    match (i.checked_sub(1).map(|i| points[i]), points.get(i)) {
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (frame - a.0) / (b.0 - a.0),
        _ => 0.0,
    }
}

/// The loudness an export can be made to (LUFS), and the one it is at first (YouTube's).
pub const LOUDNESS: (f64, f64) = (-36.0, -9.0);
pub const LOUDNESS_FIRST: f64 = -14.0;

/// Stereo in, stereo out: `left = m[0]*L + m[1]*R`, `right = m[2]*L + m[3]*R`.
pub type Matrix = [f64; 4];

/// The balance at `pan` (-1 left, 0 as recorded, 1 right): the side it moves away from is folded into the other at
/// equal power, the other keeps all it had. The rule of the Web Audio StereoPannerNode for stereo.
pub fn pan_matrix(pan: f64) -> Matrix {
    if pan == 0.0 {
        return [1.0, 0.0, 0.0, 1.0];
    }
    if pan < 0.0 {
        let a = (pan + 1.0) * std::f64::consts::FRAC_PI_2;
        return [1.0, a.cos(), 0.0, a.sin()];
    }
    let a = pan * std::f64::consts::FRAC_PI_2;
    [a.cos(), 0.0, a.sin(), 1.0]
}

/// What all the strips do together, from the first a sound passes to the last.
pub fn mix_matrix(steps: &[MixStep]) -> Matrix {
    steps
        .iter()
        .fold([1.0, 0.0, 0.0, 1.0], |[a, b, c, d], step| {
            let g = 10f64.powf(step.volume_db.unwrap_or(0.0) / 20.0);
            let [p, q, r, t] = pan_matrix(step.pan.unwrap_or(0.0));
            [
                g * (p * a + q * c),
                g * (p * b + q * d),
                g * (r * a + t * c),
                g * (r * b + t * d),
            ]
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Matrix, b: Matrix) {
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 1e-9, "{a:?} {b:?}");
        }
    }

    #[test]
    fn strips_work_out_to_one_matrix() {
        let step = |db: f64, pan: f64| MixStep::new(Some(db), Some(pan)).unwrap();
        near(pan_matrix(-1.0), [1.0, 1.0, 0.0, 0.0]);
        near(pan_matrix(1.0), [0.0, 0.0, 1.0, 1.0]);
        near(
            mix_matrix(&[step(-20.0, 0.0), step(20.0, 0.0)]),
            [1.0, 0.0, 0.0, 1.0],
        );
        near(
            mix_matrix(&[step(0.0, 1.0), step(0.0, -1.0)]),
            [1.0, 1.0, 0.0, 0.0],
        );
        assert_eq!(MixStep::new(Some(0.0), None), None);
    }
}
