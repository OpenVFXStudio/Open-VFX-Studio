//! The time map of a clip with speed: from a timeline frame of the clip to the source time it shows.
//!
//! A contract in both languages: this repeats `packages/project/src/timemap.ts` operation for operation (same doubles,
//! same order, no `pow`, `sin` or `exp`; a ramp is a per-frame sum, never an integral), and both are pinned by
//! `conformance/keys/timemap.json`. See "Clip speed" in the stage 2 spec and plan, in Open-VFX-Studio-dev
//! (2026-12-17-effects-keyframes-speed-design, 2026-12-17-clip-speed).
use serde::{Deserialize, Serialize};

use crate::keys::{Ease, Key, Keyed};
use crate::schema::{ClipItem, num};

pub const SPEED_MIN: f64 = 0.1;
pub const SPEED_MAX: f64 = 16.0;

/// The largest frame number (either sign) a speed key, `speedFrom` or `speedCut` may hold: beyond it a double loses
/// whole frames, and sums of frames could overflow. The TS `FRAME_LIMIT`.
pub const FRAME_LIMIT: i64 = 1 << 53;

/// The longest ramp (first key to last) the table is built for: four hours at 240 fps.
pub const MAX_RAMP_SPAN: i64 = 4 * 3600 * 240;
/// The longest clip with speed (its `duration`): four hours at 240 fps too, so a hand-made file cannot make the render
/// plan or the speed sound for a length nobody can play. TS `DURATION_MAX`.
pub const DURATION_MAX: i64 = MAX_RAMP_SPAN;

/// `speed` is in speed frames; `from` is the source frame where speed frame 0 starts (reverse: the exclusive end of the
/// range); `cut` is the speed frames before the clip's first frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedMap {
    pub speed: Keyed,
    #[serde(deserialize_with = "num::de_int")]
    pub from: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub cut: i64,
}

/// A plain speed below 0, or keys whose first value is below 0 (a ramp never crosses 0).
pub fn is_reverse(speed: &Keyed) -> bool {
    match speed {
        Keyed::Num(v) => *v < 0.0,
        Keyed::Keys { keys } => keys.first().is_some_and(|k| k.v < 0.0),
    }
}

/// The speed's size at speed frame `i`. Between keys within range only a `bezier` curve can leave it (or cross 0): it
/// is held to the range there. The TS `rate`.
fn rate(speed: &Keyed, i: f64) -> f64 {
    let v = speed.at(i);
    match speed {
        Keyed::Keys { keys } if keys.iter().any(|k| k.ease == Some(Ease::Bezier)) => {
            let size = if is_reverse(speed) { -v } else { v };
            size.clamp(SPEED_MIN, SPEED_MAX)
        }
        _ => v.abs(),
    }
}

/// P over a..=b: `P(a) = 0`, `P(i + 1) = P(i) + r(i)`.
#[derive(Clone, Debug)]
struct Table {
    a: i64,
    b: i64,
    p: Vec<f64>,
}

/// A [`SpeedMap`] with its ramp table built once.
#[derive(Clone, Debug)]
pub struct TimeMap {
    map: SpeedMap,
    reverse: bool,
    table: Option<Table>,
}

impl SpeedMap {
    /// Builds the table. Panics when the keys are out of order or a ramp spans more than [`MAX_RAMP_SPAN`] frames.
    /// A test helper (other crates' tests use it too, so it cannot be `cfg(test)`): production code uses
    /// [`SpeedMap::try_prepare`], which a guard test in `tests/timemap.rs` holds every crate's `src` to.
    #[doc(hidden)]
    pub fn prepare(&self) -> TimeMap {
        self.try_prepare().unwrap_or_else(|e| panic!("{e}"))
    }

