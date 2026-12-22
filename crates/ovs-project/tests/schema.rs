//! Port of packages/project/test/schema.test.ts plus serde-mirror checks (round-trip of TS-written JSON).
use ovs_project::{
    CreateProjectOpts, Item, Project, Sequence, TrackKind, create_project, new_id, parse_json,
    schema_version, validate_id,
};
use serde_json::{Value, json};

// --- createProject -------------------------------------------------------------------------------------

#[test]
fn builds_a_default_project_with_one_sequence_and_three_tracks() {
    let (project, sequence) = create_project("Demo", CreateProjectOpts::default());
    assert_eq!(project.fps, 30.0);
    assert_eq!(project.width, 1920);
    assert_eq!(project.height, 1080);
    assert_eq!(project.sample_rate, 48000);
    assert_eq!(project.main_sequence, sequence.id);
    assert_eq!(project.sequence_ids, vec![sequence.id.clone()]);
    let tracks: Vec<(&str, TrackKind)> = sequence
        .tracks
        .iter()
        .map(|t| (t.name.as_str(), t.kind))
        .collect();
    assert_eq!(
        tracks,
        vec![
            ("V1", TrackKind::Video),
            ("A1", TrackKind::Audio),
            ("CC", TrackKind::Caption)
        ]
    );
    let p: Project = parse_json(serde_json::to_value(&project).unwrap()).unwrap();
    assert_eq!(p, project);
    let s: Sequence = parse_json(serde_json::to_value(&sequence).unwrap()).unwrap();
    assert_eq!(s, sequence);
}

#[test]
fn honours_overrides() {
    let (project, _) = create_project(
        "X",
        CreateProjectOpts {
            fps: Some(24.0),
            width: Some(1280),
            height: Some(720),
        },
    );
    assert_eq!(
        (project.fps, project.width, project.height),
        (24.0, 1280, 720)
    );
}

// --- schema validation ---------------------------------------------------------------------------------

#[test]
fn rejects_a_clip_with_out_lte_in() {
    let (_, sequence) = create_project("Demo", CreateProjectOpts::default());
    let clip = json!({
        "type": "clip", "id": "c1", "start": 0, "version": 1, "asset": "a1",
        "in": 10, "out": 10, "volumeDb": 0,
        "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 },
    });
    let mut bad = serde_json::to_value(&sequence).unwrap();
    bad["tracks"][0]["items"] = json!([clip]);
    assert!(parse_json::<Sequence>(bad.clone()).is_err());
    let mut good = bad;
    good["tracks"][0]["items"][0]["out"] = json!(11);
    assert!(parse_json::<Sequence>(good).is_ok());
}

// --- itemEnd -------------------------------------------------------------------------------------------

