//! The built-in transform presets (shake, zoom punch, push-in, flash): the one place that turns a preset's settings
//! into its key channels. The studio asks the core for them (`POST /api/presets/channels`); the agent's effect tools
//! call this directly. Spec: `docs/superpowers/specs/2026-12-17-effects-keyframes-speed-design.md` (ovs-dev).
//!
//! Keys are strictly increasing in every channel. A key's frame is in the clip's own key time (`at` is the first
//! frame the preset acts on).
use crate::keys::{Ease, Key};
use crate::schema::{Channels, PresetKind, PresetSettings};

const DEFAULT_SPEED: f64 = 12.0;
const DEFAULT_SEED: i64 = 1;

fn name(kind: PresetKind) -> &'static str {
    match kind {
        PresetKind::Shake => "shake",
        PresetKind::ZoomPunch => "zoomPunch",
        PresetKind::PushIn => "pushIn",
        PresetKind::Flash => "flash",
    }
}

/// `round(seconds * fps)`, at least 1 frame.
fn frames_of(seconds: f64, fps: f64) -> i64 {
    ((seconds * fps).round() as i64).max(1)
}

/// The settings a preset starts with when it is added at frame `at`.
pub fn default_settings(kind: PresetKind, at: i64, fps: f64) -> PresetSettings {
    let (secs, strength) = match kind {
        PresetKind::Shake => (0.5, 20.0),
        PresetKind::ZoomPunch => (0.4, 0.2),
        PresetKind::PushIn => (2.0, 0.15),
        PresetKind::Flash => (0.3, 1.0),
    };
    PresetSettings {
        at,
        length: frames_of(secs, fps),
        strength,
        speed: (kind == PresetKind::Shake).then_some(DEFAULT_SPEED),
        seed: (kind == PresetKind::Shake).then_some(DEFAULT_SEED),
        color: (kind == PresetKind::Flash).then(|| "#ffffff".to_string()),
    }
}

/// mulberry32 (the same generator as `packages/scene/src/html-runtime.ts`), in u32 wrapping arithmetic.
struct Mulberry32(u32);

impl Mulberry32 {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

fn key(f: i64, v: f64, ease: Option<Ease>) -> Key {
    Key {
        f,
        v,
        ease,
        ..Key::default()
    }
}

fn refuse(kind: PresetKind, what: &str) -> String {
    format!("{}: {what}.", name(kind))
}

fn in_range(
    kind: PresetKind,
    label: &str,
    v: f64,
    lo: f64,
    hi: f64,
    unit: &str,
) -> Result<(), String> {
    if v.is_finite() && v >= lo && v <= hi {
        Ok(())
    } else {
        Err(refuse(
            kind,
            &format!("{label} must be between {lo} and {hi}{unit}, not {v}"),
        ))
    }
}

/// The key channels a preset writes for `s` at `fps`. The error is a sentence for the user or the agent.
///
/// Shake draws from `mulberry32(seed)` in key order, x then y per key (so key 1's x, key 1's y, key 2's x, ...);
/// the first and last key rest at 0 and draw nothing. A test pins the first draws; changing the order changes
/// every saved shake.
pub fn preset_channels(kind: PresetKind, s: &PresetSettings, fps: f64) -> Result<Channels, String> {
    if !(fps.is_finite() && fps > 0.0) {
        return Err(refuse(kind, "fps must be greater than 0"));
    }
    if s.length < 1 {
        return Err(refuse(kind, "length must be at least 1 frame"));
    }
    if let Some(c) = &s.color {
        let ok =
            c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit());
        if !ok {
            return Err(refuse(kind, "color must look like #rrggbb"));
        }
    }
    let max_len = (4.0 * 3600.0 * fps).round() as i64;
    if s.length > max_len {
        return Err(refuse(
            kind,
            &format!(
                "length must be at most 4 hours ({max_len} frames at {fps} fps), not {} frames",
                s.length
            ),
        ));
    }
    let too_far = || refuse(kind, "at is too far from frame 0");
    let (at, len, strength) = (s.at, s.length, s.strength);
    let end = at.checked_add(len).ok_or_else(too_far)?;
    at.checked_sub(1).ok_or_else(too_far)?;
    let mut out = Channels::default();
    match kind {
        PresetKind::Shake => {
            in_range(kind, "strength", strength, 1.0, 200.0, " px")?;
            let speed = s.speed.unwrap_or(DEFAULT_SPEED);
            in_range(kind, "speed", speed, 1.0, 30.0, " per second")?;
            let step = ((fps / speed).round() as i64).max(1);
            let mut frames = Vec::new();
            let mut f = at;
            while f < end {
                frames.push(f);
                f += step;
            }
            frames.push(end);
            let mut rng = Mulberry32(s.seed.unwrap_or(DEFAULT_SEED) as u32);
            let last = frames.len() - 1;
            let (mut xs, mut ys) = (Vec::new(), Vec::new());
            for (i, f) in frames.into_iter().enumerate() {
                let (vx, vy) = if i == 0 || i == last {
                    (0.0, 0.0)
                } else {
                    let vx = (rng.next() * 2.0 - 1.0) * strength;
                    let vy = (rng.next() * 2.0 - 1.0) * strength;
                    (vx, vy)
                };
                xs.push(key(f, vx, Some(Ease::InOut)));
                ys.push(key(f, vy, Some(Ease::InOut)));
            }
            out.x = Some(xs);
            out.y = Some(ys);
        }
        PresetKind::ZoomPunch => {
            in_range(kind, "strength", strength, 0.01, 2.0, "")?;
            // The peak is a quarter in, but never on or past the last frame; a 1-frame preset is one key.
            let peak = (at + ((len as f64 / 4.0).round() as i64).max(1)).min(end - 1);
            out.scale = Some(if len == 1 {
                vec![key(at, 1.0, None)]
            } else {
                vec![
                    key(at, 1.0, None),
                    key(peak, 1.0 + strength, Some(Ease::Out)),
                    key(end, 1.0, None),
                ]
            });
        }
        PresetKind::PushIn => {
            in_range(kind, "strength", strength, -0.9, 2.0, "")?;
            out.scale = Some(vec![
                key(at, 1.0, Some(Ease::InOut)),
                key(end, 1.0 + strength, None),
            ]);
        }
        PresetKind::Flash => {
            in_range(kind, "strength", strength, 0.0, 1.0, "")?;
            out.wash = Some(vec![
                key(at - 1, 0.0, Some(Ease::Hold)),
                key(at, strength, Some(Ease::Out)),
                key(end, 0.0, None),
            ]);
        }
    }
    Ok(out)
}
