//! The preset generator: settings in, keys out (shake, zoom punch, push-in, flash).
use ovs_project::presets::{default_settings, preset_channels};
use ovs_project::{Ease, Key, PresetKind, PresetSettings};

fn shake(at: i64, length: i64, strength: f64, speed: f64, seed: i64) -> PresetSettings {
    PresetSettings {
        at,
        length,
        strength,
        speed: Some(speed),
        seed: Some(seed),
        color: None,
    }
}

fn plain(at: i64, length: i64, strength: f64) -> PresetSettings {
    PresetSettings {
        at,
        length,
        strength,
        speed: None,
        seed: None,
        color: None,
    }
}

fn frames(keys: &[Key]) -> Vec<i64> {
    keys.iter().map(|k| k.f).collect()
}

#[test]
fn shake_is_the_same_for_the_same_seed_and_rests_at_both_ends() {
    let s = shake(10, 15, 20.0, 10.0, 1);
    let a = preset_channels(PresetKind::Shake, &s, 30.0).unwrap();
    let b = preset_channels(PresetKind::Shake, &s, 30.0).unwrap();
    assert_eq!(a, b);
    let (x, y) = (a.x.unwrap(), a.y.unwrap());
    assert_eq!(frames(&x), vec![10, 13, 16, 19, 22, 25]);
    assert_eq!(frames(&x), frames(&y));
    for keys in [&x, &y] {
        assert_eq!(keys.first().unwrap().v, 0.0);
        assert_eq!(keys.last().unwrap().v, 0.0);
        assert!(keys.iter().all(|k| k.ease == Some(Ease::InOut)));
    }
    let other = preset_channels(PresetKind::Shake, &shake(10, 15, 20.0, 10.0, 2), 30.0).unwrap();
    assert_ne!(other.x.unwrap(), x);
}

/// Draw order: key by key, x then y per key, from mulberry32(seed). Seed 1, strength 20: the draws are
/// 5.0829..., -19.8905..., 1.0978..., 19.2420... (worked out with the TypeScript mulberry32).
#[test]
fn shake_draws_x_then_y_per_key_in_key_order() {
    let a = preset_channels(PresetKind::Shake, &shake(0, 9, 20.0, 10.0, 1), 30.0).unwrap();
    let (x, y) = (a.x.unwrap(), a.y.unwrap());
    assert_eq!(frames(&x), vec![0, 3, 6, 9]);
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    near(x[1].v, 5.082957623526454);
    near(y[1].v, -19.89057115279138);
    near(x[2].v, 1.0978815983980894);
    near(y[2].v, 19.242038698866963);
}

#[test]
fn shake_strength_bounds_every_offset() {
    let a = preset_channels(PresetKind::Shake, &shake(0, 60, 7.5, 30.0, 99), 30.0).unwrap();
    for keys in [a.x.unwrap(), a.y.unwrap()] {
        assert!(keys.len() > 10);
        assert!(keys.iter().all(|k| k.v.abs() <= 7.5));
    }
}

#[test]
fn shake_speed_sets_the_key_spacing() {
    let a = preset_channels(PresetKind::Shake, &shake(0, 12, 20.0, 10.0, 1), 30.0).unwrap();
    assert_eq!(frames(&a.x.unwrap()), vec![0, 3, 6, 9, 12]);
    // A step longer than the preset leaves the two resting keys.
    let b = preset_channels(PresetKind::Shake, &shake(5, 2, 20.0, 1.0, 1), 30.0).unwrap();
    assert_eq!(frames(&b.x.unwrap()), vec![5, 7]);
}

#[test]
fn zoom_punch_peaks_early_and_returns_to_one() {
    let a = preset_channels(PresetKind::ZoomPunch, &plain(20, 12, 0.2), 30.0).unwrap();
    let k = a.scale.unwrap();
    assert_eq!(frames(&k), vec![20, 23, 32]);
    assert_eq!((k[0].v, k[1].v, k[2].v), (1.0, 1.2, 1.0));
    assert_eq!(k[1].ease, Some(Ease::Out));
    // Length 2: the peak is the last frame before the end; length 1: one key, never two on a frame.
    let two = preset_channels(PresetKind::ZoomPunch, &plain(0, 2, 0.2), 30.0).unwrap();
    assert_eq!(frames(&two.scale.unwrap()), vec![0, 1, 2]);
    let one = preset_channels(PresetKind::ZoomPunch, &plain(4, 1, 0.2), 30.0).unwrap();
    assert_eq!(frames(&one.scale.unwrap()), vec![4]);
}

