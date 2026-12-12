//! Runs every case of conformance/graph/*.json (generated from the TypeScript `buildGraph` by
//! scripts/gen-graph-golden.ts, both deleted in Task 17; the committed corpus is frozen) and asserts
//! byte-identical filter text, inputs and output labels.
use std::path::PathBuf;

use ovs_render::compose::graph::{Graph, GraphOptions, build_graph};
use ovs_render::compose::resolve::Layer;
use serde_json::Value;

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/graph")
}

fn run_case(c: &Value) -> Result<(), String> {
    let layers: Vec<Layer> =
        serde_json::from_value(c["layers"].clone()).map_err(|e| format!("layers: {e}"))?;
    let options: GraphOptions =
        serde_json::from_value(c["options"].clone()).map_err(|e| format!("options: {e}"))?;
    let got = build_graph(&layers, &options);
    let expect = &c["expect"];
    if expect.get("error").is_some() {
        return match got {
            Err(e) if e.to_string() == expect["error"]["message"].as_str().unwrap() => Ok(()),
            Err(e) => Err(format!(
                "error message {e:?} != {}",
                expect["error"]["message"]
            )),
            Ok(_) => Err("expected an error".into()),
        };
    }
    let g: Graph = got.map_err(|e| e.to_string())?;
    let want: Graph =
        serde_json::from_value(expect["graph"].clone()).map_err(|e| format!("expect: {e}"))?;
    if g.filter != want.filter {
        return Err(format!(
            "filter differs\n got: {}\nwant: {}",
            g.filter, want.filter
        ));
    }
    if g.inputs != want.inputs {
        return Err(format!(
            "inputs differ\n got: {:?}\nwant: {:?}",
            g.inputs, want.inputs
        ));
    }
    if g.video_out != want.video_out || g.audio_out != want.audio_out {
        return Err("output labels differ".into());
    }
    Ok(())
}

#[test]
fn graph_golden_is_byte_identical() {
    let mut files: Vec<_> = std::fs::read_dir(corpus_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let (mut total, mut failures) = (0, vec![]);
    for f in files {
        let cases: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        for c in cases {
            total += 1;
            if let Err(e) = run_case(&c) {
                failures.push(format!("{}: {e}", c["name"]));
            }
        }
    }
    assert_eq!(total, 19, "corpus size changed");
    assert!(
        failures.is_empty(),
        "{} of {total} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