    /// Builds the table, or says why it cannot (the TypeScript map throws the same sentence).
    pub fn try_prepare(&self) -> Result<TimeMap, String> {
        let table = match &self.speed {
            Keyed::Keys { keys } if !keys.is_empty() => {
                if let Some(w) = keys.windows(2).find(|w| w[1].f <= w[0].f) {
                    return Err(format!(
                        "The keys of a speed ramp must be in order, each on a later frame than the one before, but frame {} comes after frame {}.",
                        w[1].f, w[0].f
                    ));
                }
                let (a, b) = (keys[0].f, keys[keys.len() - 1].f);
                match b.checked_sub(a) {
                    Some(span) if span <= MAX_RAMP_SPAN => {}
                    span => {
                        return Err(format!(
                            "A speed ramp can span at most {MAX_RAMP_SPAN} frames (four hours at 240 fps), but this one spans {}.",
                            span.map_or_else(
                                || (b as i128 - a as i128).to_string(),
                                |s| s.to_string()
                            )
                        ));
                    }
                }
                let n = (b - a + 1) as usize;
                let mut p = vec![0.0; n];
                for j in 0..n - 1 {
                    p[j + 1] = p[j] + rate(&self.speed, (a + j as i64) as f64);
                }
                Some(Table { a, b, p })
            }
            _ => None,
        };
        Ok(TimeMap {
            reverse: is_reverse(&self.speed),
            map: self.clone(),
            table,
        })
    }
}

impl TimeMap {
    pub fn reverse(&self) -> bool {
        self.reverse
    }

    /// D(m): the source frames passed in `m` speed frames from speed frame 0 of the table's origin.
    fn dist0(&self, m: f64) -> f64 {
        let speed = &self.map.speed;
        let Some(t) = &self.table else {
            return match speed {
                Keyed::Num(v) => m * v.abs(),
                Keyed::Keys { .. } => 0.0,
            };
        };
        let (a, b) = (t.a as f64, t.b as f64);
        let whole = |x: f64| -> f64 {
            if x <= a {
                (x - a) * rate(speed, a)
            } else if x >= b {
                t.p[(t.b - t.a) as usize] + (x - b) * rate(speed, b)
            } else {
                t.p[(x - a) as usize]
            }
        };
        if m.fract() == 0.0 {
            return whole(m);
        }
        let fl = m.floor();
        whole(fl) + (m - fl) * rate(speed, fl)
    }

    /// Source frames passed between speed frame 0 and speed frame `m` (fractional and negative allowed).
    pub fn dist(&self, m: f64) -> f64 {
        self.dist0(m) - self.dist0(0.0)
    }

    /// The source key time shown at timeline frame `t` of the clip (fractional allowed).
    pub fn key_time(&self, t: f64) -> f64 {
        let d = self.dist(self.map.cut as f64 + t);
        if self.reverse {
            self.map.from as f64 - d - 1.0
        } else {
            self.map.from as f64 + d
        }
    }

    /// The source frame shown at timeline frame `t`. The guard keeps a sum like ten 0.1s on frame 1.
    pub fn shown_frame(&self, t: f64) -> i64 {
        shown_of(self.reverse, self.key_time(t))
    }

    /// The frame a source-time key at timeline frame `t` is stored on: the key time rounded half up.
    pub fn key_frame_at(&self, t: f64) -> i64 {
        (self.key_time(t) + 0.5).floor() as i64
    }

