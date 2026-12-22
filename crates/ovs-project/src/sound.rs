//! How loud and where in the stereo picture a sound is: the strips it passes on its way out (its track, its sequence's
//! master, and the track and master of every sequence it is nested in). TS `sound.ts`, rule for rule.
use serde::{Deserialize, Serialize};

use crate::schema::num;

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
