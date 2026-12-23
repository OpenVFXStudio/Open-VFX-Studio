//! Plain numbers per frame for a resolved layer: its own keyed values, plus what its preset effects add; and the props
//! its page effects get (stage 3).
//!
//! Pure. This repeats `layerValuesAt` in `packages/project/src/values.ts` operation for operation (same order, same
//! doubles) and both are pinned by `conformance/keys/values.json`. Spec: stage 1 in Open-VFX-Studio-dev
//! (2026-12-17-effects-keyframes-speed-design). Numbers serialise with the JS number writer, so the JSON equals the
//! TypeScript one.
use ovs_project::cuts::ramp_opacity;
use ovs_project::effect_page::page_props_at;
use ovs_project::grade::{GradeValues, grade_at};
use ovs_project::pick::{PickValues, pick_at};
use ovs_project::{
    ClipEffect, ClipItem, Color, Key, Keyed, PresetEffect, PresetKind, Transform, clip_key_frame,
    keys_at,
};
use serde::Serialize;
use serde_json::{Map, Value};

use super::resolve::{Layer, js_f64};

/// A colour fade over the picture (a flash): `color` is `#rrggbb`, `amount` 0..1 of how much of it shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Wash {
    pub color: String,
    #[serde(serialize_with = "js_f64")]
    pub amount: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameValues {
    #[serde(serialize_with = "js_f64")]
    pub x: f64,
    #[serde(serialize_with = "js_f64")]
    pub y: f64,
    #[serde(serialize_with = "js_f64")]
    pub scale: f64,
    #[serde(serialize_with = "js_f64")]
    pub scale_x: f64,
    #[serde(serialize_with = "js_f64")]
    pub scale_y: f64,
    #[serde(serialize_with = "js_f64")]
    pub rotation: f64,
    #[serde(serialize_with = "js_f64")]
    pub opacity: f64,
    #[serde(serialize_with = "js_f64")]
    pub anchor_x: f64,
    #[serde(serialize_with = "js_f64")]
    pub anchor_y: f64,
    #[serde(serialize_with = "js_f64")]
    pub crop_left: f64,
    #[serde(serialize_with = "js_f64")]
    pub crop_right: f64,
    #[serde(serialize_with = "js_f64")]
    pub crop_top: f64,
    #[serde(serialize_with = "js_f64")]
    pub crop_bottom: f64,
    #[serde(serialize_with = "js_f64")]
    pub exposure: f64,
    #[serde(serialize_with = "js_f64")]
    pub contrast: f64,
    #[serde(serialize_with = "js_f64")]
    pub saturation: f64,
    #[serde(serialize_with = "js_f64")]
    pub temperature: f64,
    #[serde(serialize_with = "js_f64")]
    pub vibrance: f64,
    #[serde(serialize_with = "js_f64")]
    pub volume_db: f64,
    pub washes: Vec<Wash>,
    /// The wheels, curves and LUT of its colour block; absent when it uses none of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade: Option<GradeValues>,
    /// The one colour its colour block is kept to; absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick: Option<PickValues>,
}

/// What a layer with none of this resolves to at every frame.
pub const NEUTRAL: FrameValues = FrameValues {
    x: 0.0,
    y: 0.0,
    scale: 1.0,
    scale_x: 1.0,
    scale_y: 1.0,
    rotation: 0.0,
    opacity: 1.0,
    anchor_x: 0.0,
    anchor_y: 0.0,
    crop_left: 0.0,
    crop_right: 0.0,
    crop_top: 0.0,
    crop_bottom: 0.0,
    exposure: 0.0,
    contrast: 0.0,
    saturation: 0.0,
    temperature: 0.0,
    vibrance: 0.0,
    volume_db: 0.0,
    washes: Vec::new(),
    grade: None,
    pick: None,
};

