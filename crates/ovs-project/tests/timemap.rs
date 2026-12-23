//! A clip's speed fields: its map, its length and `with_speed`. The same cases as packages/project/test/timemap.test.ts
//! `clip speed`.
use ovs_project::timemap::SpeedMap;
use ovs_project::{ClipItem, Item, Keyed, parse_json};
use serde_json::{Value, json};

fn clip(over: Value) -> ClipItem {
    let mut c = json!({"id": "c1", "start": 0, "version": 1, "type": "clip", "asset": "a1", "in": 0, "out": 30,
        "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}});
    for (k, v) in over.as_object().unwrap() {
        c[k] = v.clone();
    }
    match parse_json::<Item>(c).unwrap() {
        Item::Clip(c) => c,
        _ => unreachable!(),
    }
}

fn keyed(v: Value) -> Keyed {
    serde_json::from_value(v).unwrap()
}

#[test]
fn a_clip_without_speed_has_no_map_and_its_source_range_as_its_length() {
    assert_eq!(clip(json!({})).speed_map(), None);
    let c = clip(json!({"in": 5, "out": 20}));
    assert_eq!(c.len(), 15);
    assert_eq!(c.clone().with_shown_range(), c);
}

#[test]
fn a_clip_with_speed_has_its_map_and_its_duration_as_its_length() {
    let c = clip(json!({"speed": 0.5, "speedFrom": 4, "duration": 60}));
    let map = |speed: f64, from: i64, cut: i64| SpeedMap {
        speed: Keyed::Num(speed),
        from,
        cut,
    };
    assert_eq!(c.speed_map(), Some(map(0.5, 4, 0)));
    let mut cut = c.clone();
    cut.speed_cut = Some(-3);
    assert_eq!(cut.speed_map(), Some(map(0.5, 4, -3)));
    assert_eq!(c.len(), 60);
    let mut wrong = c.clone();
    (wrong.r#in, wrong.out) = (0, 1);
    let shown = wrong.with_shown_range();
    assert_eq!((shown.r#in, shown.out), (4, 34));
}

#[test]
fn half_speed_doubles_the_length_and_keeps_the_range() {
    let c = clip(json!({})).with_speed(Keyed::Num(0.5), None);
    assert_eq!(
        c,
        clip(json!({"speed": 0.5, "speedFrom": 0, "duration": 60}))
    );
    assert_eq!(c.speed_cut, None);
}

#[test]
fn with_speed_stops_at_the_room() {
    assert_eq!(
        clip(json!({})).with_speed(Keyed::Num(0.5), Some(40)),
        clip(json!({"speed": 0.5, "speedFrom": 0, "duration": 40, "in": 0, "out": 20}))
    );
}

#[test]
fn reverse_starts_its_map_at_the_end_of_the_range() {
    assert_eq!(
        clip(json!({"in": 10, "out": 20})).with_speed(Keyed::Num(-1.0), None),
        clip(json!({"in": 10, "out": 20, "speed": -1, "speedFrom": 20, "duration": 10}))
    );
}

#[test]
fn fast_speed_drops_the_frames_it_never_shows() {
    let c = clip(json!({"out": 11})).with_speed(Keyed::Num(3.0), None);
    assert_eq!((c.duration, c.r#in, c.out), (Some(4), 0, 10));
    let c = clip(json!({"out": 11})).with_speed(Keyed::Num(2.0), None);
    assert_eq!((c.duration, c.r#in, c.out), (Some(6), 0, 11));
}

#[test]
fn smooth_stays_with_another_speed_and_goes_with_a_plain_100_percent() {
    let mut slow = clip(json!({})).with_speed(Keyed::Num(0.5), None);
    slow.smooth = Some(true);
    assert_eq!(slow.with_speed(Keyed::Num(0.25), None).smooth, Some(true));
    assert_eq!(slow.with_speed(Keyed::Num(1.0), None), clip(json!({})));
}

#[test]
fn back_to_a_plain_100_percent_removes_all_four_fields() {
    let mut slow = clip(json!({})).with_speed(Keyed::Num(0.5), None);
    assert_eq!(slow.duration, Some(60));
    slow.speed_cut = Some(4);
    let back = slow.with_speed(Keyed::Num(1.0), None);
    assert_eq!(back, clip(json!({})));
    assert_eq!(
        serde_json::to_string(&back).unwrap(),
        serde_json::to_string(&clip(json!({}))).unwrap()
    );
}

#[test]
fn a_key_edit_on_a_ramp_keeps_speed_from_and_speed_cut() {
    let c = clip(
        json!({"in": 12, "out": 30, "speed": {"keys": [{"f": 0, "v": 1}, {"f": 40, "v": 0.5}]},
        "speedFrom": 2, "speedCut": 10, "duration": 24}),
    );
    let new = keyed(json!({"keys": [{"f": 0, "v": 1}, {"f": 40, "v": 0.25}]}));
    let edited = c.with_speed(new.clone(), None);
    assert_eq!(
        (&edited.speed, edited.speed_from, edited.speed_cut),
        (&Some(new), Some(2), Some(10))
    );
    let tm = edited.speed_map().unwrap().prepare();
    assert_eq!(edited.duration, Some(tm.length(18)));
    assert_eq!(edited.clone().with_shown_range(), edited);
}

#[test]
fn switching_direction_starts_the_map_again_and_moves_keys_by_minus_speed_cut() {
    let c = clip(
        json!({"in": 12, "out": 30, "speed": {"keys": [{"f": 10, "v": 1}, {"f": 40, "v": 0.5}]},
        "speedFrom": 2, "speedCut": 10, "duration": 24}),
    );
    let rev = c.with_speed(
        keyed(json!({"keys": [{"f": 10, "v": -1}, {"f": 40, "v": -0.5}]})),
        None,
    );
    assert_eq!(
        rev.speed,
        Some(keyed(
            json!({"keys": [{"f": 0, "v": -1}, {"f": 30, "v": -0.5}]})
        ))
    );
    assert_eq!((rev.speed_from, rev.speed_cut), (Some(30), None));
    assert_eq!(rev.clone().with_shown_range(), rev);
}

#[test]
fn a_constant_speed_after_a_start_trim_starts_the_map_again_at_in() {
    let trimmed = clip(
        json!({"in": 5, "out": 30, "speed": 0.5, "speedFrom": 0, "speedCut": 10, "duration": 50}),
    );
    assert_eq!(
        trimmed.with_speed(Keyed::Num(0.25), None),
        clip(json!({"in": 5, "out": 30, "speed": 0.25, "speedFrom": 5, "duration": 100}))
    );
}

#[test]
fn a_ramp_after_a_constant_speed_starts_the_map_again_at_in_its_keys_moved_by_minus_speed_cut() {
    let trimmed = clip(
        json!({"in": 5, "out": 30, "speed": 0.5, "speedFrom": 0, "speedCut": 10, "duration": 50}),
    );
    let r = trimmed.with_speed(
        keyed(json!({"keys": [{"f": 10, "v": 0.5}, {"f": 40, "v": 0.25}]})),
        None,
    );
    assert_eq!(
        (&r.speed, r.speed_from, r.speed_cut, r.r#in),
        (
            &Some(keyed(
                json!({"keys": [{"f": 0, "v": 0.5}, {"f": 30, "v": 0.25}]})
            )),
            Some(5),
            None,
            5
        )
    );
}

#[test]
fn extreme_frames_are_refused_never_overflowed() {
    let c = clip(json!({}));
    let wide = keyed(json!({"keys": [{"f": i64::MIN, "v": 1}, {"f": i64::MAX, "v": 2}]}));
    assert!(c.try_with_speed(wide.clone(), None).is_err());
    let map = SpeedMap {
        speed: wide,
        from: 0,
        cut: 0,
    };
    assert!(map.try_prepare().is_err());
    // A clip that never passed the schema check: switching direction moves keys by -speedCut, which would overflow.
    let mut odd = clip(json!({"speed": 0.5, "speedFrom": 0, "duration": 60}));
    odd.speed_cut = Some(i64::MIN);
    let back = keyed(json!({"keys": [{"f": 5, "v": -1}]}));
    assert!(odd.try_with_speed(back, None).is_err());
    let mut huge = clip(json!({}));
    (huge.r#in, huge.out) = (i64::MIN, i64::MAX);
    assert!(huge.try_with_speed(Keyed::Num(2.0), None).is_err());
}

#[test]
fn refuses_a_speed_the_schema_refuses() {
    let c = clip(json!({}));
    assert!(
        c.try_with_speed(Keyed::Num(0.0), None)
            .unwrap_err()
            .contains("0.1 to 16")
    );
    let cross = keyed(json!({"keys": [{"f": 0, "v": 1}, {"f": 5, "v": -1}]}));
    assert!(
        c.try_with_speed(cross, None)
            .unwrap_err()
            .contains("cannot cross 0")
    );
    let unordered = keyed(json!({"keys": [{"f": 5, "v": 1}, {"f": 2, "v": 2}]}));
    assert!(c.try_with_speed(unordered, None).is_err());
}

#[test]
fn shown_frame_at_reads_through_the_map() {
    // No speed: the in point plus the frames from the start.
    assert_eq!(clip(json!({"in": 5, "out": 20})).shown_frame_at(4), 9);
    // Half speed from source frame 10: every source frame shows twice.
    let half = clip(json!({"in": 10, "out": 40, "speed": 0.5, "speedFrom": 10, "duration": 60}));
    let shown: Vec<i64> = (0..6).map(|t| half.shown_frame_at(t)).collect();
    assert_eq!(shown, [10, 10, 11, 11, 12, 12]);
    // Trimmed at its start by 6 speed frames: its first frame shows source frame 13.
    let mut trimmed = half.clone();
    (trimmed.speed_cut, trimmed.r#in) = (Some(6), 13);
    assert_eq!(trimmed.shown_frame_at(0), 13);
    // Reversed from the end of 10..40: 39, 38, ...
    let back = clip(json!({"in": 10, "out": 40, "speed": -1, "speedFrom": 40, "duration": 30}));
    assert_eq!((back.shown_frame_at(0), back.shown_frame_at(4)), (39, 35));
    // A map that never passed the schema check (keys out of order) does not panic: the plain mapping.
    let mut odd = half.clone();
    odd.speed = Some(keyed(json!({"keys": [{"f": 5, "v": 1}, {"f": 2, "v": 2}]})));
    assert_eq!(odd.shown_frame_at(4), 14);
}

#[test]
fn a_clips_key_frame_is_its_map_key_time_rounded_half_up() {
    use ovs_project::{clip_key_frame, item_key_frame};
    let half = clip(json!({"in": 10, "out": 40, "speed": 0.5, "speedFrom": 10, "duration": 60}));
    // Key time 10 + 3 * 0.5 = 11.5 rounds to 12; 10.5 to 11.
    assert_eq!(item_key_frame(&Item::Clip(half.clone()), 3), 12);
    assert_eq!(clip_key_frame(&half, 1), 11);
    // Reversed at half speed from 40: key time 40 - 0.5 - 1 = 38.5 rounds to 39.
    let back = clip(json!({"in": 10, "out": 40, "speed": -0.5, "speedFrom": 40, "duration": 60}));
    assert_eq!(clip_key_frame(&back, 1), 39);
    // Without speed: the in point plus the cut, as before.
    assert_eq!(clip_key_frame(&clip(json!({"in": 5, "out": 20})), 3), 8);
}

/// `SpeedMap::prepare` and `ClipItem::with_speed` panic on a map they cannot use: they are test helpers. Production
/// code of every crate uses `try_prepare` / `try_with_speed` (a bad map from a file or an agent is refused, never a
/// panic), so neither appears outside a `#[cfg(test)]` module in any crate's `src`.
#[test]
fn panicking_speed_helpers_are_used_by_tests_only() {
    fn rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rs_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for c in std::fs::read_dir(&crates).unwrap().flatten() {
        let src = c.path().join("src");
        if src.is_dir() {
            rs_files(&src, &mut files);
        }
    }
    assert!(files.len() > 50, "only {} source files found", files.len());
    let mut found = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        // Test modules sit at the end of a file: everything from the first `#[cfg(test)]` on is test code.
        let live = text.split("#[cfg(test)]").next().unwrap_or("");
        for (i, line) in live.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            if code.contains(".prepare()") || code.contains(".with_speed(") {
                found.push(format!("{}:{}", f.display(), i + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "panicking speed helpers outside tests: {found:?}"
    );
}