#[test]
fn computes_clip_and_scene_ends() {
    let t = json!({ "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 });
    let clip: Item = parse_json(json!({ "type": "clip", "id": "c", "start": 10, "version": 1, "asset": "a", "in": 5, "out": 20, "volumeDb": 0, "transform": t })).unwrap();
    let scene: Item = parse_json(json!({ "type": "scene", "id": "s", "start": 10, "version": 1, "src": "scenes/x.tsx", "duration": 30, "props": {}, "transform": t })).unwrap();
    assert_eq!(clip.end(), 25);
    assert_eq!(scene.end(), 40);
}

// --- newId ---------------------------------------------------------------------------------------------

#[test]
fn is_prefix_plus_8_base36_chars() {
    let id = new_id("c");
    assert_eq!(id.len(), 9);
    assert!(id.starts_with('c'));
    assert!(
        id[1..]
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch.is_ascii_lowercase()),
        "{id}"
    );
    assert_ne!(new_id("c"), new_id("c"));
}

// --- Rust-side extras: serde mirror of schema.ts -------------------------------------------------------

/// A project + sequence exactly as the TS core writes them (JSON.stringify output).
fn ts_project() -> Value {
    json!({"schema":1,"id":"p1","name":"Demo","fps":29.97,"width":1920,"height":1080,"sampleRate":48000,
        "mainSequence":"q1","sequenceIds":["q1"],
        "assets":{"a1":{"id":"a1","path":"media/a 1.mp4","kind":"video","durationFrames":300,"srcFps":30,"width":1920,
            "height":1080,"hasAudio":true,"vfr":false,"proxy":null,"meta":{"codec":"h264","nested":{"k":[1,2.5]}}},
            "a2":{"id":"a2","path":"x.png","kind":"image","durationFrames":0,"srcFps":null,"width":null,"height":null,
            "hasAudio":false,"vfr":false,"proxy":"cache/a2.png","missing":true,"meta":{}}},
        "settings":{"loudnessLufs":-14}})
}

fn ts_sequence() -> Value {
    json!({"id":"q1","name":"Main","tracks":[
        {"id":"t1","kind":"video","name":"V1","muted":false,"items":[
            {"id":"c1","start":0,"version":3,"type":"clip","asset":"a1","in":0,"out":30,"volumeDb":-3.5,
             "transform":{"x":0,"y":0,"scale":1,"rotation":0,"opacity":0.5}},
            {"id":"s1","start":30,"version":1,"type":"scene","src":"scenes/a.tsx","duration":60,"props":{"title":"hi","n":1},
             "transform":{"x":10,"y":-20,"scale":1.25,"rotation":90,"opacity":1}},
            {"id":"n1","start":90,"version":1,"type":"sequence","sequence":"q2","in":0,"out":10}]},
        {"id":"t2","kind":"caption","name":"CC","muted":true,"items":[
            {"id":"k1","start":0,"version":1,"type":"caption","duration":30,"text":"hello","style":"bold"}]}],
        "markers":[{"id":"m1","at":5,"label":"intro","kind":"chapter"}],
        "comments":[{"id":"cm1","at":10,"region":{"x":0.1,"y":0.2,"w":0.3,"h":0.4},"drawing":"M0 0L1 1","itemIds":["c1"],
            "text":"tighten","screenshot":"cache/comments/cm1.png","author":"josh","status":"pending","resolution":null,
            "createdAt":"2026-12-06T00:00:00.000Z"}]})
}

#[test]
fn ts_written_project_and_sequence_round_trip_exactly() {
    for v in [ts_project(), ts_sequence()] {
        let text = if v.get("schema").is_some() {
            serde_json::to_string(&parse_json::<Project>(v.clone()).unwrap()).unwrap()
        } else {
            serde_json::to_string(&parse_json::<Sequence>(v.clone()).unwrap()).unwrap()
        };
        let back: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back, v);
        // integers TS writes as 1 come back as 1, never 1.0
        assert!(!text.contains(".0,") && !text.contains(".0}"), "{text}");
    }
}

#[test]
fn unknown_fields_are_stripped_like_zod() {
    let mut p = ts_project();
    p["extra"] = json!(1);
    p["settings"]["extra"] = json!(2);
    p["assets"]["a1"]["extra"] = json!(3);
    let back = serde_json::to_value(parse_json::<Project>(p).unwrap()).unwrap();
    assert_eq!(back, ts_project());
    let mut s = ts_sequence();
    s["extra"] = json!(1);
    s["tracks"][0]["items"][0]["extra"] = json!(1);
    s["tracks"][0]["items"][0]["transform"]["extra"] = json!(1);
    s["markers"][0]["extra"] = json!(1);
    s["comments"][0]["region"]["extra"] = json!(1);
    let back = serde_json::to_value(parse_json::<Sequence>(s).unwrap()).unwrap();
    assert_eq!(back, ts_sequence());
}

#[test]
fn nullable_fields_are_required_and_optional_fields_are_not() {
    let mut p = ts_project();
    p["assets"]["a1"].as_object_mut().unwrap().remove("proxy");
    assert!(
        parse_json::<Project>(p).is_err(),
        "proxy is nullable, not optional"
    );
    let mut s = ts_sequence();
    s["comments"][0]
        .as_object_mut()
        .unwrap()
        .remove("resolution");
    assert!(
        parse_json::<Sequence>(s).is_err(),
        "resolution is nullable, not optional"
    );
    // missing is optional and stays absent
    let p: Project = parse_json(ts_project()).unwrap();
    assert_eq!(p.assets["a1"].missing, None);
    assert!(
        serde_json::to_value(&p).unwrap()["assets"]["a1"]
            .get("missing")
            .is_none()
    );
}

