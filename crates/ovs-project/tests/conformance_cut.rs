//! Runs conformance/plan/cut-cases.json (written from packages/project/src/cut-range.ts, see conformance/README.md)
//! against the Rust twin, its ops through the real `apply_json`.
use ovs_project::cut_range::{cut_ranges, merge_ranges};
use ovs_project::{Actor, ActorKind, ApplyOpts, apply_json};
use serde_json::{Value, json};

use crate::common::{diff, to_state, to_wire};

fn run_case(c: &Value) -> Result<(), String> {
    let mut state = to_state(&c["state"]);
    let ranges = c["ranges"].as_array().unwrap().iter();
    let ranges: Vec<(i64, i64)> = ranges
        .map(|r| (r["start"].as_i64().unwrap(), r["end"].as_i64().unwrap()))
        .collect();
    let tracks: Option<Vec<String>> = c
        .get("tracks")
        .map(|t| serde_json::from_value(t.clone()).unwrap());
    let mut n = 0;
    let mut new_id = |prefix: &str| {
        n += 1;
        format!("{prefix}-{n}")
    };
    let sequence = c["sequence"].as_str().unwrap();
    let soft = c["soft"] == true;
    let plan = cut_ranges(
        &state,
        sequence,
        &ranges,
        tracks.as_deref(),
        soft,
        &mut new_id,
    )
    .map_err(|e| format!("the plan: {e}"))?;
    if !plan.ops.is_empty() {
        let human = Actor {
            kind: ActorKind::Human,
            name: "josh".into(),
        };
        apply_json(&mut state, &human, &plan.ops, ApplyOpts::default())
            .map_err(|e| format!("{e}\n{}", json!(plan.ops)))?;
    }
    let got = json!({ "state": to_wire(&state), "stopped": plan.stopped });
    diff(&got, &c["expect"], "").map_or(Ok(()), Err)
}

#[test]
fn conformance_cut_cases() {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/plan/cut-cases.json"
    );
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert!(cases.len() > 14, "{} cases", cases.len());
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|c| run_case(c).err().map(|e| format!("{}: {e}", c["name"])))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn ranges_that_touch_are_one() {
    assert_eq!(
        merge_ranges(&[(15, 20), (5, 5), (-4, 2), (10, 15)]),
        [(0, 2), (10, 20)]
    );
}
