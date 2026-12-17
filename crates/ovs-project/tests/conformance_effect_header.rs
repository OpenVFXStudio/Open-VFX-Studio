//! Runs every case of conformance/effects/headers.json (see conformance/README.md, "effect header cases") against the
//! Rust effect header parser. The TypeScript parser (`packages/scene/src/effect-header.ts`) runs the same file in
//! `packages/scene/test/effect-header.test.ts`, so the two cannot drift.
use std::collections::HashSet;
use std::path::PathBuf;

use ovs_project::effect_page::parse_effect_header;
use serde_json::Value;

#[test]
fn effect_header_corpus_matches() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/effects/headers.json");
    let text = std::fs::read_to_string(&path).expect("read headers.json");
    let cases: Vec<Value> = serde_json::from_str(&text).expect("parse headers.json");
    assert!(cases.len() >= 100, "{} cases", cases.len());
    let mut names = HashSet::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        assert!(names.insert(name), "two cases named {name}");
        let page = case["page"].as_str().unwrap();
        let expect = &case["expect"];
        let got = parse_effect_header(page);
        if let Some(header) = expect.get("header") {
            let h = got.unwrap_or_else(|e| panic!("{name}: refused: {e}"));
            assert_eq!(&serde_json::to_value(&h).unwrap(), header, "{name}");
        } else if let Some(error) = expect.get("error") {
            let e = got.expect_err(name);
            assert_eq!(e, error.as_str().unwrap(), "{name}");
        } else {
            let e = got.expect_err(name);
            for part in expect["errorContains"].as_array().unwrap() {
                let part = part.as_str().unwrap();
                assert!(e.contains(part), "{name}: {e:?} lacks {part:?}");
            }
        }
    }
}
