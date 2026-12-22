//! Port of packages/project/test/otio.test.ts (7 cases).
use std::collections::HashMap;

use ovs_project::{
    CreateProjectOpts, Item, OtioOptions, Sequence, State, create_project, file_url, parse_json,
    to_otio,
};
use serde_json::{Value, json};

const T: fn() -> Value = || json!({ "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 });

struct Setup {
    state: State,
    seq: String,
    v1: usize,
    a1: usize,
    cc: usize,
}

fn setup() -> Setup {
    let (mut project, sequence) = create_project("Demo", CreateProjectOpts::default());
    project.assets.insert(
        "a".into(),
        parse_json(json!({ "id": "a", "path": "media/a.mp4", "kind": "video", "durationFrames": 300, "srcFps": 30,
            "width": 1920, "height": 1080, "hasAudio": true, "vfr": false, "proxy": null, "meta": {} }))
        .unwrap(),
    );
    let seq = sequence.id.clone();
    Setup {
        state: State::new(project, vec![sequence]),
        seq,
        v1: 0,
        a1: 1,
        cc: 2,
    }
}

impl Setup {
    fn push(&mut self, track: usize, items: Vec<Value>) {
        let t = &mut self.state.sequences.get_mut(&self.seq).unwrap().tracks[track];
        for i in items {
            t.items.push(parse_json::<Item>(i).unwrap());
        }
    }
    fn clear(&mut self, track: usize) {
        self.state.sequences.get_mut(&self.seq).unwrap().tracks[track]
            .items
            .clear();
    }
    fn otio(
        &self,
        scene_files: &[(&str, &str)],
        project_dir: Option<&str>,
    ) -> Result<Value, String> {
        let opts = OtioOptions {
            scene_files: scene_files
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<HashMap<_, _>>(),
            project_dir: project_dir.map(str::to_string),
        };
        to_otio(&self.state, &self.seq, &opts).map_err(|e| e.0)
    }
}

fn clip(id: &str, start: i64, i: i64, o: i64) -> Value {
    json!({ "id": id, "type": "clip", "start": start, "version": 1, "asset": "a", "in": i, "out": o, "volumeDb": 0, "transform": T() })
}

fn inner(items: Vec<Value>) -> Sequence {
    parse_json(json!({ "id": "q2", "name": "Inner", "tracks": [{ "id": "ti", "kind": "video", "name": "V1", "muted": false, "items": items }], "markers": [], "comments": [] }))
        .unwrap()
}

/// Minimal OTIO shape check: every object has OTIO_SCHEMA and the keys its schema requires.
fn check_shape(o: &Value, path: &str) {
    let schema = o["OTIO_SCHEMA"]
        .as_str()
        .unwrap_or_else(|| panic!("{path}: OTIO_SCHEMA"));
    let req: &[&str] = match schema {
        "Timeline.1" => &["name", "tracks", "metadata"],
        "Stack.1" => &[
            "name",
            "children",
            "markers",
            "metadata",
            "source_range",
            "effects",
            "enabled",
        ],
        "Track.1" => &[
            "name",
            "kind",
            "children",
            "metadata",
            "source_range",
            "effects",
            "enabled",
        ],
        "Clip.1" => &[
            "name",
            "source_range",
            "media_reference",
            "metadata",
            "effects",
            "markers",
            "enabled",
        ],
        "Gap.1" => &["source_range", "metadata", "effects", "markers", "enabled"],
        "ExternalReference.1" => &["target_url", "metadata"],
        "RationalTime.1" => &["rate", "value"],
        "TimeRange.1" => &["start_time", "duration"],
        "Marker.2" => &["name", "marked_range", "color", "metadata"],
        "LinearTimeWarp.1" => &["name", "effect_name", "time_scalar", "metadata"],
        other => panic!("{path}: unknown schema {other}"),
    };
    for k in req {
        assert!(o.get(*k).is_some(), "{path}.{k}");
    }
    for (k, v) in o.as_object().unwrap() {
        match v {
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    if x.is_object() {
                        check_shape(x, &format!("{path}.{k}[{i}]"));
                    }
                }
            }
            Value::Object(m) if m.contains_key("OTIO_SCHEMA") => {
                check_shape(v, &format!("{path}.{k}"))
            }
            _ => {}
        }
    }
}

