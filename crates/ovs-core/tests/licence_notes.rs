//! The licence notes for a render: what the timeline's generated media was made with (Decisions 1, 15, 16).
use crate::common;

use ovs_core::licence::{Label, Use};
use ovs_core::licence_notes::licence_notes;
use ovs_project::schema::{Asset, Item};
use ovs_project::{CreateProjectOpts, State, create_project};
use serde_json::{Value, json};

fn asset(id: &str, made: Option<Value>) -> Asset {
    let mut meta = json!({});
    if let Some(m) = made {
        meta["made"] = m;
    }
    serde_json::from_value(json!({
        "id": id, "path": format!("generated/j/{id}.png"), "kind": "image", "durationFrames": 1, "srcFps": 30,
        "width": 64, "height": 64, "hasAudio": false, "vfr": false, "proxy": null, "meta": meta
    }))
    .unwrap()
}

fn clip(id: &str, asset: &str) -> Item {
    serde_json::from_value(json!({
        "id": id, "type": "clip", "start": 0, "version": 1, "asset": asset, "in": 0, "out": 10, "volumeDb": 0,
        "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}
    }))
    .unwrap()
}

fn made(model: &str, licence: &str, use_: &str, credit: bool, addons: Value) -> Value {
    json!({
        "model": model, "modelName": model, "licence": licence, "label": {"use": use_, "credit": credit},
        "page": format!("https://huggingface.co/org/{model}"), "addons": addons
    })
}

fn addon(name: &str, licence: &str, use_: &str, credit: bool, page: Option<&str>) -> Value {
    let mut a = json!({"id": name, "name": name, "kind": "lora", "strength": 1.0, "licence": licence,
        "label": {"use": use_, "credit": credit}});
    if let Some(p) = page {
        a["page"] = json!(p);
    }
    a
}

/// A project with assets and one clip per asset id on the main sequence's V1.
fn state(assets: Vec<Asset>, on_timeline: &[&str]) -> (State, String) {
    let (mut p, mut s) = create_project("T", CreateProjectOpts::default());
    for a in assets {
        p.assets.insert(a.id.clone(), a);
    }
    for (i, a) in on_timeline.iter().enumerate() {
        s.tracks[0].items.push(clip(&format!("c{i}"), a));
    }
    let id = s.id.clone();
    (State::new(p, vec![s]), id)
}

#[test]
fn no_generated_assets_is_clear() {
    let (st, seq) = state(vec![asset("a", None)], &["a"]);
    let n = licence_notes(&st, &seq);
    assert_eq!(
        n.status,
        Label {
            use_: Use::Commercial,
            credit: false
        }
    );
    assert!(n.items.is_empty() && n.credits.is_empty());
}

#[test]
fn nc_addon_listed_with_page() {
    let m = made(
        "z",
        "apache-2.0",
        "commercial",
        false,
        json!([addon(
            "Inked",
            "cc-by-nc-4.0",
            "nonCommercial",
            true,
            Some("https://huggingface.co/org/inked")
        )]),
    );
    let (st, seq) = state(vec![asset("a", Some(m))], &["a"]);
    let n = licence_notes(&st, &seq);
    assert_eq!(
        n.status,
        Label {
            use_: Use::NonCommercial,
            credit: true
        }
    );
    assert_eq!(n.items.len(), 1);
    assert_eq!(n.items[0].name, "Inked");
    assert_eq!(n.items[0].why, "nc");
    assert_eq!(
        n.items[0].page.as_deref(),
        Some("https://huggingface.co/org/inked")
    );
    let v = serde_json::to_value(&n).unwrap();
    assert_eq!(
        v["items"][0]["label"],
        json!({"use": "nonCommercial", "credit": true})
    );
    assert_eq!(v["status"], json!({"use": "nonCommercial", "credit": true}));
}

#[test]
fn flux_dev_family_why_bfl() {
    let mut a = addon("Flux style", "other", "nonCommercial", false, None);
    a["licenceName"] = json!("flux-1-dev-non-commercial-license");
    let m = made("z", "apache-2.0", "commercial", false, json!([a]));
    let (st, seq) = state(vec![asset("a", Some(m))], &["a"]);
    assert_eq!(licence_notes(&st, &seq).items[0].why, "bfl");
}

#[test]
fn unknown_licence_listed_as_check() {
    let m = made(
        "z",
        "apache-2.0",
        "commercial",
        false,
        json!([addon("Mystery", "unknown", "check", false, None)]),
    );
    let (st, seq) = state(vec![asset("a", Some(m))], &["a"]);
    let n = licence_notes(&st, &seq);
    assert_eq!(n.status.use_, Use::Check);
    assert_eq!(n.items[0].why, "unknown");
}

#[test]
fn credit_lines_for_cc_by() {
    let m = made(
        "z",
        "apache-2.0",
        "commercial",
        false,
        json!([
            addon(
                "Pixel",
                "cc-by-4.0",
                "commercial",
                true,
                Some("https://huggingface.co/org/pixel")
            ),
            addon("Local", "cc-by-4.0", "commercial", true, None)
        ]),
    );
    let (st, seq) = state(vec![asset("a", Some(m))], &["a"]);
    let n = licence_notes(&st, &seq);
    assert!(n.items.is_empty(), "commercial items are not listed");
    assert_eq!(
        n.status,
        Label {
            use_: Use::Commercial,
            credit: true
        }
    );
    assert_eq!(
        n.credits,
        vec![
            "Pixel — cc-by-4.0 — https://huggingface.co/org/pixel".to_string(),
            "Local — cc-by-4.0".to_string()
        ]
    );
}

