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