#[test]
fn caption_style_defaults_to_default() {
    let k: Item = parse_json(
        json!({"id":"k","start":0,"version":1,"type":"caption","duration":3,"text":"x"}),
    )
    .unwrap();
    assert_eq!(serde_json::to_value(&k).unwrap()["style"], json!("default"));
}

#[test]
fn integer_fields_accept_integral_floats_and_reject_fractions() {
    let ok: Item = parse_json(
        json!({"id":"k","start":5.0,"version":1,"type":"caption","duration":3,"text":"x"}),
    )
    .unwrap();
    assert_eq!(ok.start(), 5);
    assert!(
        parse_json::<Item>(
            json!({"id":"k","start":5.5,"version":1,"type":"caption","duration":3,"text":"x"})
        )
        .is_err()
    );
}

#[test]
fn schema_constraints_match_zod() {
    let base = json!({"id":"k","start":0,"version":1,"type":"caption","duration":3,"text":"x"});
    let bad = |k: &str, v: Value| {
        let mut b = base.clone();
        b[k] = v;
        b
    };
    assert!(parse_json::<Item>(bad("start", json!(-1))).is_err());
    assert!(parse_json::<Item>(bad("version", json!(0))).is_err());
    assert!(parse_json::<Item>(bad("duration", json!(0))).is_err());
    assert!(parse_json::<Item>(bad("id", json!("a/b"))).is_err());
    assert!(parse_json::<Item>(bad("type", json!("banana"))).is_err());
    // This OVS reads schema 1, 2 and 3 (see schema_version), nothing else.
    for (v, ok) in [(1, true), (2, true), (3, true), (0, false), (4, false)] {
        let mut p = ts_project();
        p["schema"] = json!(v);
        assert_eq!(parse_json::<Project>(p).is_ok(), ok, "schema {v}");
    }
    let mut p = ts_project();
    p["fps"] = json!(0);
    assert!(parse_json::<Project>(p).is_err());
    let mut s = ts_sequence();
    s["tracks"][0]["items"][0]["transform"]["opacity"] = json!(1.5);
    assert!(parse_json::<Sequence>(s).is_err());
}

#[test]
fn validate_id_matches_the_i5_pattern() {
    for ok in ["a", "Z_9-z", &"x".repeat(64)] {
        assert!(validate_id(ok), "{ok}");
    }
    for bad in [
        "",
        "..\\..\\x",
        "../x",
        "a/b",
        "a b",
        ".",
        "..",
        &"x".repeat(65),
        "a:b",
        "é",
    ] {
        assert!(!validate_id(bad), "{bad}");
    }
}

#[test]
fn optional_fields_reject_null_like_zod() {
    let mut p = ts_project();
    p["assets"]["a2"]["missing"] = Value::Null;
    assert!(
        parse_json::<Project>(p).is_err(),
        "missing is .optional(), not .nullable()"
    );
    let mut p = ts_project();
    p["assets"]["a2"]["missing"] = json!(false);
    assert_eq!(
        parse_json::<Project>(p).unwrap().assets["a2"].missing,
        Some(false)
    );
    // style has a default for an absent key only; null is rejected like zod
    assert!(parse_json::<Item>(json!({"id":"k","start":0,"version":1,"type":"caption","duration":3,"text":"x","style":null})).is_err());
}

// --- look pins (3b) ---------------------------------------------------------------------------------------

#[test]
fn a_project_without_look_pins_loads_and_saves_unchanged() {
    let (project, _) = create_project("Demo", CreateProjectOpts::default());
    let v = serde_json::to_value(&project).unwrap();
    assert!(v.get("lookPins").is_none());
    let p: Project = parse_json(v.clone()).unwrap();
    assert!(p.look_pins.is_empty());
    assert_eq!(serde_json::to_value(&p).unwrap(), v);
    // An explicitly empty map is also written back as absent.
    let mut with_empty = v.clone();
    with_empty["lookPins"] = json!({});
    let q: Project = parse_json(with_empty).unwrap();
    assert_eq!(serde_json::to_value(&q).unwrap(), v);
}

