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
