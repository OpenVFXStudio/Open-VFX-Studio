//! Runs conformance/grade/tables.json (written from the TypeScript `gradeAt` and `gradeTable`): the grade of a colour
//! block at a frame, and the table its wheels and curves make, level for level.
use ovs_project::Color;
use ovs_project::grade::grade_at;
use serde_json::Value;
use std::path::PathBuf;

#[test]
fn grade_tables_match_the_typescript_ones() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/grade/tables.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    assert!(cases.len() >= 9);
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let color: Color = serde_json::from_value(c["color"].clone()).unwrap();
        let g = grade_at(Some(&color), c["frame"].as_f64().unwrap()).unwrap();
        let got = serde_json::to_value(&g).unwrap();
        // Numbers as numbers: 0 and 0.0 are the same.
        assert!(same(&got, &c["expect"]["grade"]), "{name}: {got}");
        let table: Vec<Vec<u8>> = g.table().iter().map(|t| t.to_vec()).collect();
        let want: Vec<Vec<u8>> = serde_json::from_value(c["expect"]["table"].clone()).unwrap();
        assert_eq!(table, want, "{name}");
    }
}

/// conformance/grade/pick.json (written from pick.ts): the one colour a grade is kept to.
#[test]
fn picks_match_the_typescript_ones() {
    use ovs_project::pick::{pick_at, pick_axes, pick_level, pick_table};
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/grade/pick.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    assert!(cases.len() >= 5);
    for c in &cases {
        let (name, want) = (c["name"].as_str().unwrap(), &c["expect"]);
        let color: Color = serde_json::from_value(c["color"].clone()).unwrap();
        let v = pick_at(Some(&color), c["frame"].as_f64().unwrap()).unwrap();
        let got = serde_json::to_value(&v).unwrap();
        assert!(same(&got, &want["pick"]), "{name}: {got}");
        // The logarithms of two languages may differ in the last bit; the table and the levels may not.
        let axes = pick_axes(&v.color);
        for (i, row) in axes.rows.iter().chain([&axes.at]).enumerate() {
            let of = if i < 3 {
                &want["axes"]["rows"][i]
            } else {
                &want["axes"]["at"]
            };
            for (k, n) in row.iter().enumerate() {
                assert!(
                    (n - of[k].as_f64().unwrap()).abs() < 1e-12,
                    "{name} {i} {k}"
                );
            }
        }
        let t = pick_table(&v.color);
        let some: Vec<u8> = t.iter().step_by(4096).copied().collect();
        assert_eq!(serde_json::json!(some), want["some"], "{name}");
        let sum = t.iter().fold(0x811c_9dc5u32, |h, n| {
            (h ^ u32::from(*n)).wrapping_mul(0x0100_0193)
        });
        assert_eq!(u64::from(sum), want["sum"].as_u64().unwrap(), "{name}");
        let levels: Vec<u8> = (0..256).map(|d| pick_level(f64::from(d), &v)).collect();
        assert_eq!(serde_json::json!(levels), want["levels"], "{name}");
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}
