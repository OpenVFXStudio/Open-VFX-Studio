//! Ports of the `resolveTimeline` cases of packages/render/test/graph.test.ts.
use crate::common;

use common::*;
use ovs_project::{Item, SequenceItem, TrackKind};
use ovs_render::compose::resolve::{Layer, LayerKind, LayerSource, Range, resolve_timeline};

fn r(start: i64, end: i64) -> Range {
    Range { start, end }
}

#[test]
fn is_exported_through_the_pure_subpath() {
    // TS: `@ovs/render/resolve` is the same function as the index export. In Rust the pure module is
    // `compose::resolve` and the crate root re-exports the same item.
    let a: fn(&ovs_project::State, &str, Range, &str) -> Result<Vec<Layer>, _> = resolve_timeline;
    let b: fn(&ovs_project::State, &str, Range, &str) -> Result<Vec<Layer>, _> =
        ovs_render::resolve_timeline;
    assert_eq!(a as usize, b as usize);
}

#[test]
fn emits_an_audio_layer_for_an_audio_asset_placed_on_a_video_track() {
    let (mut st, q) = setup();
    st.sequences[&q].tracks.len();
    st.sequences.get_mut(&q).unwrap().tracks[0].items.push({
        let mut c = clip("wav", 0, 60, "m1");
        if let Item::Clip(c) = &mut c {
            c.asset = "m1".into();
        }
        c
    });
    let layers = resolve_timeline(&st, &q, r(0, 60), "").unwrap();
    let got: Vec<_> = layers
        .iter()
        .map(|l| (l.item_id.as_str(), l.kind))
        .collect();
    assert_eq!(got, vec![("wav", LayerKind::Audio)]);
}

