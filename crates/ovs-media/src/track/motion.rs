//! A shift, a turn and a change of size, as one value.

/// Where a picture's content goes: a point `p` (from the picture's middle, x right and y down, lengths in shares of
/// the picture's width) goes to `size · R(turn) · p + (x, y)`. `turn` is in radians, clockwise as seen.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Motion {
    pub x: f64,
    pub y: f64,
    pub turn: f64,
    pub size: f64,
}

impl Motion {
    pub const STILL: Motion = Motion {
        x: 0.0,
        y: 0.0,
        turn: 0.0,
        size: 1.0,
    };

    pub fn apply(&self, (px, py): (f64, f64)) -> (f64, f64) {
        let (s, c) = self.turn.sin_cos();
        (
            self.size * (c * px - s * py) + self.x,
            self.size * (s * px + c * py) + self.y,
        )
    }

    /// This, then `next`.
    pub fn then(&self, next: &Motion) -> Motion {
        let (x, y) = next.apply((self.x, self.y));
        Motion {
            x,
            y,
            turn: self.turn + next.turn,
            size: self.size * next.size,
        }
    }

    /// What takes the content back.
    pub fn inverse(&self) -> Motion {
        let back = Motion {
            x: 0.0,
            y: 0.0,
            turn: -self.turn,
            size: 1.0 / self.size,
        };
        let (x, y) = back.apply((self.x, self.y));
        Motion {
            x: -x,
            y: -y,
            ..back
        }
    }

    /// The part `k` (0..1) of this motion.
    pub fn part(&self, k: f64) -> Motion {
        Motion {
            x: self.x * k,
            y: self.y * k,
            turn: self.turn * k,
            size: self.size.powf(k),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) {
        assert!(
            (a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn a_motion_then_another_is_both_and_its_inverse_takes_it_back() {
        let a = Motion {
            x: 0.1,
            y: -0.05,
            turn: 0.3,
            size: 1.2,
        };
        let b = Motion {
            x: -0.02,
            y: 0.2,
            turn: -0.7,
            size: 0.8,
        };
        let p = (0.31, -0.12);
        close(a.then(&b).apply(p), b.apply(a.apply(p)));
        close(a.inverse().apply(a.apply(p)), p);
        close(a.then(&a.inverse()).apply(p), p);
        close(a.part(1.0).apply(p), a.apply(p));
        close(a.part(0.0).apply(p), p);
    }
}