#[test]
fn look_pins_round_trip_and_keep_their_order() {
    let (project, _) = create_project("Demo", CreateProjectOpts::default());
    let mut v = serde_json::to_value(&project).unwrap();
    v["lookPins"] = json!({
        "zeta": { "version": 2, "familyVersion": "1.0.0", "variants": { "unet": "fp8", "text": "q4" } },
        "alpha": { "version": 1 },
    });
    let p: Project = parse_json(v.clone()).unwrap();
    assert_eq!(p.look_pins.len(), 2);
    assert_eq!(
        serde_json::to_string(&p).unwrap(),
        serde_json::to_string(&v).unwrap()
    );
    let mut bad = v.clone();
    bad["lookPins"]["zeta"]["version"] = json!(0);
    assert!(parse_json::<Project>(bad).is_err());
}

// --- technique pins (3c) ----------------------------------------------------------------------------------

#[test]
fn old_project_without_technique_pins_round_trips_byte_identical() {
    let (project, _) = create_project("Demo", CreateProjectOpts::default());
    let v = serde_json::to_value(&project).unwrap();
    assert!(v.get("techniquePins").is_none());
    let text = serde_json::to_string(&v).unwrap();
    let p: Project = parse_json(v.clone()).unwrap();
    assert!(p.technique_pins.is_empty());
    assert_eq!(serde_json::to_string(&p).unwrap(), text);
    // An explicitly empty map is also written back as absent.
    let mut with_empty = v.clone();
    with_empty["techniquePins"] = json!({});
    let q: Project = parse_json(with_empty).unwrap();
    assert_eq!(serde_json::to_string(&q).unwrap(), text);
}

#[test]
fn technique_pins_round_trip_and_keep_their_order() {
    let (project, _) = create_project("Demo", CreateProjectOpts::default());
    let mut v = serde_json::to_value(&project).unwrap();
    v["techniquePins"] = json!({
        "zeta": { "version": 2, "models": {
            "flux": { "familyVersion": "1.0.0", "variants": { "unet": "fp8", "text": "q4" } },
            "depth": {},
        } },
        "alpha": { "version": 1, "models": {} },
    });
    let p: Project = parse_json(v.clone()).unwrap();
    assert_eq!(p.technique_pins.len(), 2);
    assert_eq!(
        serde_json::to_string(&p).unwrap(),
        serde_json::to_string(&v).unwrap()
    );
    let mut bad = v.clone();
    bad["techniquePins"]["zeta"]["version"] = json!(0);
    assert!(parse_json::<Project>(bad).is_err());
    let mut bad = v.clone();
    bad["techniquePins"]["zeta"]["models"]["flux"]["variants"]["unet"] = json!(3);
    assert!(parse_json::<Project>(bad).is_err());
    let mut bad = v.clone();
    bad["techniquePins"]["zeta"]
        .as_object_mut()
        .unwrap()
        .remove("models");
    assert!(parse_json::<Project>(bad).is_err());
}

// --- keyed transform and volume, colour, preset effects (mirror of Task 3) ------------------------------

fn keyed_clip() -> Value {
    json!({"id":"c1","start":0,"version":1,"type":"clip","asset":"a1","in":0,"out":30,
        "volumeDb":{"keys":[{"f":0,"v":-6},{"f":15,"v":0,"ease":"out"}]},
        "transform":{"x":{"keys":[{"f":0,"v":0},{"f":10,"v":50.5,"ease":"inOut"}]},"y":0,"scale":1,"rotation":0,
            "opacity":{"keys":[{"f":0,"v":0},{"f":5,"v":1}]},
            "scaleX":1.5,"scaleY":{"keys":[{"f":0,"v":1}]},
            "cropLeft":0.1,"cropRight":0,"cropTop":0.25,"cropBottom":1,
            "anchorX":-20,"anchorY":{"keys":[{"f":2,"v":4}]},
            "flipX":true,"flipY":false,"blend":"screen"},
        "color":{"exposure":{"keys":[{"f":3,"v":1}]},"contrast":0.5,"saturation":-1,"temperature":0.25,"vibrance":1},
        "effects":[
            {"id":"e1","effect":"shake","on":true,"settings":{"at":0,"length":10,"strength":5,"speed":2,"seed":7},
             "channels":{"x":[{"f":0,"v":0},{"f":5,"v":3,"ease":"hold"}],"y":[{"f":0,"v":1}]}},
            {"id":"e2","effect":"flash","on":false,"settings":{"at":4,"length":3,"strength":1,"color":"#FFaa00"},
             "channels":{"wash":[{"f":4,"v":1},{"f":7,"v":0}]}},
            {"id":"e3","effect":"zoomPunch","on":true,"settings":{"at":0,"length":1,"strength":0.1},"channels":{}},
            {"id":"e4","effect":"pushIn","on":true,"settings":{"at":0,"length":9,"strength":0.2},
             "channels":{"scale":[]}}]})
}