    /// The smallest length (>= 1) that passes `frames` source frames.
    pub fn length(&self, frames: i64) -> i64 {
        let cut = self.map.cut as f64;
        let base = self.dist(cut);
        let frames = frames as f64;
        let ok = |len: i64| self.dist(cut + len as f64) - base >= frames - 1e-9;
        if ok(1) {
            return 1;
        }
        let mut hi: i64 = 2;
        while !ok(hi) && hi < 1 << 31 {
            hi *= 2;
        }
        let mut lo = hi / 2; // not ok
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if ok(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }

    /// The source range a clip of `len` frames shows: its first and last shown frame, `out` exclusive.
    pub fn shown_range(&self, len: i64) -> (i64, i64) {
        let n = len.max(1);
        let first = self.shown_frame(0.0);
        let last = self.shown_frame((n - 1) as f64);
        // Saturating: a map from unchecked input (the ops engine sets the range before the schema check) may reach
        // past i64; the range is then refused as past the source's end instead of overflowing.
        if self.reverse {
            (last, first.saturating_add(1))
        } else {
            (first, last.saturating_add(1))
        }
    }

    /// The timeline frame (from the clip's start) of a source-time key stored on source frame `f`: the first frame
    /// whose rounded key time reaches it (forward `>= f`, reverse `<= f`), or `None` when `f` is outside what the
    /// clip shows.
    pub fn timeline_of_key(&self, len: i64, f: i64) -> Option<i64> {
        if len < 1 {
            return None;
        }
        let k0 = self.key_frame_at(0.0);
        let k1 = self.key_frame_at((len - 1) as f64);
        let outside = if self.reverse {
            f > k0 || f < k1
        } else {
            f < k0 || f > k1
        };
        if outside {
            return None;
        }
        let reaches = |t: i64| {
            let k = self.key_frame_at(t as f64);
            if self.reverse { k <= f } else { k >= f }
        };
        let (mut lo, mut hi) = (0, len - 1); // reaches(hi) is true
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if reaches(mid) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        Some(lo)
    }
}

fn shown_of(reverse: bool, kt: f64) -> i64 {
    if reverse {
        (kt - 1e-9).ceil() as i64
    } else {
        (kt + 1e-9).floor() as i64
    }
}

/// The message for a speed whose size is outside [`SPEED_MIN`]..[`SPEED_MAX`].
pub fn speed_range_message() -> String {
    format!("speed must be {SPEED_MIN} to {SPEED_MAX} in size (negative plays backwards)")
}

/// Why a speed cannot be used, as (path under the clip's `speed`, message): a size outside
/// [`SPEED_MIN`]..[`SPEED_MAX`], a key frame beyond [`FRAME_LIMIT`], a ramp across 0, a ramp longer than
/// [`MAX_RAMP_SPAN`] (so a checked clip's map always prepares). Never overflows, whatever the frames. [`Keyed::check`] (keys non-empty, frames strictly increasing) is not repeated. The TS `speedIssues`.
pub fn speed_issues(speed: &Keyed) -> Vec<(String, String)> {
    let ok = |v: f64| v.abs() >= SPEED_MIN && v.abs() <= SPEED_MAX;
    let mut out = Vec::new();
    let keys = match speed {
        Keyed::Num(v) => {
            if !ok(*v) {
                out.push((String::new(), speed_range_message()));
            }
            return out;
        }
        Keyed::Keys { keys } => keys,
    };
    for (i, k) in keys.iter().enumerate() {
        if k.f < -FRAME_LIMIT {
            out.push((
                format!("keys.{i}.f"),
                format!("Number must be greater than or equal to {}", -FRAME_LIMIT),
            ));
        }
        if k.f > FRAME_LIMIT {
            out.push((
                format!("keys.{i}.f"),
                format!("Number must be less than or equal to {FRAME_LIMIT}"),
            ));
        }
        if !ok(k.v) {
            out.push((format!("keys.{i}.v"), speed_range_message()));
        }
    }
    if keys.iter().any(|k| k.v > 0.0) && keys.iter().any(|k| k.v < 0.0) {
        out.push(("keys".into(), "a speed ramp cannot cross 0".into()));
    }
    if let (Some(first), Some(last)) = (keys.first(), keys.last())
        && last
            .f
            .checked_sub(first.f)
            .is_none_or(|span| span > MAX_RAMP_SPAN)
    {
        out.push((
            "keys".into(),
            format!("a speed ramp can span at most {MAX_RAMP_SPAN} frames (four hours at 240 fps)"),
        ));
    }
    out
}

impl ClipItem {
    /// The clip's time map (`speed_cut` absent = 0), or `None` for a clip without speed. TS `clipSpeedMap`.
    pub fn speed_map(&self) -> Option<SpeedMap> {
        match (&self.speed, self.speed_from) {
            (Some(speed), Some(from)) => Some(SpeedMap {
                speed: speed.clone(),
                from,
                cut: self.speed_cut.unwrap_or(0),
            }),
            _ => None,
        }
    }

    /// The source frame the clip shows `t` frames after its start: `in + t`, or through its time map when it has
    /// speed. Picking, masks, finding and guide references read the source here. A map the schema refuses (input
    /// never checked) gives `in + t` instead of a panic.
    pub fn shown_frame_at(&self, t: i64) -> i64 {
        match self.speed_map().and_then(|m| m.try_prepare().ok()) {
            Some(tm) => tm.shown_frame(t as f64),
            None => self.r#in + t,
        }
    }

