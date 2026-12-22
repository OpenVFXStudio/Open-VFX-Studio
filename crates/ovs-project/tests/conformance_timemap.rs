//! Runs every case of conformance/keys/timemap.json against the Rust time map. Values are compared with `==`: the map
//! repeats the TypeScript arithmetic operation for operation, so the doubles are identical.
use std::path::PathBuf;

use ovs_project::timemap::{MAX_RAMP_SPAN, SpeedMap, is_reverse};
use ovs_project::{Item, Key, Keyed, parse_json};
use serde_json::Value;

fn f64s(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

#[test]
fn timemap_corpus_matches_exactly() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/keys/timemap.json");
    let text = std::fs::read_to_string(&path).expect("read timemap.json");
    let cases: Vec<Value> = serde_json::from_str(&text).expect("parse timemap.json");
    // The cases with a `clip` are `try_with_speed` cases (below).
    let cases: Vec<&Value> = cases.iter().filter(|c| c.get("clip").is_none()).collect();
    assert_eq!(cases.len(), 33);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let map: SpeedMap =
            serde_json::from_value(case["map"].clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let tm = map.prepare();
        let frames = f64s(&case["frames"]);
        let len = case["len"].as_i64().unwrap();
        let source = case["source"].as_i64().unwrap();
        let expect = &case["expect"];
        assert_eq!(tm.reverse(), is_reverse(&map.speed), "{name}");

        let key_times: Vec<f64> = frames.iter().map(|&t| tm.key_time(t)).collect();
        assert_eq!(key_times, f64s(&expect["keyTimes"]), "{name} keyTimes");
        let shown: Vec<f64> = frames.iter().map(|&t| tm.shown_frame(t) as f64).collect();
        assert_eq!(shown, f64s(&expect["shown"]), "{name} shown");
        let key_frames: Vec<f64> = frames.iter().map(|&t| tm.key_frame_at(t) as f64).collect();
        assert_eq!(key_frames, f64s(&expect["keyFrames"]), "{name} keyFrames");
        assert_eq!(
            tm.length(source),
            expect["length"].as_i64().unwrap(),
            "{name} length"
        );
        let (lo, hi) = tm.shown_range(len);
        assert_eq!(
            lo,
            expect["range"]["in"].as_i64().unwrap(),
            "{name} range.in"
        );
        assert_eq!(
            hi,
            expect["range"]["out"].as_i64().unwrap(),
            "{name} range.out"
        );
        let timeline: Vec<Option<i64>> = case["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| tm.timeline_of_key(len, f.as_i64().unwrap()))
            .collect();
        let want: Vec<Option<i64>> = expect["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .map(Value::as_i64)
            .collect();
        assert_eq!(timeline, want, "{name} timeline");
    }
}

/// Semantic JSON equality (numbers as f64, key order ignored).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        _ => a == b,
    }
}

/// The cases of timemap.json with a `clip`: `ClipItem::try_with_speed` gives the clip TS `withSpeed` gives, and
/// refuses what it refuses (the studio uses one, the tools the other).
#[test]
fn with_speed_corpus_matches() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/keys/timemap.json");
    let text = std::fs::read_to_string(&path).expect("read timemap.json");
    let cases: Vec<Value> = serde_json::from_str(&text).expect("parse timemap.json");
    let cases: Vec<&Value> = cases.iter().filter(|c| c.get("clip").is_some()).collect();
    assert!(cases.len() >= 10, "{} withSpeed cases", cases.len());
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let Item::Clip(clip) =
            parse_json::<Item>(case["clip"].clone()).unwrap_or_else(|e| panic!("{name}: {e}"))
        else {
            panic!("{name}: not a clip");
        };
        let speed: Keyed =
            serde_json::from_value(case["speed"].clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let room = case["room"].as_i64();
        let got = clip.try_with_speed(speed, room);
        let want = &case["expect"];
        if want.get("error").is_some() {
            assert!(got.is_err(), "{name}: expected a refusal, got {got:?}");
            continue;
        }
        let got = serde_json::to_value(Item::Clip(got.unwrap_or_else(|e| panic!("{name}: {e}"))))
            .unwrap();
        assert!(
            same(&got, &want["clip"]),
            "{name}: {got} != {}",
            want["clip"]
        );
    }
}

#[test]
fn speed_map_round_trips_as_written() {
    let text = r#"{"speed":{"keys":[{"f":0,"v":1},{"f":10,"v":-2}]},"from":4,"cut":-3}"#;
    let m: SpeedMap = serde_json::from_str(text).unwrap();
    assert_eq!(serde_json::to_string(&m).unwrap(), text);
}

#[test]
fn a_ramp_span_has_a_cap() {
    let ramp = |b: i64| SpeedMap {
        speed: Keyed::Keys {
            keys: vec![
                Key {
                    f: 0,
                    v: 1.0,
                    ease: None,
                    ..Default::default()
                },
                Key {
                    f: b,
                    v: 2.0,
                    ease: None,
                    ..Default::default()
                },
            ],
        },
        from: 0,
        cut: 0,
    };
    assert!(ramp(MAX_RAMP_SPAN).try_prepare().is_ok());
    let err = ramp(MAX_RAMP_SPAN + 1).try_prepare().unwrap_err();
    assert!(err.contains("can span at most"), "{err}");
}

#[test]
fn keys_out_of_order_are_refused_not_a_panic() {
    for frames in [vec![5, 2], vec![5, 5], vec![0, 4, 3]] {
        let keys = frames
            .iter()
            .map(|&f| Key {
                f,
                v: 1.0,
                ease: None,
                ..Default::default()
            })
            .collect();
        let map = SpeedMap {
            speed: Keyed::Keys { keys },
            from: 0,
            cut: 0,
        };
        let err = map.try_prepare().unwrap_err();
        assert!(err.contains("must be in order"), "{err}");
    }
}