fn sequence_with(clip: Value) -> Value {
    let mut s = ts_sequence();
    s["tracks"][0]["items"] = json!([clip]);
    s
}

#[test]
fn keyed_and_new_fields_round_trip_exactly() {
    let v = sequence_with(keyed_clip());
    let text = serde_json::to_string(&parse_json::<Sequence>(v.clone()).unwrap()).unwrap();
    let back: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(back, v);
    // Key order of the written object is the order the TS schema writes (struct order).
    assert!(text.contains(r#""volumeDb":{"keys":[{"f":0,"v":-6},{"f":15,"v":0,"ease":"out"}]}"#));
}

#[test]
fn a_plain_clip_writes_exactly_as_before() {
    let v = ts_sequence();
    let text = serde_json::to_string(&parse_json::<Sequence>(v.clone()).unwrap()).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), v);
    for k in [
        "scaleX", "crop", "anchor", "flip", "blend", "color", "effects",
    ] {
        assert!(!text.contains(k), "{k} leaked into {text}");
    }
}

#[test]
fn rejects_unsorted_keys() {
    let bad = |keys: Value| {
        let mut c = keyed_clip();
        c["volumeDb"] = json!({ "keys": keys });
        parse_json::<Sequence>(sequence_with(c)).is_err()
    };
    assert!(bad(json!([{"f":5,"v":0},{"f":2,"v":0}])));
    assert!(bad(json!([{"f":2,"v":0},{"f":2,"v":1}])));
    assert!(bad(json!([])));
    assert!(!bad(json!([{"f":2,"v":0},{"f":3,"v":1}])));
    let mut c = keyed_clip();
    c["effects"][0]["channels"]["x"] = json!([{"f":3,"v":0},{"f":1,"v":0}]);
    assert!(parse_json::<Sequence>(sequence_with(c)).is_err());
}

#[test]
fn rejects_opacity_key_above_one() {
    let mut c = keyed_clip();
    c["transform"]["opacity"] = json!({"keys":[{"f":0,"v":1.5}]});
    assert!(parse_json::<Sequence>(sequence_with(c)).is_err());
}

#[test]
fn rejects_out_of_range_new_fields() {
    let bad = |edit: &dyn Fn(&mut Value)| {
        let mut c = keyed_clip();
        edit(&mut c);
        parse_json::<Sequence>(sequence_with(c)).is_err()
    };
    assert!(bad(&|c| c["transform"]["cropLeft"] = json!(1.1)));
    assert!(bad(&|c| c["transform"]["cropBottom"] = json!(-0.1)));
    assert!(bad(&|c| c["transform"]["blend"] = json!("overlay")));
    assert!(bad(&|c| c["color"]["exposure"] = json!(3.5)));
    assert!(bad(
        &|c| c["color"]["vibrance"] = json!({"keys":[{"f":0,"v":-2}]})
    ));
    assert!(bad(&|c| c["effects"][1]["settings"]["color"] = json!("red")));
    assert!(bad(&|c| c["effects"][0]["settings"]["length"] = json!(0)));
    assert!(bad(&|c| c["effects"][0]["effect"] = json!("blur")));
    assert!(bad(&|c| c["effects"][1]["id"] = json!("e1")));
}

// --- schema version -------------------------------------------------------------------------------------

/// A sequence holding one item.
fn seq_with(item: Value) -> Sequence {
    let mut s = ts_sequence();
    s["tracks"][0]["items"] = json!([item]);
    parse_json(s).unwrap()
}