/// The layer's values at timeline `frame` (may be fractional, for audio): keys are read at
/// `key_from + (frame - start)`, or for a layer with speed at the key time its map gives there
/// (`key_time(frame - start)`, its table built once per layer).
pub fn values_at(layer: &Layer, frame: f64) -> FrameValues {
    let k = layer_key_time(layer, frame);
    let mut out = values_of(
        &layer.transform,
        layer.color.as_ref(),
        &layer.volume_db,
        &layer.effects,
        k,
    );
    // A fade, and a zoom transition about the middle of the frame (scaling itself goes about the anchor).
    if !layer.ramps.is_empty() {
        out.opacity *= ramp_opacity(&layer.ramps, frame);
    }
    if let Some(cut) = &layer.cut {
        let k = cut.scale(frame);
        if k != 1.0 {
            out.x = out.x * k + out.anchor_x * (k - 1.0);
            out.y = out.y * k + out.anchor_y * (k - 1.0);
            out.scale *= k;
        }
    }
    out
}

/// The key time the layer reads its keys at on timeline `frame`: `key_from + (frame - start)`, or for a layer with
/// speed the key time its map gives there. TS `layerKeyTime`.
pub(crate) fn layer_key_time(layer: &Layer, frame: f64) -> f64 {
    let t = frame - layer.start as f64;
    match layer.time_map() {
        Some(tm) => tm.key_time(t),
        None => layer.key_from.unwrap_or(0) as f64 + t,
    }
}

/// The props of each of the layer's page effects at timeline `frame`, in order (empty when it has none), read at the
/// key time [`values_at`] reads its keys at. TS `layerPagePropsAt`.
pub fn page_props_at_layer(layer: &Layer, frame: f64) -> Vec<Map<String, Value>> {
    if layer.pages.is_empty() {
        return Vec::new();
    }
    let k = layer_key_time(layer, frame);
    let mut props: Vec<_> = layer.pages.iter().map(|e| page_props_at(e, k)).collect();
    // The last page is the transition's own.
    if let (Some(cut), Some(last)) = (layer.cut.as_ref().filter(|c| c.is_page()), props.last_mut())
    {
        last.extend(cut.page_props(frame).map(|(name, v)| (name.to_string(), v)));
    }
    props
}

/// A clip's values at `frame` of the sequence it is in, as its layer carries them: keys read at its own key time
/// (`clip_key_frame`, or through its time map when it has speed), the preset effects that are on. The studio's
/// `clipValuesAt` (`packages/project/src/values.ts`); the core's picking geometry places the clip with it, so a click
/// lands where the preview and the render draw.
pub fn clip_values_at(clip: &ClipItem, frame: f64) -> FrameValues {
    let k = clip_key_time(clip, frame);
    let on = clip
        .effects
        .iter()
        .flatten()
        .filter_map(ClipEffect::as_preset)
        .filter(|e| e.on);
    values_of(&clip.transform, clip.color.as_ref(), &clip.volume_db, on, k)
}

/// The key time a clip reads its keys at on `frame` of the sequence it is in.
pub fn clip_key_time(clip: &ClipItem, frame: f64) -> f64 {
    let t = frame - clip.start as f64;
    // A map the schema refuses (input never checked) is read as no speed rather than panic.
    match clip.speed_map().and_then(|m| m.try_prepare().ok()) {
        Some(tm) => tm.key_time(t),
        None => clip_key_frame(clip, 0) as f64 + t,
    }
}