#[test]
fn push_in_holds_its_end_scale() {
    let a = preset_channels(PresetKind::PushIn, &plain(0, 60, 0.15), 30.0).unwrap();
    let k = a.scale.unwrap();
    assert_eq!(frames(&k), vec![0, 60]);
    assert_eq!(k[0].ease, Some(Ease::InOut));
    assert_eq!(k[1].v, 1.15);
    assert_eq!(ovs_project::keys_at(&k, 500.0), 1.15);
    let out = preset_channels(PresetKind::PushIn, &plain(0, 60, -0.5), 30.0).unwrap();
    assert_eq!(out.scale.unwrap()[1].v, 0.5);
}

#[test]
fn flash_is_zero_before_and_after() {
    let a = preset_channels(PresetKind::Flash, &plain(10, 9, 1.0), 30.0).unwrap();
    let k = a.wash.unwrap();
    assert_eq!(frames(&k), vec![9, 10, 19]);
    assert_eq!(k[0].ease, Some(Ease::Hold));
    assert_eq!(k[1].ease, Some(Ease::Out));
    assert_eq!((k[0].v, k[1].v, k[2].v), (0.0, 1.0, 0.0));
    assert_eq!(ovs_project::keys_at(&k, 0.0), 0.0);
    assert_eq!(ovs_project::keys_at(&k, 100.0), 0.0);
}

#[test]
fn out_of_range_settings_are_refused_with_a_sentence() {
    let bad = [
        (PresetKind::Shake, shake(0, 10, 0.5, 12.0, 1)),
        (PresetKind::Shake, shake(0, 10, 201.0, 12.0, 1)),
        (PresetKind::Shake, shake(0, 10, 20.0, 0.5, 1)),
        (PresetKind::Shake, shake(0, 10, 20.0, 31.0, 1)),
        (PresetKind::Shake, shake(0, 0, 20.0, 12.0, 1)),
        (PresetKind::ZoomPunch, plain(0, 10, 0.0)),
        (PresetKind::ZoomPunch, plain(0, 10, 2.5)),
        (PresetKind::PushIn, plain(0, 10, -0.95)),
        (PresetKind::PushIn, plain(0, 10, 2.5)),
        (PresetKind::Flash, plain(0, 10, 1.5)),
        (PresetKind::Flash, plain(0, 10, -0.1)),
    ];
    for (kind, s) in bad {
        let e = preset_channels(kind, &s, 30.0).unwrap_err();
        assert!(e.len() > 15 && e.ends_with('.'), "{kind:?}: {e}");
    }
    assert!(preset_channels(PresetKind::Flash, &plain(0, 10, 1.0), 0.0).is_err());
    let mut s = plain(0, 10, 1.0);
    s.color = Some("white".into());
    assert!(preset_channels(PresetKind::Flash, &s, 30.0).is_err());
}

#[test]
fn defaults_follow_the_pinned_values() {
    let s = default_settings(PresetKind::Shake, 7, 30.0);
    assert_eq!((s.at, s.length, s.strength), (7, 15, 20.0));
    assert_eq!((s.speed, s.seed), (Some(12.0), Some(1)));
    let z = default_settings(PresetKind::ZoomPunch, 0, 30.0);
    assert_eq!((z.length, z.strength), (12, 0.2));
    let p = default_settings(PresetKind::PushIn, 0, 24.0);
    assert_eq!((p.length, p.strength), (48, 0.15));
    let f = default_settings(PresetKind::Flash, 0, 30.0);
    assert_eq!((f.length, f.strength), (9, 1.0));
    assert_eq!(f.color.as_deref(), Some("#ffffff"));
    for kind in [
        PresetKind::Shake,
        PresetKind::ZoomPunch,
        PresetKind::PushIn,
        PresetKind::Flash,
    ] {
        assert!(preset_channels(kind, &default_settings(kind, 0, 30.0), 30.0).is_ok());
    }
}