fn clip_with(over: Value, t: Value) -> Value {
    let mut c = json!({"type": "clip", "id": "c1", "start": 0, "version": 1, "asset": "a1", "in": 0, "out": 30,
        "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}});
    for (k, v) in over.as_object().unwrap() {
        c[k] = v.clone();
    }
    for (k, v) in t.as_object().unwrap() {
        c["transform"][k] = v.clone();
    }
    c
}

fn scene_with(t: Value) -> Value {
    let mut s = json!({"type": "scene", "id": "s1", "start": 0, "version": 1, "src": "scenes/a.tsx", "duration": 30,
        "props": {}, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}});
    for (k, v) in t.as_object().unwrap() {
        s["transform"][k] = v.clone();
    }
    s
}

/// As packages/project/test/schema.test.ts `schema version`.
#[test]
fn schema_version_is_2_only_once_a_stage_1_field_is_used() {
    let keys = json!({"keys": [{"f": 0, "v": 0}, {"f": 10, "v": 1}]});
    assert_eq!(
        schema_version([&seq_with(clip_with(json!({}), json!({})))]),
        1
    );
    assert_eq!(schema_version([&seq_with(scene_with(json!({})))]), 1);
    assert_eq!(
        schema_version([&parse_json::<Sequence>(ts_sequence()).unwrap()]),
        1
    );
    let uses = [
        clip_with(json!({}), json!({"x": keys})),
        clip_with(json!({}), json!({"opacity": {"keys": [{"f": 0, "v": 1}]}})),
        clip_with(
            json!({"volumeDb": {"keys": [{"f": 0, "v": -6}]}}),
            json!({}),
        ),
        clip_with(json!({"color": {}}), json!({})),
        clip_with(json!({"effects": []}), json!({})),
        clip_with(json!({}), json!({"scaleX": 1})),
        clip_with(json!({}), json!({"scaleY": 2})),
        clip_with(json!({}), json!({"cropLeft": 0.1})),
        clip_with(json!({}), json!({"cropBottom": 0})),
        clip_with(json!({}), json!({"anchorX": 5})),
        clip_with(json!({}), json!({"anchorY": 0})),
        clip_with(json!({}), json!({"flipX": false})),
        clip_with(json!({}), json!({"flipY": true})),
        clip_with(json!({}), json!({"blend": "normal"})),
        scene_with(json!({"rotation": keys})),
        scene_with(json!({"flipX": true})),
    ];
    for it in uses {
        assert_eq!(schema_version([&seq_with(it.clone())]), 2, "{it}");
    }
}

#[test]
fn what_is_new_of_the_pro_editor_makes_schema_3() {
    for c in [
        json!({"color": {"liftR": 0}}),
        json!({"color": {"curve": [[0, 0], [1, 1]]}}),
        json!({"color": {"lut": "luts/a.cube"}}),
        json!({"fadeIn": 5}),
        json!({"transition": {"to": "x", "kind": "dissolve", "length": 10}}),
        json!({"sound": {"pan": 0.5}}),
        json!({"beats": true}),
    ] {
        let it = clip_with(c.clone(), json!({}));
        assert_eq!(schema_version([&seq_with(it)]), 3, "{c}");
    }
}

// --- clip speed (stage 2) -------------------------------------------------------------------------------

/// As packages/project/test/schema.test.ts `clip speed fields`: the zod-style issues of one clip.
fn clip_issues(c: Value) -> Vec<String> {
    match parse_json::<Item>(c) {
        Ok(_) => Vec::new(),
        Err(e) => e.0.split("; ").map(str::to_string).collect(),
    }
}

#[test]
fn a_clip_with_speed_round_trips_and_makes_schema_2() {
    let c = clip_with(
        json!({"speed": 0.5, "speedFrom": 0, "duration": 20}),
        json!({}),
    );
    let seq = seq_with(c.clone());
    let text = serde_json::to_string(&seq.tracks[0].items[0]).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), c);
    assert!(
        text.ends_with(r#""speed":0.5,"speedFrom":0,"duration":20}"#),
        "{text}"
    );
    assert_eq!(schema_version([&seq]), 2);
    assert_eq!(seq.tracks[0].items[0].end(), 20);
    let ramp = clip_with(
        json!({"speed": {"keys": [{"f": 0, "v": -1}, {"f": 9, "v": -0.25, "ease": "out"}]}, "speedFrom": 30,
            "speedCut": -4, "duration": 50}),
        json!({}),
    );
    let item = parse_json::<Item>(ramp.clone()).unwrap();
    assert_eq!(serde_json::to_value(&item).unwrap(), ramp);
    assert_eq!(item.end(), 50);
}

