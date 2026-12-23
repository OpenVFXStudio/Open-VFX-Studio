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
fn a_sound_track_silenced_by_solo_needs_no_media_a_picture_track_still_does() {
    let (dir, mut st, q) = setup();
    push(&mut st, &q, vec![clip("c1", 0, 30, "ok")]);
    let s = st.sequences.get_mut(&q).unwrap();
    s.tracks[1].items.push(clip("a1", 0, 60, "gone"));
    assert_eq!(preflight(&st, &q, "").errors.len(), 1);
    st.sequences.get_mut(&q).unwrap().tracks[0].solo = true;
    let r = preflight(&st, &q, "");
    assert_eq!(r.errors, vec![]);
    // The length does not change with solo: the picture still ends before the silenced sound does.
    assert_eq!(
        r.warnings,
        vec![PreflightWarning::Gap { at: 30, frames: 30 }]
    );
    push(&mut st, &q, vec![clip("c2", 30, 30, "gone")]);
    let s = st.sequences.get_mut(&q).unwrap();
    s.tracks[0].solo = false;
    s.tracks[1].solo = true;
    s.tracks[1].items.clear();
    assert_eq!(preflight(&st, &q, "").errors.len(), 1);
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

/// `item` with page effects at these paths, on or off.
fn with_pages(item: ovs_project::Item, pages: &[(&str, bool)]) -> ovs_project::Item {
    let ovs_project::Item::Clip(mut c) = item else {
        unreachable!()
    };
    c.effects = Some(
        pages
            .iter()
            .enumerate()
            .map(|(i, (p, on))| {
                serde_json::from_value(
                    serde_json::json!({"id": format!("e{i}"), "effect": p, "on": on, "settings": {}}),
                )
                .unwrap()
            })
            .collect(),
    );
    ovs_project::Item::Clip(c)
}

/// A render whose page effect's file is gone is refused before it starts, naming the page; one that is off is not
/// read. A folder effect counts when its `index.html` is there.
#[test]
fn a_page_effect_whose_file_is_gone_is_refused() {
    let (dir, mut st, q) = setup();
    let fx = dir.join("effects");
    std::fs::create_dir_all(fx.join("빛 glow")).unwrap();
    std::fs::write(fx.join("비네트 vignette.html"), "<p></p>").unwrap();
    std::fs::write(fx.join("빛 glow").join("index.html"), "<p></p>").unwrap();
    push(
        &mut st,
        &q,
        vec![
            with_pages(
                clip("c1", 0, 30, "ok"),
                &[
                    ("effects/비네트 vignette.html", true),
                    ("effects/빛 glow", true),
                    ("effects/off.html", false),
                ],
            ),
            with_pages(clip("c2", 30, 30, "ok"), &[("effects/gone.html", true)]),
        ],
    );
    let d = dir.to_string_lossy().to_string();
    let r = preflight(&st, &q, &d);
    assert_eq!(
        r.errors,
        vec![PreflightError::MissingEffect {
            path: "effects/gone.html".into()
        }]
    );
    assert_eq!(
        serde_json::to_value(&r.errors[0]).unwrap(),
        serde_json::json!({"code": "MissingEffect", "path": "effects/gone.html"})
    );
    assert_eq!(
        r.errors[0].to_string(),
        "the effect page effects/gone.html is missing"
    );
    std::fs::remove_dir_all(dir).ok();
}

/// Effects go on pictures: a page effect on a sound clip is refused by the clip's id.
#[test]
fn a_page_effect_on_a_sound_clip_is_refused() {
    let (dir, mut st, q) = setup();
    std::fs::create_dir_all(dir.join("effects")).unwrap();
    std::fs::write(dir.join("effects").join("v.html"), "<p></p>").unwrap();
    let tone = dir.join("tone.wav");
    std::fs::write(&tone, "x").unwrap();
    st.project.assets.insert(
        "tone".into(),
        asset(
            "tone",
            &tone.to_string_lossy().replace('\\', "/"),
            AssetKind::Audio,
            true,
            None,
        ),
    );
    push(
        &mut st,
        &q,
        vec![with_pages(
            clip("s1", 0, 30, "tone"),
            &[("effects/v.html", true)],
        )],
    );
    let d = dir.to_string_lossy().to_string();
    let r = preflight(&st, &q, &d);
    assert_eq!(
        r.errors,
        vec![PreflightError::EffectOnSound { item: "s1".into() }]
    );
    assert_eq!(
        r.errors[0].to_string(),
        "the clip s1 is sound only: effects go on video and image clips"
    );
    std::fs::remove_dir_all(dir).ok();
}

/// A blur or an adjustment clip over nothing is still black; a hidden track shows nothing.
#[test]
fn a_gap_is_where_no_picture_lies() {
    let (dir, mut st, q) = setup();
    push(
        &mut st,
        &q,
        vec![clip("c1", 5, 25, "ok"), clip("c2", 40, 10, "ok")],
    );
    let s = st.sequences.get_mut(&q).unwrap();
    assert_eq!(ovs_project::black_gaps(s), [(0, 5), (30, 40)]);
    let grade: ovs_project::Item = ovs_project::parse_json(
        serde_json::json!({"id": "g", "type": "adjustment", "start": 0, "version": 1,
        "duration": 60, "transform": ovs_project::DEFAULT_TRANSFORM}),
    )
    .unwrap();
    let mut over = s.tracks[0].clone();
    over.items = vec![grade];
    s.tracks.push(over);
    assert_eq!(ovs_project::black_gaps(s), [(0, 5), (30, 40), (50, 60)]);
    s.tracks[0].muted = true;
    assert_eq!(ovs_project::black_gaps(s), [(0, 60)]);
    std::fs::remove_dir_all(dir).ok();
}