/// The values at key time `k`.
fn values_of<'a>(
    t: &Transform,
    c: Option<&Color>,
    volume_db: &Keyed,
    effects: impl IntoIterator<Item = &'a PresetEffect>,
    k: f64,
) -> FrameValues {
    let at = |v: Option<&Keyed>, d: f64| v.map_or(d, |v| v.at(k));
    let mut out = FrameValues {
        x: t.x.at(k),
        y: t.y.at(k),
        scale: t.scale.at(k),
        scale_x: at(t.scale_x.as_ref(), 1.0),
        scale_y: at(t.scale_y.as_ref(), 1.0),
        rotation: t.rotation.at(k),
        opacity: t.opacity.at(k),
        anchor_x: at(t.anchor_x.as_ref(), 0.0),
        anchor_y: at(t.anchor_y.as_ref(), 0.0),
        crop_left: at(t.crop_left.as_ref(), 0.0),
        crop_right: at(t.crop_right.as_ref(), 0.0),
        crop_top: at(t.crop_top.as_ref(), 0.0),
        crop_bottom: at(t.crop_bottom.as_ref(), 0.0),
        exposure: at(c.and_then(|c| c.exposure.as_ref()), 0.0),
        contrast: at(c.and_then(|c| c.contrast.as_ref()), 0.0),
        saturation: at(c.and_then(|c| c.saturation.as_ref()), 0.0),
        temperature: at(c.and_then(|c| c.temperature.as_ref()), 0.0),
        vibrance: at(c.and_then(|c| c.vibrance.as_ref()), 0.0),
        volume_db: volume_db.at(k),
        washes: Vec::new(),
        grade: grade_at(c, k),
        pick: pick_at(c, k),
    };
    for e in effects {
        let ch = &e.channels;
        // An empty key list contributes nothing (it is skipped, not read as 0).
        fn keys(l: &Option<Vec<Key>>) -> Option<&[Key]> {
            l.as_deref().filter(|l| !l.is_empty())
        }
        if let Some(l) = keys(&ch.x) {
            out.x += keys_at(l, k);
        }
        if let Some(l) = keys(&ch.y) {
            out.y += keys_at(l, k);
        }
        if let Some(l) = keys(&ch.scale) {
            out.scale *= keys_at(l, k);
        }
        if e.effect == PresetKind::Flash
            && let Some(l) = keys(&ch.wash)
        {
            out.washes.push(Wash {
                color: e
                    .settings
                    .color
                    .clone()
                    .unwrap_or_else(|| "#ffffff".to_string()),
                amount: keys_at(l, k),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clip at timeline 10 from source frame 20, keyed x, shaken (on) and pushed in (off).
    fn clip() -> ClipItem {
        serde_json::from_value(serde_json::json!({
            "id": "c", "start": 10, "version": 1, "asset": "a", "in": 20, "out": 80, "volumeDb": 0,
            "transform": {"x": {"keys": [{"f": 20, "v": 0}, {"f": 40, "v": 100}]}, "y": 0, "scale": 2,
                "rotation": 0, "opacity": 1, "scaleX": 1.5},
            "effects": [
                {"id": "e1", "effect": "shake", "on": true, "settings": {"at": 0, "length": 10, "strength": 1},
                    "channels": {"x": [{"f": 20, "v": 4}, {"f": 30, "v": -4}], "y": [{"f": 20, "v": -2}, {"f": 30, "v": 2}]}},
                {"id": "e2", "effect": "pushIn", "on": false, "settings": {"at": 0, "length": 10, "strength": 1},
                    "channels": {"scale": [{"f": 20, "v": 1}, {"f": 30, "v": 3}]}}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn clip_values_read_keys_at_its_own_key_time_with_the_effects_that_are_on() {
        // Timeline 20 is source frame 30: x halfway up its keys (50) plus the shake's -4; y the shake's 2.
        let v = clip_values_at(&clip(), 20.0);
        assert_eq!((v.x, v.y, v.scale, v.scale_x), (46.0, 2.0, 2.0, 1.5));
        // Timeline 10 is source frame 20.
        let v = clip_values_at(&clip(), 10.0);
        assert_eq!((v.x, v.y), (4.0, -2.0));
    }

    #[test]
    fn a_sped_clips_values_are_read_at_its_map_key_time() {
        // Half speed from source frame 20: timeline 30 (20 frames in) is key time 30, x 50 plus the shake's -4.
        let mut c = clip();
        (c.speed, c.speed_from, c.duration) = (Some(Keyed::Num(0.5)), Some(20), Some(120));
        let v = clip_values_at(&c, 30.0);
        assert_eq!((v.x, v.y), (46.0, 2.0));
        // Timeline 11 is key time 20.5: x 100 * 0.5 / 20 = 2.5, plus the shake's 4 - 8 * 0.05 = 3.6.
        let v = clip_values_at(&c, 11.0);
        assert!((v.x - 6.1).abs() < 1e-9, "{}", v.x);
    }
}
