//! Runs the cases of conformance/keys/cuts.json the project crate answers (looks, gains, windows) against `cuts.rs`;
//! the ones with a `layer` are ovs-render's (tests/conformance_values.rs). Doubles are compared exactly.
use std::path::PathBuf;

use ovs_project::cuts::{
    CutSettings, Ramp, cut_look_in, held_frames, ramp_gain, ramp_opacity, track_cuts,
};
use ovs_project::{Project, Sequence, parse_json};
use serde_json::{Value, json};

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

#[test]
fn transitions_and_fades_match_typescript() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/keys/cuts.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut asked = [0; 3];
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let expect = &c["expect"];
        if let Some(kind) = c["kind"].as_str() {
            asked[0] += 1;
            let settings: Option<CutSettings> = c
                .get("settings")
                .map(|s| serde_json::from_value(s.clone()).unwrap());
            let frame = c.get("frame").map_or(0.0, |f| f.as_f64().unwrap());
            for (p, want) in numbers(&c["at"])
                .iter()
                .zip(expect["looks"].as_array().unwrap())
            {
                let got =
                    serde_json::to_value(cut_look_in(kind, settings.as_ref(), *p, frame)).unwrap();
                assert_eq!(&got, want, "{name} at {p}");
            }
        } else if c.get("ramps").is_some() {
            asked[1] += 1;
            let ramps: Vec<Ramp> = serde_json::from_value(c["ramps"].clone()).unwrap();
            let frames = numbers(&c["frames"]);
            let opacity: Vec<f64> = frames.iter().map(|f| ramp_opacity(&ramps, *f)).collect();
            let gain: Vec<f64> = frames.iter().map(|f| ramp_gain(&ramps, *f)).collect();
            assert_eq!(opacity, numbers(&expect["opacity"]), "{name}: opacity");
            assert_eq!(gain, numbers(&expect["gain"]), "{name}: gain");
        } else if c.get("project").is_some() {
            asked[2] += 1;
            let project: Project = parse_json(c["project"].clone()).unwrap();
            let seq: Sequence = parse_json(c["sequence"].clone()).unwrap();
            let got: Vec<Value> = seq
                .tracks
                .iter()
                .flat_map(track_cuts)
                .map(|x| {
                    let (from, to) = held_frames(&project, &x);
                    json!({"from": x.from.id(), "to": x.to.id(), "start": x.start, "at": x.at, "end": x.end,
                        "held": {"from": from, "to": to}})
                })
                .collect();
            assert_eq!(Value::from(got), expect["cuts"], "{name}");
        }
    }
    assert_eq!(asked, [19, 3, 3], "corpus size changed");
}
