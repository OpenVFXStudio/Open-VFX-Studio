//! Runs every case of conformance/keys/values.json (see conformance/README.md): the layer's `values_at` at each
//! listed frame, serialised, equals the TypeScript `layerValuesAt` output; a case whose layer has page effects
//! also expects `pages`, the `page_props_at_layer` output (TS `layerPagePropsAt`) per frame. Numbers go through the
//! JS number writer, so integral values are integers and the JSON compares exactly.
use std::path::PathBuf;

use ovs_render::compose::resolve::Layer;
use ovs_render::compose::shapes::shapes_at;
use ovs_render::compose::values::{page_props_at_layer, values_at};
use serde_json::Value;

fn corpus() -> Vec<Value> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/keys/values.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn values_corpus_matches_exactly() {
    let cases = corpus();
    assert_eq!(cases.len(), 24, "corpus size changed");
    let mut with_pages = 0;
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
        if let Some(shapes) = c["expect"].get("shapes").and_then(Value::as_array) {
            for (f, want) in frames.iter().zip(shapes) {
                let got: Vec<[f64; 7]> = shapes_at(&layer, f.as_f64().unwrap())
                    .iter()
                    .map(|s| {
                        [
                            s.x,
                            s.y,
                            s.w,
                            s.h,
                            s.rotation,
                            s.feather,
                            f64::from(s.invert),
                        ]
                    })
                    .collect();
                let want: Vec<[f64; 7]> = serde_json::from_value(want.clone()).unwrap();
                if got != want {
                    failures.push(format!("{name} @ {f}: shapes {got:?} != {want:?}"));
                }
            }
        }
        match c["expect"].get("pages").and_then(Value::as_array) {
            Some(pages) => {
                with_pages += 1;
                assert_eq!(frames.len(), pages.len(), "{name}");
                for (f, want) in frames.iter().zip(pages) {
                    let frame = f.as_f64().unwrap();
                    let got = serde_json::to_value(page_props_at_layer(&layer, frame)).unwrap();
                    if &got != want {
                        failures.push(format!("{name} @ {frame}: pages {got} != {want}"));
                    }
                }
            }
            None if !layer.pages.is_empty() => {
                failures.push(format!(
                    "{name}: the layer has pages, the case expects none"
                ));
            }
            None => {}
        }
    }
    assert_eq!(with_pages, 7, "page cases changed");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The cases of conformance/keys/cuts.json with a `layer`: a fade and the two pictures of a zoom transition.
#[test]
fn layers_in_transitions_have_the_values_typescript_gives_them() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/keys/cuts.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let mut asked = 0;
    for c in cases.iter().filter(|c| c.get("layer").is_some()) {
        asked += 1;
        let layer: Layer = serde_json::from_value(c["layer"].clone()).unwrap();
        let expect = c["expect"]["values"].as_array().unwrap();
        for (f, want) in c["frames"].as_array().unwrap().iter().zip(expect) {
            let got = serde_json::to_value(values_at(&layer, f.as_f64().unwrap())).unwrap();
            assert_eq!(&got, want, "{} at {f}", c["name"]);
        }
    }
    assert_eq!(asked, 5, "corpus size changed");
}
