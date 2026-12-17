//! Runs every case of conformance/effects/headers.json (see conformance/README.md, "effect header cases") against the
//! Rust effect header parser. The TypeScript parser (`packages/scene/src/effect-header.ts`) runs the same file in
//! `packages/scene/test/effect-header.test.ts`, so the two cannot drift.
use std::collections::HashSet;
use std::path::PathBuf;

use ovs_project::effect_page::parse_effect_header;
use serde_json::Value;

/// What is wrong with one case, if anything.
fn check(case: &Value) -> Option<String> {
    let page = case["page"].as_str().unwrap();
    let expect = &case["expect"];
    let got = parse_effect_header(page);
    if let Some(header) = expect.get("header") {
        return match got {
            Err(e) => Some(format!("refused: {e}")),
            Ok(h) => {
                let h = serde_json::to_value(&h).unwrap();
                (&h != header).then(|| format!("parsed as {h}"))
            }
        };
    }
    let Err(e) = got else {
        return Some("parsed; a refusal was expected".into());
    };
    if let Some(error) = expect.get("error") {
        return (e != error.as_str().unwrap()).then(|| format!("{e:?} is not {error}"));
    }
    expect["errorContains"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .find(|p| !e.contains(p))
        .map(|p| format!("{e:?} lacks {p:?}"))
}

#[test]
fn effect_header_corpus_matches() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/effects/headers.json");
    let text = std::fs::read_to_string(&path).expect("read headers.json");
    let cases: Vec<Value> = serde_json::from_str(&text).expect("parse headers.json");
    assert!(cases.len() >= 100, "{} cases", cases.len());
    let mut names = HashSet::new();
    let mut wrong = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        assert!(names.insert(name), "two cases named {name}");
        if let Some(why) = check(case) {
            wrong.push(format!("{name}: {why}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