#[test]
fn start_30_in_10_out_40_becomes_gap_30_then_clip_start_10_dur_30_at_rate_30() {
    let mut s = setup();
    s.push(s.v1, vec![clip("c1", 30, 10, 40)]);
    let t = s.otio(&[], Some("C:/proj")).unwrap();
    assert_eq!(t["OTIO_SCHEMA"], "Timeline.1");
    assert_eq!(t["tracks"]["OTIO_SCHEMA"], "Stack.1");
    let track = &t["tracks"]["children"][0];
    assert_eq!(track["OTIO_SCHEMA"], "Track.1");
    assert_eq!(track["kind"], "Video");
    assert_eq!(track["children"][0]["OTIO_SCHEMA"], "Gap.1");
    assert_eq!(
        track["children"][0]["source_range"]["duration"]["value"],
        30
    );
    let c = &track["children"][1];
    assert_eq!(c["OTIO_SCHEMA"], "Clip.1");
    assert_eq!(c["source_range"]["start_time"]["value"], 10);
    assert_eq!(c["source_range"]["duration"]["value"], 30);
    assert_eq!(c["source_range"]["duration"]["rate"], 30);
    assert_eq!(c["media_reference"]["OTIO_SCHEMA"], "ExternalReference.1");
    assert_eq!(
        c["media_reference"]["target_url"],
        "file:///C:/proj/media/a.mp4"
    );
    check_shape(&t, "root");
}

#[test]
fn a_constant_speed_is_a_linear_time_warp_over_in_duration_a_ramp_keeps_its_fields_in_metadata_ovs()
{
    let mut s = setup();
    let ramp = json!({"keys": [{"f": 0, "v": 1}, {"f": 20, "v": 0.5}]});
    let mut c1 = clip("c1", 0, 10, 40);
    c1["speed"] = json!(0.5);
    c1["speedFrom"] = json!(10);
    c1["duration"] = json!(60);
    let mut c2 = clip("c2", 60, 0, 30);
    c2["speed"] = ramp.clone();
    c2["speedFrom"] = json!(0);
    c2["speedCut"] = json!(3);
    c2["duration"] = json!(40);
    s.push(s.v1, vec![c1, c2]);
    let t = s.otio(&[], None).unwrap();
    let kids = &t["tracks"]["children"][0]["children"];
    let (c1, c2) = (&kids[0], &kids[1]);
    assert_eq!(c1["source_range"]["start_time"]["value"], 10);
    assert_eq!(c1["source_range"]["duration"]["value"], 60);
    assert_eq!(
        c1["effects"],
        json!([{"OTIO_SCHEMA": "LinearTimeWarp.1", "name": "", "effect_name": "LinearTimeWarp", "time_scalar": 0.5,
            "metadata": {}}])
    );
    assert_eq!(c1["metadata"]["ovs"], json!({"item": "c1", "volumeDb": 0}));
    assert_eq!(c2["source_range"]["start_time"]["value"], 0);
    assert_eq!(c2["source_range"]["duration"]["value"], 40);
    assert_eq!(c2["effects"], json!([]));
    assert_eq!(
        c2["metadata"]["ovs"],
        json!({"item": "c2", "volumeDb": 0, "speed": ramp, "speedFrom": 0, "speedCut": 3})
    );
    check_shape(&t, "root");
}