    /// The clip with `in`/`out` set to the source range its map shows; a clip without speed (or with a map the
    /// schema refuses) comes back unchanged. TS `withShownRange`.
    pub fn with_shown_range(mut self) -> ClipItem {
        if let Some(tm) = self.speed_map().and_then(|m| m.try_prepare().ok()) {
            (self.r#in, self.out) = tm.shown_range(self.len());
        }
        self
    }

    /// [`ClipItem::try_with_speed`] for a speed that passed the schema check; panics otherwise. A test helper, like
    /// [`SpeedMap::prepare`]: production code uses `try_with_speed` (held to it by a guard test in `tests/timemap.rs`).
    #[doc(hidden)]
    pub fn with_speed(&self, speed: Keyed, room: Option<i64>) -> ClipItem {
        self.try_with_speed(speed, room)
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// The clip at a new speed (`room`: frames from its start to the next item on its track, `None` for none), or why
    /// the speed cannot be used. Its length becomes what passes its source range (`out - in`) at that speed, cut to
    /// the room; `in`/`out` become the range it shows (a fast speed drops frames it never shows, and they do not come
    /// back). A ramp edited into another ramp in the same direction keeps the map's start (`speed_from`, `speed_cut`),
    /// so editing a ramp key does not move the picture. Anything else (a constant speed before or after, a first speed,
    /// a switch of direction) starts the map again at the range (`speed_from` = `in`, or `out` when reversed), its keys moved by the old `-speed_cut` so they stay on
    /// their timeline frames. A plain 1 removes all of them, `smooth` too. TS `withSpeed`; see "Calls made in this plan" in
    /// Open-VFX-Studio-dev (plans/2026-12-17-clip-speed).
    pub fn try_with_speed(&self, speed: Keyed, room: Option<i64>) -> Result<ClipItem, String> {
        let bad = speed_issues(&speed);
        if !bad.is_empty() {
            return Err(bad
                .into_iter()
                .map(|(_, m)| m)
                .collect::<Vec<_>>()
                .join("; "));
        }
        if matches!(&speed, Keyed::Keys { keys } if keys.is_empty()) {
            return Err("a speed ramp needs at least one key".into());
        }
        let frames = self
            .out
            .checked_sub(self.r#in)
            .ok_or("the clip's source range is too long")?;
        let fit = |len: i64| room.map_or(len, |r| len.min(r)).max(1);
        let mut c = self.clone();
        (c.speed, c.speed_from, c.speed_cut, c.duration) = (None, None, None, None);
        if speed == Keyed::Num(1.0) {
            c.smooth = None;
            c.out = c.r#in + fit(frames);
            return Ok(c);
        }
        let reverse = is_reverse(&speed);
        let map = match self.speed_map() {
            Some(old)
                if old.speed.is_keyed()
                    && speed.is_keyed()
                    && is_reverse(&old.speed) == reverse =>
            {
                SpeedMap {
                    speed,
                    from: old.from,
                    cut: old.cut,
                }
            }
            old => {
                let cut = old.map_or(0, |o| o.cut);
                let speed = match speed {
                    Keyed::Keys { keys } if cut != 0 => Keyed::Keys {
                        keys: keys
                            .into_iter()
                            .map(|k| {
                                let f =
                                    k.f.checked_sub(cut)
                                        .ok_or("a speed key moved past the frame limit")?;
                                Ok(Key { f, ..k })
                            })
                            .collect::<Result<_, String>>()?,
                    },
                    s => s,
                };
                SpeedMap {
                    speed,
                    from: if reverse { self.out } else { self.r#in },
                    cut: 0,
                }
            }
        };
        let tm = map.try_prepare()?;
        let duration = fit(tm.length(frames));
        (c.r#in, c.out) = tm.shown_range(duration);
        c.speed_cut = (map.cut != 0).then_some(map.cut);
        (c.speed, c.speed_from, c.duration) = (Some(map.speed), Some(map.from), Some(duration));
        Ok(c)
    }
}