#[test]
fn resolves_paths_z_order_muting_and_range_clipping() {
    let (mut st, q) = setup();
    let seq = st.sequences.get_mut(&q).unwrap();
    seq.tracks.insert(
        1,
        track(
            "tv2",
            TrackKind::Video,
            "V2",
            false,
            vec![clip("c2", 30, 60, "a1")],
        ),
    );
    seq.tracks[0].items.push(clip("c1", 0, 90, "a1"));
    // the audio track is now index 2
    seq.tracks[2].items.push(clip("m", 0, 90, "m1"));
    seq.tracks.push(track(
        "tm",
        TrackKind::Video,
        "V3",
        true,
        vec![clip("hidden", 0, 30, "a1")],
    ));
    let layers = resolve_timeline(&st, &q, r(45, 75), "C:\\proj dir").unwrap();
    let vids: Vec<&Layer> = layers
        .iter()
        .filter(|l| l.kind == LayerKind::Video)
        .collect();
    assert_eq!(
        vids.iter().map(|l| l.item_id.as_str()).collect::<Vec<_>>(),
        ["c1", "c2"]
    );
    assert!(vids[0].z < vids[1].z);
    assert!(layers.iter().all(|l| l.item_id != "hidden"));
    let c1 = vids[0];
    assert_eq!((c1.start, c1.end), (45, 75));
    match &c1.source {
        LayerSource::File {
            file,
            asset_id,
            proxy,
            in_sec,
            ..
        } => {
            assert_eq!(file, "C:/proj dir/media/a.mp4");
            assert_eq!(asset_id, "a1");
            assert_eq!(proxy.as_deref(), Some("C:/proj dir/proxy/a.mp4"));
            assert_eq!(*in_sec, 1.5);
        }
        other => panic!("{other:?}"),
    }
    let m = layers.iter().find(|l| l.item_id == "m").unwrap();
    assert_eq!(m.kind, LayerKind::Audio);
    match &m.source {
        LayerSource::File { file, .. } => assert_eq!(file, "C:/abs/m.wav"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn resolves_nested_sequences_with_offset_and_trim() {
    let (mut st, q) = setup();
    st.sequences.insert(
        "child".into(),
        empty_seq("child", vec![clip("inner", 10, 100, "a1")]),
    );
    // child frames 20..80 appear at parent frame 100
    st.sequences.get_mut(&q).unwrap().tracks[0]
        .items
        .push(Item::Sequence(SequenceItem {
            id: "nest".into(),
            start: 100,
            version: 1,
            sequence: "child".into(),
            r#in: 20,
            out: 80,
        }));
    let layers = resolve_timeline(&st, &q, r(0, 1000), "").unwrap();
    assert_eq!(layers.len(), 1);
    let l = &layers[0];
    assert_eq!((l.start, l.end), (100, 160));
    match &l.source {
        LayerSource::File { in_sec, .. } => assert!((in_sec - 10.0 / 30.0).abs() < 1e-9),
        other => panic!("{other:?}"),
    }
}

#[test]
fn rejects_a_self_referencing_sequence_as_invalid() {
    let (mut st, q) = setup();
    st.sequences.get_mut(&q).unwrap().tracks[0]
        .items
        .push(Item::Sequence(SequenceItem {
            id: "self".into(),
            start: 0,
            version: 1,
            sequence: q.clone(),
            r#in: 0,
            out: 30,
        }));
    let e = resolve_timeline(&st, &q, r(0, 100), "").unwrap_err();
    assert_eq!(e.code(), "Invalid");
    assert!(e.to_string().starts_with("Invalid: sequence cycle"));
}

#[test]
fn rejects_nesting_deeper_than_8() {
    let (mut st, q) = setup();
    let mut prev = q.clone();
    for i in 0..10 {
        let next = format!("s{i}");
        st.sequences.insert(next.clone(), empty_seq(&next, vec![]));
        st.sequences.get_mut(&prev).unwrap().tracks[0]
            .items
            .push(Item::Sequence(SequenceItem {
                id: format!("n{i}"),
                start: 0,
                version: 1,
                sequence: next.clone(),
                r#in: 0,
                out: 30,
            }));
        prev = next;
    }
    let e = resolve_timeline(&st, &q, r(0, 100), "").unwrap_err();
    assert!(e.to_string().contains("Invalid"));
    assert!(e.to_string().contains("deeper than 8"));
}

// --- VFX spec: masks and silent clips -------------------------------------------------------------------

fn with_mask_asset(st: &mut ovs_project::State) {
    let mut m = asset(
        "k1",
        "generated/j/mask.mkv",
        ovs_project::AssetKind::Video,
        false,
        None,
    );
    m.role = Some("mask".into());
    m.of = Some("a1".into());
    m.mask_from_sec = Some(1.0);
    m.mask_to_sec = Some(3.0);
    st.project.assets.insert("k1".into(), m);
}

#[test]
fn layer_carries_mask() {
    let (mut st, q) = setup();
    with_mask_asset(&mut st);
    let mut c = clip("c1", 0, 60, "a1");
    if let Item::Clip(c) = &mut c {
        c.mask = Some(ovs_project::Mask {
            asset: "k1".into(),
            invert: true,
            feather: 4.0,
            grow: -2.0,
        });
    }
    st.sequences.get_mut(&q).unwrap().tracks[0].items.push(c);
    let layers = resolve_timeline(&st, &q, r(0, 60), "C:/proj").unwrap();
    let v = layers.iter().find(|l| l.kind == LayerKind::Video).unwrap();
    let m = v.mask.as_ref().expect("mask on the video layer");
    assert_eq!(
        (
            m.file.as_str(),
            m.asset_id.as_str(),
            m.from_sec,
            m.to_sec,
            m.invert,
            m.feather,
            m.grow
        ),
        (
            "C:/proj/generated/j/mask.mkv",
            "k1",
            1.0,
            3.0,
            true,
            4.0,
            -2.0
        )
    );
    let json = serde_json::to_value(v).unwrap();
    assert_eq!(json["mask"]["fromSec"], 1.0);
}

#[test]
fn silent_clip_has_no_audio_layer() {
    let (mut st, q) = setup();
    st.project.assets.get_mut("a1").unwrap().has_audio = true;
    let mut c = clip("c1", 0, 60, "a1");
    if let Item::Clip(c) = &mut c {
        c.audio = Some(false);
    }
    st.sequences.get_mut(&q).unwrap().tracks[0].items.push(c);
    let mut w = clip("w", 0, 60, "m1");
    if let Item::Clip(w) = &mut w {
        w.audio = Some(false);
    }
    st.sequences.get_mut(&q).unwrap().tracks[1].items.push(w);
    let layers = resolve_timeline(&st, &q, r(0, 60), "").unwrap();
    let kinds: Vec<_> = layers
        .iter()
        .map(|l| (l.item_id.as_str(), l.kind))
        .collect();
    assert_eq!(kinds, vec![("c1", LayerKind::Video)]);
}

#[test]
fn missing_mask_asset_is_invalid() {
    let (mut st, q) = setup();
    let mut c = clip("c1", 0, 60, "a1");
    if let Item::Clip(c) = &mut c {
        c.mask = Some(ovs_project::Mask {
            asset: "gone".into(),
            invert: false,
            feather: 2.0,
            grow: 0.0,
        });
    }
    st.sequences.get_mut(&q).unwrap().tracks[0].items.push(c);
    let e = resolve_timeline(&st, &q, r(0, 60), "").unwrap_err();
    assert!(e.to_string().contains("mask asset gone not found"), "{e}");
}

/// Final review C1: libvpx decodes VP9 only; a transparent PNG or ProRes 4444 keeps its own decoder.
#[test]
fn only_vp9_alpha_files_are_decoded_with_libvpx() {
    let (mut st, _) = setup();
    for (id, path) in [
        ("w", "media/cut.webm"),
        ("p", "media/logo.png"),
        ("m", "media/pro.mov"),
    ] {
        let mut a = asset(
            id,
            path,
            ovs_project::AssetKind::Video,
            false,
            Some(&format!("cache/proxies/{id}.webm")),
        );
        a.alpha = Some(true);
        st.project.assets.insert(id.into(), a);
    }
    let files = ovs_render::compose::resolve::alpha_files(&st.project, "C:/p");
    assert!(files.contains("C:/p/media/cut.webm"));
    assert!(
        !files.contains("C:/p/media/logo.png") && !files.contains("C:/p/media/pro.mov"),
        "{files:?}"
    );
    // Their alpha proxies are VP9 WebM.
    assert!(files.contains("C:/p/cache/proxies/p.webm"));
}

#[test]
fn a_speed_map_that_does_not_prepare_is_refused_never_a_panic() {
    // Keys out of order never pass the schema check, but resolve may be handed such a state.
    let (mut st, q) = setup();
    let mut c = clip("c1", 0, 60, "a1");
    if let Item::Clip(c) = &mut c {
        c.speed = Some(
            serde_json::from_value(
                serde_json::json!({"keys": [{"f": 5, "v": 1}, {"f": 2, "v": 2}]}),
            )
            .unwrap(),
        );
        (c.speed_from, c.duration) = (Some(0), Some(60));
    }
    st.sequences.get_mut(&q).unwrap().tracks[0].items.push(c);
    let e = resolve_timeline(&st, &q, r(0, 60), "").unwrap_err();
    assert_eq!(e.code(), "Invalid");
    assert!(e.to_string().contains("in order"), "{e}");
}

#[test]
fn a_sped_layer_keeps_its_prepared_map_and_reads_it_again_after_a_round_trip() {
    let (mut st, q) = setup();
    let mut c = clip("c1", 0, 60, "a1");
    if let Item::Clip(c) = &mut c {
        (c.speed, c.speed_from, c.duration) =
            (Some(ovs_project::Keyed::Num(0.5)), Some(0), Some(120));
    }
    st.sequences.get_mut(&q).unwrap().tracks[0].items.push(c);
    let layers = resolve_timeline(&st, &q, r(10, 120), "").unwrap();
    let l = &layers[0];
    // Cut 10 by the range: timeline 10 is key time 5.
    assert_eq!(l.time_map().unwrap().key_time(0.0), 5.0);
    // The cache is not part of the value: a layer read back from JSON is equal and prepares its own map.
    let back: Layer = serde_json::from_value(serde_json::to_value(l).unwrap()).unwrap();
    assert_eq!(&back, l);
    assert_eq!(back.time_map().unwrap().key_time(4.0), 7.0);
}
