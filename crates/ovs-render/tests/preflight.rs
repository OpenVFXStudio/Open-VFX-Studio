//! Ports of packages/render/test/preflight.test.ts.
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use common::*;
use ovs_project::{AssetKind, State};
use ovs_render::preflight::{PreflightError, PreflightWarning, preflight};

static N: AtomicU32 = AtomicU32::new(0);

fn setup() -> (PathBuf, State, String) {
    let dir = std::env::temp_dir().join(format!(
        "ovs-pf-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let have = dir.join("have.mp4");
    std::fs::write(&have, "x").unwrap();
    let (mut st, q) = setup_project();
    let p = |x: &Path| x.to_string_lossy().replace('\\', "/");
    st.project.assets.insert(
        "ok".into(),
        asset("ok", &p(&have), AssetKind::Video, false, None),
    );
    st.project.assets.insert(
        "gone".into(),
        asset(
            "gone",
            &p(&dir.join("nope.mp4")),
            AssetKind::Video,
            false,
            None,
        ),
    );
    (dir, st, q)
}

fn setup_project() -> (State, String) {
    let (mut st, q) = common::setup();
    st.project.assets.clear();
    (st, q)
}

fn push(st: &mut State, q: &str, items: Vec<ovs_project::Item>) {
    st.sequences.get_mut(q).unwrap().tracks[0]
        .items
        .extend(items);
}

#[test]
fn lists_missing_asset_ids() {
    let (dir, mut st, q) = setup();
    push(
        &mut st,
        &q,
        vec![
            clip("c1", 0, 30, "ok"),
            clip("c2", 30, 30, "gone"),
            clip("c3", 60, 30, "gone"),
            clip("c4", 90, 30, "undefined-asset"),
        ],
    );
    let r = preflight(&st, &q, "");
    assert_eq!(
        r.errors,
        vec![PreflightError::MissingMedia {
            assets: vec!["gone".into(), "undefined-asset".into()]
        }]
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn reports_an_empty_timeline() {
    let (dir, st, q) = setup();
    assert_eq!(
        preflight(&st, &q, "").errors,
        vec![PreflightError::EmptyTimeline]
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn warns_about_gaps_on_the_video_tracks() {
    let (dir, mut st, q) = setup();
    push(
        &mut st,
        &q,
        vec![clip("c1", 10, 30, "ok"), clip("c2", 60, 30, "ok")],
    );
    let r = preflight(&st, &q, "");
    assert!(r.errors.is_empty());
    assert_eq!(
        r.warnings,
        vec![
            PreflightWarning::Gap { at: 0, frames: 10 },
            PreflightWarning::Gap { at: 40, frames: 20 }
        ]
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn resolves_relative_asset_paths_against_project_dir() {
    let (dir, mut st, q) = setup();
    st.project.assets.get_mut("ok").unwrap().path = "have.mp4".into();
    push(&mut st, &q, vec![clip("c1", 0, 30, "ok")]);
    let d = dir.to_string_lossy().to_string();
    assert!(preflight(&st, &q, &d).errors.is_empty());
    let other = dir.join("other").to_string_lossy().to_string();
    match &preflight(&st, &q, &other).errors[0] {
        PreflightError::MissingMedia { assets } => assert_eq!(assets, &vec!["ok".to_string()]),
        e => panic!("{e:?}"),
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn serializes_like_the_typescript_result() {
    let (dir, st, q) = setup();
    let v = serde_json::to_value(preflight(&st, &q, "")).unwrap();
    assert_eq!(
        v,
        serde_json::json!({ "errors": [{ "code": "EmptyTimeline" }], "warnings": [] })
    );
    std::fs::remove_dir_all(dir).ok();
}
