//! Runs every case of conformance/keys/values.json (see conformance/README.md): the layer's `values_at` at each
//! listed frame, serialised, equals the TypeScript `layerValuesAt` output. Numbers go through the JS number
//! writer, so integral values are integers and the JSON compares exactly.
use std::path::PathBuf;

use ovs_render::compose::resolve::Layer;
use ovs_render::compose::values::values_at;
use serde_json::Value;

fn corpus() -> Vec<Value> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/keys/values.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn values_corpus_matches_exactly() {
    let cases = corpus();
    assert_eq!(cases.len(), 14, "corpus size changed");
    let mut failures = vec![];
    for c in &cases {
        let name = c["name"].as_str().unwrap_or("?");
        let layer: Layer = match serde_json::from_value(c["layer"].clone()) {
            Ok(l) => l,
            Err(e) => {
                failures.push(format!("{name}: layer does not parse: {e}"));
                continue;
            }
        };
        let frames = c["frames"].as_array().unwrap();
        let expect = c["expect"]["values"].as_array().unwrap();
        assert_eq!(frames.len(), expect.len(), "{name}");
        for (f, want) in frames.iter().zip(expect) {
            let frame = f.as_f64().unwrap();
            let got = serde_json::to_value(values_at(&layer, frame)).unwrap();
            if &got != want {
                failures.push(format!("{name} @ {frame}: {got} != {want}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