#[test]
fn a_clip_without_speed_keeps_schema_1_and_its_bytes() {
    let c = clip_with(json!({}), json!({}));
    let seq = seq_with(c.clone());
    assert_eq!(schema_version([&seq]), 1);
    let text = serde_json::to_string(&seq.tracks[0].items[0]).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), c);
    for k in ["speed", "duration"] {
        assert!(!text.contains(k), "{k} leaked into {text}");
    }
}

#[test]
fn refuses_speeds_out_of_range_a_ramp_across_0_and_fields_without_the_others() {
    let range = "speed must be 0.1 to 16 in size (negative plays backwards)";
    let sped = |speed: Value| {
        clip_issues(clip_with(
            json!({"speed": speed, "speedFrom": 0, "duration": 20}),
            json!({}),
        ))
    };
    assert!(sped(json!(0.5)).is_empty());
    assert!(sped(json!(-16)).is_empty());
    assert_eq!(sped(json!(20)), [format!("speed: {range}")]);
    assert_eq!(sped(json!(0.05)), [format!("speed: {range}")]);
    assert_eq!(sped(json!(0)), [format!("speed: {range}")]);
    assert_eq!(
        sped(json!({"keys": [{"f": 0, "v": 1}, {"f": 5, "v": 17}]})),
        [format!("speed.keys.1.v: {range}")]
    );
    assert_eq!(
        sped(json!({"keys": [{"f": 0, "v": 1}, {"f": 5, "v": -1}]})),
        ["speed.keys: a speed ramp cannot cross 0"]
    );
    assert_eq!(
        sped(json!({"keys": [{"f": 0, "v": 1}, {"f": 3_456_001, "v": 2}]})),
        ["speed.keys: a speed ramp can span at most 3456000 frames (four hours at 240 fps)"]
    );
    assert!(!sped(json!({"keys": [{"f": 5, "v": 1}, {"f": 2, "v": 2}]})).is_empty());
    let together = "speed, speedFrom and duration are set together";
    assert_eq!(
        clip_issues(clip_with(json!({"speed": 0.5, "speedFrom": 0}), json!({}))),
        [format!("duration: {together}")]
    );
    assert_eq!(
        clip_issues(clip_with(json!({"duration": 20}), json!({}))),
        [
            format!("speed: {together}"),
            format!("speedFrom: {together}")
        ]
    );
    assert_eq!(
        clip_issues(clip_with(json!({"speedCut": 3}), json!({}))),
        ["speedCut: speedCut needs speed"]
    );
    let big = "Number must be less than or equal to 9007199254740992";
    let small = "Number must be greater than or equal to -9007199254740992";
    assert_eq!(
        sped(
            json!({"keys": [{"f": -9_000_000_000_000_000_000_i64, "v": 1}, {"f": 9_000_000_000_000_000_000_i64, "v": 2}]})
        ),
        [
            format!("speed.keys.0.f: {small}"),
            format!("speed.keys.1.f: {big}"),
            "speed.keys: a speed ramp can span at most 3456000 frames (four hours at 240 fps)"
                .into()
        ]
    );
    // i64's own ends: the checks never overflow.
    assert!(!sped(json!({"keys": [{"f": i64::MIN, "v": 1}, {"f": i64::MAX, "v": 2}]})).is_empty());
    assert_eq!(
        clip_issues(clip_with(
            json!({"speed": 0.5, "speedFrom": 100_000_000_000_000_000_i64, "speedCut": -100_000_000_000_000_000_i64,
                "duration": 20}),
            json!({})
        )),
        [format!("speedFrom: {big}"), format!("speedCut: {small}")]
    );
    assert_eq!(
        clip_issues(clip_with(
            json!({"speed": 0.5, "speedFrom": -1, "duration": 0}),
            json!({})
        )),
        [
            "speedFrom: Number must be greater than or equal to 0",
            "duration: Number must be greater than or equal to 1"
        ]
    );
}
