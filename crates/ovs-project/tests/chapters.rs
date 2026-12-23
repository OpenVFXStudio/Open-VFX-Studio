//! Runs conformance/plan/chapters.json (shared with packages/project/test/chapters.test.ts).
use ovs_project::chapters::chapters_of;
use ovs_project::{Marker, MarkerKind};
use serde_json::{Value, json};

#[test]
fn the_chapters_for_youtube() {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/plan/chapters.json"
    );
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert!(cases.len() > 8);
    for c in &cases {
        let markers: Vec<Marker> = c["markers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| Marker {
                id: "m".into(),
                at: m[0].as_i64().unwrap(),
                label: m[1].as_str().unwrap().into(),
                kind: match m[2].as_str().unwrap() {
                    "chapter" => MarkerKind::Chapter,
                    _ => MarkerKind::Marker,
                },
                color: None,
            })
            .collect();
        let int = |k: &str| c[k].as_i64().unwrap();
        let got = chapters_of(&markers, c["fps"].as_f64().unwrap(), int("from"), int("to"));
        assert_eq!(json!(got), c["expect"], "{}", c["name"]);
    }
}