#[test]
fn dedupes_same_item() {
    let ad = addon(
        "Inked",
        "cc-by-nc-4.0",
        "nonCommercial",
        true,
        Some("https://x/inked"),
    );
    let m = made("z", "apache-2.0", "commercial", false, json!([ad]));
    let (st, seq) = state(
        vec![asset("a", Some(m.clone())), asset("b", Some(m))],
        &["a", "b"],
    );
    let n = licence_notes(&st, &seq);
    assert_eq!(n.items.len(), 1);
    assert_eq!(n.credits.len(), 1);
}

#[test]
fn nested_sequence_counted() {
    let m = made(
        "z",
        "apache-2.0",
        "commercial",
        false,
        json!([addon("Inked", "cc-by-nc-4.0", "nonCommercial", false, None)]),
    );
    let (mut st, seq) = state(vec![asset("a", Some(m))], &[]);
    let (_, mut inner) = create_project("I", CreateProjectOpts::default());
    inner.id = "inner".into();
    inner.tracks[0].items.push(clip("ic", "a"));
    // The inner sequence nests the main one back: a cycle must not hang.
    inner.tracks[0].items.push(
        serde_json::from_value(json!({"id": "back", "type": "sequence", "start": 100, "version": 1, "sequence": seq, "in": 0, "out": 5}))
            .unwrap(),
    );
    st.sequences.insert("inner".into(), inner);
    st.sequences.get_mut(&seq).unwrap().tracks[0].items.push(
        serde_json::from_value(json!({"id": "nest", "type": "sequence", "start": 0, "version": 1, "sequence": "inner", "in": 0, "out": 5}))
            .unwrap(),
    );
    let n = licence_notes(&st, &seq);
    assert_eq!(n.status.use_, Use::NonCommercial);
    assert_eq!(n.items.len(), 1);
}

#[test]
fn asset_not_on_timeline_ignored() {
    let m = made(
        "z",
        "apache-2.0",
        "commercial",
        false,
        json!([addon("Inked", "cc-by-nc-4.0", "nonCommercial", false, None)]),
    );
    let (st, seq) = state(vec![asset("a", Some(m)), asset("b", None)], &["b"]);
    let n = licence_notes(&st, &seq);
    assert_eq!(n.status.use_, Use::Commercial);
    assert!(n.items.is_empty());
}

#[test]
fn removed_addon_still_listed_from_snapshot() {
    // The add-on is not installed anywhere in the project: the snapshot on the asset is all there is.
    let m = made(
        "z",
        "apache-2.0",
        "commercial",
        false,
        json!([addon(
            "Gone",
            "cc-by-nc-4.0",
            "nonCommercial",
            false,
            Some("https://x/gone")
        )]),
    );
    let (st, seq) = state(vec![asset("a", Some(m))], &["a"]);
    assert_eq!(licence_notes(&st, &seq).items[0].name, "Gone");
}

#[tokio::test(flavor = "multi_thread")]
async fn route_answers_with_the_notes_shape() {
    let core = common::Core::boot().await;
    let (_, seq, _) = core.with_project().await;
    let r = core
        .get(&format!("/api/render/licences?sequence={seq}"))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.json(),
        json!({"status": {"use": "commercial", "credit": false}, "items": [], "credits": []})
    );
    let r = core.get("/api/render/licences?sequence=nope").await;
    assert_eq!(r.status, 404);
    let r = core.get("/api/render/licences").await;
    assert_eq!(r.status, 200);
}

#[test]
fn malformed_made_is_skipped() {
    let good = made(
        "z",
        "apache-2.0",
        "commercial",
        false,
        json!([null, "x", {"licence": "mit"}]),
    );
    let (st, seq) = state(
        vec![
            asset("n", Some(Value::Null)),
            asset("s", Some(json!("text"))),
            asset("g", Some(good)),
        ],
        &["n", "s", "g"],
    );
    let n = licence_notes(&st, &seq);
    assert_eq!(n.status.use_, Use::Commercial);
    assert!(n.items.is_empty());
}

#[test]
fn model_licence_name_gives_bfl() {
    let mut m = made("flux", "other", "check", false, json!([]));
    m["licenceName"] = json!("flux-1-dev-non-commercial-license");
    let (st, seq) = state(vec![asset("a", Some(m))], &["a"]);
    assert_eq!(licence_notes(&st, &seq).items[0].why, "bfl");
}

#[test]
fn a_dwpose_guide_is_listed_as_non_commercial() {
    let mut m = made("z", "apache-2.0", "commercial", false, json!([]));
    m["guides"] = json!([
        {"asset": "map", "kind": "pose", "detector": "dwpose", "name": "DWPose (body, hands and face)",
            "licence": "apache-2.0 (weights); COCO-WholeBody CC BY-NC data",
            "licenceName": "COCO-WholeBody (CC BY-NC 4.0) training data",
            "label": {"use": "nonCommercial", "credit": false}},
        // A map OVS made itself (edges): nothing to say.
        {"asset": "e", "kind": "edges", "detector": null, "licence": "OVS",
            "label": {"use": "commercial", "credit": false}}
    ]);
    let (st, seq) = state(vec![asset("a", Some(m))], &["a"]);
    let n = licence_notes(&st, &seq);
    assert_eq!(n.status.use_, Use::NonCommercial);
    assert_eq!(n.items.len(), 1, "{:?}", n.items);
    assert_eq!(n.items[0].name, "DWPose (body, hands and face)");
    assert_eq!(n.items[0].why, "nc");
}