#[test]
fn adjacent_clips_have_no_gap_audio_track_is_audio_caption_track_is_not_a_track() {
    let mut s = setup();
    s.push(s.v1, vec![clip("c1", 0, 0, 30), clip("c2", 30, 0, 30)]);
    s.push(s.a1, vec![clip("c3", 0, 0, 60)]);
    let t = s.otio(&[], None).unwrap();
    let kids = t["tracks"]["children"].as_array().unwrap();
    assert_eq!(kids.len(), 2);
    let schemas: Vec<&str> = kids[0]["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["OTIO_SCHEMA"].as_str().unwrap())
        .collect();
    assert_eq!(schemas, vec!["Clip.1", "Clip.1"]);
    assert_eq!(kids[1]["kind"], "Audio");
}

#[test]
fn captions_and_markers_become_markers_scenes_use_the_rendered_file_nested_sequences_become_stacks()
{
    let mut s = setup();
    s.push(
        s.cc,
        vec![json!({ "id": "cap", "type": "caption", "start": 15, "version": 1, "duration": 45, "text": "Hello", "style": "default" })],
    );
    s.state.sequences.get_mut(&s.seq).unwrap().markers.push(
        parse_json(json!({ "id": "m", "at": 5, "label": "Intro", "kind": "chapter" })).unwrap(),
    );
    s.push(
        s.v1,
        vec![
            json!({ "id": "s1", "type": "scene", "start": 0, "version": 1, "src": "scenes/title.tsx", "duration": 60, "props": {}, "transform": T() }),
            json!({ "id": "n1", "type": "sequence", "start": 60, "version": 1, "sequence": "q2", "in": 0, "out": 20 }),
        ],
    );
    s.state
        .sequences
        .insert("q2".into(), inner(vec![clip("ic", 0, 0, 20)]));
    let t = s.otio(&[("s1", "C:/p/cache/scenes/x.mov")], None).unwrap();
    let markers: Vec<(String, i64, i64)> = t["tracks"]["markers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["name"].as_str().unwrap().into(),
                m["marked_range"]["start_time"]["value"].as_i64().unwrap(),
                m["marked_range"]["duration"]["value"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        markers,
        vec![("Intro".into(), 5, 0), ("Hello".into(), 15, 45)]
    );
    let kids = &t["tracks"]["children"][0]["children"];
    assert_eq!(
        kids[0]["media_reference"]["target_url"],
        "file:///C:/p/cache/scenes/x.mov"
    );
    assert_eq!(kids[1]["OTIO_SCHEMA"], "Stack.1");
    assert_eq!(kids[1]["source_range"]["duration"]["value"], 20);
    assert_eq!(
        kids[1]["children"][0]["children"][0]["OTIO_SCHEMA"],
        "Clip.1"
    );
    check_shape(&t, "root");
}

#[test]
fn a_track_s_and_a_marker_s_own_fields_and_a_link_ride_in_metadata_ovs_only_when_set() {
    let mut s = setup();
    let mut c = clip("c1", 0, 0, 30);
    c["link"] = json!("L");
    s.push(s.v1, vec![c, clip("c2", 30, 0, 30)]);
    let seq = s.state.sequences.get_mut(&s.seq).unwrap();
    let t = &mut seq.tracks[0];
    (t.locked, t.solo, t.ripple, t.height) = (true, true, false, Some(60));
    (t.color, t.group) = (Some("#112233".into()), Some("Talk".into()));
    seq.markers.push(
        parse_json(
            json!({ "id": "m", "at": 5, "label": "x", "kind": "marker", "color": "#00ff00" }),
        )
        .unwrap(),
    );
    seq.markers
        .push(parse_json(json!({ "id": "n", "at": 6, "label": "y", "kind": "marker" })).unwrap());
    let (v1, a1) = (seq.tracks[0].id.clone(), seq.tracks[1].id.clone());
    let t = s.otio(&[], None).unwrap();
    let tracks = &t["tracks"]["children"];
    assert_eq!(
        tracks[0]["metadata"]["ovs"],
        json!({ "track": v1, "locked": true, "solo": true, "ripple": false, "height": 60, "color": "#112233", "group": "Talk" })
    );
    assert_eq!(tracks[1]["metadata"]["ovs"], json!({ "track": a1 }));
    let kids = &tracks[0]["children"];
    assert_eq!(kids[0]["metadata"]["ovs"]["link"], "L");
    assert_eq!(kids[1]["metadata"]["ovs"].get("link"), None);
    let markers = &t["tracks"]["markers"];
    assert_eq!(
        markers[0]["metadata"]["ovs"],
        json!({ "kind": "marker", "color": "#00ff00" })
    );
    assert_eq!(markers[1]["metadata"]["ovs"], json!({ "kind": "marker" }));
    check_shape(&t, "root");
}

#[test]
fn throws_for_a_scene_without_a_rendered_file_and_for_a_self_containing_sequence() {
    let mut s = setup();
    s.push(
        s.v1,
        vec![json!({ "id": "s1", "type": "scene", "start": 0, "version": 1, "src": "scenes/t.tsx", "duration": 10, "props": {}, "transform": T() })],
    );
    assert!(s.otio(&[], None).unwrap_err().contains("rendered file"));
    s.clear(s.v1);
    let seq = s.seq.clone();
    s.push(
        s.v1,
        vec![json!({ "id": "n", "type": "sequence", "start": 0, "version": 1, "sequence": seq, "in": 0, "out": 5 })],
    );
    assert!(s.otio(&[], None).unwrap_err().contains("contains itself"));
}

#[test]
fn nested_sequence_with_in_gt_0_keeps_source_range_and_a_gap_follows_a_nested_stack() {
    let mut s = setup();
    s.state
        .sequences
        .insert("q2".into(), inner(vec![clip("ic", 0, 0, 100)]));
    s.push(
        s.v1,
        vec![
            json!({ "id": "n1", "type": "sequence", "start": 0, "version": 1, "sequence": "q2", "in": 20, "out": 50 }),
            clip("c2", 40, 0, 10),
        ],
    );
    let t = s.otio(&[], None).unwrap();
    let kids = t["tracks"]["children"][0]["children"].as_array().unwrap();
    let schemas: Vec<&str> = kids
        .iter()
        .map(|k| k["OTIO_SCHEMA"].as_str().unwrap())
        .collect();
    assert_eq!(schemas, vec!["Stack.1", "Gap.1", "Clip.1"]);
    assert_eq!(
        (
            &kids[0]["source_range"]["start_time"]["value"],
            &kids[0]["source_range"]["duration"]["value"]
        ),
        (&json!(20), &json!(30))
    );
    assert_eq!(kids[1]["source_range"]["duration"]["value"], 10);
    check_shape(&t, "root");
}

#[test]
fn throws_on_overlapping_items_and_on_a_clip_out_beyond_its_asset() {
    let mut s = setup();
    s.push(s.v1, vec![clip("c1", 0, 0, 30), clip("c2", 20, 0, 30)]);
    assert!(s.otio(&[], None).unwrap_err().contains("overlap"));
    s.clear(s.v1);
    s.push(s.v1, vec![clip("c3", 0, 0, 301)]);
    assert!(s.otio(&[], None).unwrap_err().contains("exceeds asset"));
}

// --- Rust-only: fileUrl matches the TS encodeURI-based output -------------------------------------------------

#[test]
fn file_url_encodes_like_encode_uri_with_question_mark_and_hash_escaped() {
    assert_eq!(
        file_url("C:\\내 영상\\a b#1?.mp4"),
        "file:///C:/%EB%82%B4%20%EC%98%81%EC%83%81/a%20b%231%3F.mp4"
    );
    assert_eq!(file_url("/home/u/x (1).mov"), "file:///home/u/x%20(1).mov");
    assert_eq!(
        file_url("\\\\server\\share\\a.mp4"),
        "file://server/share/a.mp4"
    );
    assert_eq!(
        file_url("https://example.com/a b.mp4"),
        "https://example.com/a b.mp4"
    );
    assert_eq!(file_url("C:/100%.mp4"), "file:///C:/100%25.mp4");
}
