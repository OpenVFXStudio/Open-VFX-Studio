//! Runs every case of conformance/keys/scalar.json against the Rust key evaluator. Values are compared with `==`:
//! the evaluator repeats the TypeScript arithmetic operation for operation, so the doubles are identical.
use std::path::PathBuf;

use ovs_project::Keyed;
use serde_json::{Value, json};

#[test]
fn scalar_corpus_matches_exactly() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/keys/scalar.json");
    let text = std::fs::read_to_string(&path).expect("read scalar.json");
    let cases: Vec<Value> = serde_json::from_str(&text).expect("parse scalar.json");
    assert!(!cases.is_empty());
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let keyed: Keyed =
            serde_json::from_value(case["keyed"].clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let frames = case["frames"].as_array().unwrap();
        let values = case["expect"]["values"].as_array().unwrap();
        assert_eq!(frames.len(), values.len(), "{name}");
        for (f, v) in frames.iter().zip(values) {
            let (f, v) = (f.as_f64().unwrap(), v.as_f64().unwrap());
            assert_eq!(keyed.at(f), v, "{name} at frame {f}");
        }
    }
}

#[test]
fn keyed_round_trips_as_written() {
    for text in [
        "3",
        "2.5",
        r#"{"keys":[{"f":0,"v":0},{"f":10,"v":100}]}"#,
        r#"{"keys":[{"f":0,"v":0,"ease":"inOut"},{"f":10,"v":1.5,"ease":"hold"}]}"#,
        r#"{"keys":[{"f":0,"v":0,"ease":"bezier","out":{"x":0.42,"v":0}},{"f":10,"v":1.5,"in":{"x":1,"v":-0.25}}]}"#,
    ] {
        let k: Keyed = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&k).unwrap(), text);
    }
}

#[test]
fn helpers_and_empty_keys() {
    let empty: Keyed = serde_json::from_value(json!({"keys": []})).unwrap();
    assert_eq!(empty.at(5.0), 0.0);
    assert_eq!(empty.value(), 0.0);
    let k: Keyed = serde_json::from_value(json!({"keys":[{"f":2,"v":9},{"f":6,"v":1}]})).unwrap();
    assert!(k.is_keyed());
    assert!(!Keyed::from(3.0).is_keyed());
    assert_eq!(k.value(), 9.0);
    assert_eq!(k.key_frames(), vec![2, 6]);
    assert!(Keyed::from(3.0).key_frames().is_empty());
}
