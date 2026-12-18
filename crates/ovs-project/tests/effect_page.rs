//! Page effects (stage 3): an HTML effect page on a clip in the schema, the `ovs-effect:` header of the page, its
//! settings checked against the header and the props a page gets at a key time. The TypeScript side is
//! `packages/project/test/page-effects.test.ts`. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 3).
use indexmap::IndexMap;
use ovs_project::effect_page::{
    SettingKind, check_settings, default_settings, page_props_at, parse_effect_header,
};
use ovs_project::{ClipEffect, Item, Keyed, PageEffect, SettingValue, item_uses_keys, parse_json};
use serde_json::{Value, json};

const HEADER: &str = r##"<!-- ovs-effect: {"title":"Glow","about":"A soft glow around bright parts.","settings":[{"name":"strength","kind":"number","min":0,"max":1,"default":0.5,"step":0.01,"label":"Strength"},{"name":"tint","kind":"color","default":"#ff8800"},{"name":"soft","kind":"toggle","default":true,"label":"Soft"},{"name":"mode","kind":"choice","options":["screen","add"],"default":"screen"}],"alpha":true,"ko":{"title":"글로우","about":"밝은 곳 둘레에 부드러운 빛.","labels":{"strength":"세기"}}} -->"##;

fn header_json(over: Value) -> String {
    let mut h: Value = serde_json::from_str(
        HEADER
            .trim_start_matches("<!-- ovs-effect: ")
            .trim_end_matches(" -->"),
    )
    .unwrap();
    for (k, v) in over.as_object().unwrap() {
        h[k] = v.clone();
    }
    format!("<!-- ovs-effect: {h} -->")
}

fn refused(line: &str) -> String {
    parse_effect_header(line).expect_err("the header is refused")
}

/// The clip of the TS test (Task 2): a shake preset and a glow page whose settings are not in name order.
const CLIP: &str = r##"{"type":"clip","id":"c1","start":100,"version":1,"asset":"a1","in":0,"out":60,"volumeDb":0,"transform":{"x":0,"y":0,"scale":1,"rotation":0,"opacity":1},"effects":[{"id":"e2","effect":"shake","on":true,"settings":{"at":0,"length":10,"strength":1},"channels":{"x":[{"f":0,"v":4}]}},{"id":"e1","effect":"effects/glow.html","on":true,"settings":{"strength":{"keys":[{"f":0,"v":0},{"f":10,"v":1}]},"tint":"#ff0000","soft":true}}]}"##;

fn glow() -> PageEffect {
    let item: Item = parse_json(serde_json::from_str(CLIP).unwrap()).unwrap();
    let Item::Clip(c) = item else { panic!() };
    match c.effects.unwrap().remove(1) {
        ClipEffect::Page(p) => p,
        ClipEffect::Preset(_) => panic!("the glow is a page"),
    }
}

fn clip_with(effects: Value) -> Result<Item, String> {
    let mut v: Value = serde_json::from_str(CLIP).unwrap();
    v["effects"] = effects;
    parse_json::<Item>(v).map_err(|e| e.to_string())
}

fn page_with(over: Value) -> Result<Item, String> {
    let mut e = json!({"id":"e1","effect":"effects/glow.html","on":true,"settings":{"amount":1}});
    for (k, v) in over.as_object().unwrap() {
        e[k] = v.clone();
    }
    clip_with(json!([e]))
}

// --- the header ---------------------------------------------------------------------------------------------

#[test]
fn a_full_header_parses() {
    let h = parse_effect_header(HEADER).unwrap();
    assert_eq!(h.title, "Glow");
    assert_eq!(h.about, "A soft glow around bright parts.");
    assert!(h.alpha);
    let names: Vec<&str> = h.settings.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["strength", "tint", "soft", "mode"]);
    assert_eq!(h.settings[0].label.as_deref(), Some("Strength"));
    assert_eq!(
        h.settings[0].kind,
        SettingKind::Number {
            min: 0.0,
            max: 1.0,
            default: 0.5,
            step: Some(0.01)
        }
    );
    assert_eq!(
        h.settings[3].kind,
        SettingKind::Choice {
            options: vec!["screen".into(), "add".into()],
            default: "screen".into()
        }
    );
    let ko = h.ko.as_ref().unwrap();
    assert_eq!(ko.title, "글로우");
    assert_eq!(ko.labels["strength"], "세기");
}

#[test]
fn the_header_serialises_flat_as_written() {
    let h = parse_effect_header(HEADER).unwrap();
    let written: Value = serde_json::from_str(
        HEADER
            .trim_start_matches("<!-- ovs-effect: ")
            .trim_end_matches(" -->"),
    )
    .unwrap();
    assert_eq!(serde_json::to_value(&h).unwrap(), written);
    // A setting on its own is flat too: the host and the studio read `{name, kind, ...}`.
    assert_eq!(
        serde_json::to_string(&h.settings[0]).unwrap(),
        r#"{"name":"strength","label":"Strength","kind":"number","min":0,"max":1,"default":0.5,"step":0.01}"#
    );
}

#[test]
fn the_header_is_read_from_the_first_line_of_a_whole_page() {
    let page = format!("\u{feff}{HEADER}\r\n<!doctype html>\n<canvas></canvas>\n");
    assert_eq!(parse_effect_header(&page).unwrap().title, "Glow");
    let bare = r#"<!-- ovs-effect: {"title":"Plain","about":"","settings":[]} -->"#;
    let h = parse_effect_header(bare).unwrap();
    assert!(!h.alpha && h.ko.is_none() && h.settings.is_empty());
}

#[test]
fn a_page_without_the_header_on_its_first_line_is_refused() {
    let e = refused("<!doctype html>");
    assert!(
        e.contains("first line") && e.contains("<!-- ovs-effect:"),
        "{e}"
    );
    let e = refused(&format!("<!doctype html>\n{HEADER}"));
    assert!(e.contains("first line"), "{e}");
    let e = refused(r#"<!-- ovs-effect: {"title":"Glow","about":"","settings":[]}"#);
    assert!(e.contains("-->"), "{e}");
}

#[test]
fn a_header_that_is_not_json_is_refused() {
    let e = refused(r#"<!-- ovs-effect: {"title": -->"#);
    assert!(e.contains("JSON"), "{e}");
    let e = refused(r#"<!-- ovs-effect: {"about":"","settings":[]} -->"#);
    assert!(e.contains("title"), "{e}");
    let e = refused(&header_json(
        json!({"settings":[{"name":"a","kind":"slider","default":1}]}),
    ));
    assert!(e.contains("slider"), "{e}");
}

#[test]
fn setting_names_are_checked() {
    let two = json!({"settings":[{"name":"a","kind":"toggle","default":true},{"name":"a","kind":"toggle","default":false}]});
    let e = refused(&header_json(two));
    assert!(e.contains("\"a\"") && e.contains("twice"), "{e}");
    for bad in [
        "ovs_time",
        "2x",
        "a-b",
        "",
        "__proto__",
        "constructor",
        "prototype",
    ] {
        let e = refused(&header_json(
            json!({"settings":[{"name": bad,"kind":"toggle","default":true}]}),
        ));
        assert!(e.contains("name"), "{bad}: {e}");
    }
}

#[test]
fn defaults_and_ranges_are_checked() {
    let e = refused(&header_json(
        json!({"settings":[{"name":"amount","kind":"number","min":0,"max":1,"default":3}]}),
    ));
    assert!(
        e.contains("amount") && e.contains("default") && e.contains("0..1"),
        "{e}"
    );
    let e = refused(&header_json(
        json!({"settings":[{"name":"amount","kind":"number","min":2,"max":1,"default":1}]}),
    ));
    assert!(e.contains("amount") && e.contains("min"), "{e}");
    let e = refused(&header_json(
        json!({"settings":[{"name":"amount","kind":"number","min":0,"max":1,"default":0,"step":0}]}),
    ));
    assert!(e.contains("amount") && e.contains("step"), "{e}");
    let e = refused(&header_json(
        json!({"settings":[{"name":"mode","kind":"choice","options":["a","b"],"default":"c"}]}),
    ));
    assert!(
        e.contains("mode") && e.contains("default") && e.contains("\"c\""),
        "{e}"
    );
    let e = refused(&header_json(
        json!({"settings":[{"name":"mode","kind":"choice","options":[],"default":"c"}]}),
    ));
    assert!(e.contains("mode") && e.contains("options"), "{e}");
    let e = refused(&header_json(
        json!({"settings":[{"name":"tint","kind":"color","default":"red"}]}),
    ));
    assert!(e.contains("tint") && e.contains("#rrggbb"), "{e}");
    let e = refused(&header_json(json!({"title":"  "})));
    assert!(e.contains("title"), "{e}");
}

#[test]
fn a_header_has_bounds() {
    let many: Vec<Value> = (0..65)
        .map(|i| json!({"name": format!("s{i}"), "kind": "toggle", "default": true}))
        .collect();
    let e = refused(&header_json(json!({ "settings": many })));
    assert!(e.contains("64") && e.contains("settings"), "{e}");
    let ok: Vec<Value> = many[..64].to_vec();
    assert_eq!(
        parse_effect_header(&header_json(json!({ "settings": ok, "ko": null })))
            .unwrap()
            .settings
            .len(),
        64
    );
    let options: Vec<String> = (0..65).map(|i| format!("o{i}")).collect();
    let e = refused(&header_json(
        json!({"settings":[{"name":"mode","kind":"choice","options": options,"default":"o0"}]}),
    ));
    assert!(e.contains("mode") && e.contains("64"), "{e}");
    let e = refused(&header_json(json!({ "title": "t".repeat(81) })));
    assert!(e.contains("title") && e.contains("80"), "{e}");
    let e = refused(&header_json(
        json!({"ko": {"title": "가".repeat(81), "about": ""}}),
    ));
    assert!(e.contains("title") && e.contains("80"), "{e}");
    assert!(parse_effect_header(&header_json(json!({ "title": "가".repeat(80) }))).is_ok());
    let e = refused(&header_json(json!({ "about": "a".repeat(401) })));
    assert!(e.contains("about") && e.contains("400"), "{e}");
    assert!(parse_effect_header(&header_json(json!({ "about": "가".repeat(400) }))).is_ok());
    let e = refused(&header_json(
        json!({"ko": {"title": "글로우", "about": "가".repeat(401)}}),
    ));
    assert!(e.contains("about") && e.contains("400"), "{e}");
    let e = refused(&header_json(
        json!({"ko": {"title": "글로우", "about": "", "labels": {"strength": "가".repeat(401)}}}),
    ));
    assert!(e.contains("strength") && e.contains("400"), "{e}");
    let e = refused(&header_json(
        json!({"settings":[{"name":"amount","kind":"toggle","default":true,"label":"a".repeat(401)}],"ko":null}),
    ));
    assert!(
        e.contains("amount") && e.contains("label") && e.contains("400"),
        "{e}"
    );
}

#[test]
fn choices_and_korean_labels_are_checked() {
    let e = refused(&header_json(
        json!({"settings":[{"name":"mode","kind":"choice","options":["a","b","a"],"default":"a"}]}),
    ));
    assert!(
        e.contains("mode") && e.contains("\"a\"") && e.contains("twice"),
        "{e}"
    );
    let e = refused(&header_json(
        json!({"ko": {"title": "글로우", "about": "", "labels": {"strenght": "세기"}}}),
    ));
    assert!(e.contains("strenght") && e.contains("setting"), "{e}");
}

#[test]
fn setting_names_that_glsl_keeps_are_refused() {
    for bad in [
        "main",
        "float",
        "int",
        "bool",
        "vec3",
        "uniform",
        "in",
        "out",
        "if",
        "return",
        "texture",
        "sampler2D",
        "precision",
        "highp",
        "discard",
        "gl_FragColor",
        "GL_EXT_x",
        "a__b",
        "input",
        "true",
    ] {
        let e = refused(&header_json(
            json!({"settings":[{"name": bad,"kind":"toggle","default":true}]}),
        ));
        assert!(e.contains(bad) && e.contains("GLSL"), "{bad}: {e}");
    }
    for good in ["strength", "amount", "mainColor", "_x", "inner", "outside"] {
        assert!(
            parse_effect_header(&header_json(
                json!({"settings":[{"name": good,"kind":"toggle","default":true}],"ko":null}),
            ))
            .is_ok(),
            "{good}"
        );
    }
}

// --- settings against the header ------------------------------------------------------------------------------

#[test]
fn default_settings_follow_the_header_in_order() {
    let h = parse_effect_header(HEADER).unwrap();
    let d = default_settings(&h);
    assert_eq!(
        serde_json::to_string(&d).unwrap(),
        r##"{"strength":0.5,"tint":"#ff8800","soft":true,"mode":"screen"}"##
    );
    assert_eq!(check_settings(&h, &d), Ok(()));
}

#[test]
fn settings_are_checked_against_the_header() {
    let h = parse_effect_header(HEADER).unwrap();
    let with = |name: &str, v: Value| -> Result<(), String> {
        let mut s = default_settings(&h);
        s.insert(name.into(), serde_json::from_value(v).unwrap());
        check_settings(&h, &s)
    };
    let e = with("strength", json!({"keys":[{"f":0,"v":0},{"f":10,"v":3}]})).unwrap_err();
    assert!(
        e.contains("strength") && e.contains("0..1") && e.contains('3'),
        "{e}"
    );
    let e = with("strength", json!(3)).unwrap_err();
    assert!(e.contains("strength") && e.contains("0..1"), "{e}");
    assert_eq!(
        with("strength", json!({"keys":[{"f":0,"v":0},{"f":10,"v":1}]})),
        Ok(())
    );
    let e = with("strength", json!("high")).unwrap_err();
    assert!(e.contains("strength") && e.contains("number"), "{e}");
    let e = with("tint", json!("red")).unwrap_err();
    assert!(e.contains("tint") && e.contains("#rrggbb"), "{e}");
    let e = with("tint", json!(1)).unwrap_err();
    assert!(e.contains("tint"), "{e}");
    let e = with("soft", json!("yes")).unwrap_err();
    assert!(e.contains("soft") && e.contains("true or false"), "{e}");
    let e = with("mode", json!("multiply")).unwrap_err();
    assert!(
        e.contains("mode") && e.contains("screen") && e.contains("add"),
        "{e}"
    );
    let e = with("size", json!(1)).unwrap_err();
    assert!(
        e.contains("size") && e.contains("strength, tint, soft, mode"),
        "{e}"
    );
    // A setting the clip leaves out takes the header's default.
    assert_eq!(check_settings(&h, &IndexMap::new()), Ok(()));
}

// --- props --------------------------------------------------------------------------------------------------

#[test]
fn page_props_read_numbers_through_their_keys() {
    let p = page_props_at(&glow(), 5.0);
    assert_eq!(
        serde_json::to_string(&p).unwrap(),
        r##"{"strength":0.5,"tint":"#ff0000","soft":true}"##
    );
    let mut plain = glow();
    plain.settings = IndexMap::from([("amount".to_string(), SettingValue::Num(Keyed::Num(3.0)))]);
    // A plain number stays (written as JS writes it); a setting absent from the clip is absent.
    assert_eq!(
        serde_json::to_string(&page_props_at(&plain, 5.0)).unwrap(),
        r#"{"amount":3}"#
    );
    assert_eq!(page_props_at(&glow(), 0.0)["strength"], json!(0));
}

// --- the schema -----------------------------------------------------------------------------------------------

#[test]
fn a_clip_with_a_preset_and_a_page_round_trips_byte_identically() {
    let item: Item = parse_json(serde_json::from_str(CLIP).unwrap()).unwrap();
    let Item::Clip(c) = &item else { panic!() };
    let es = c.effects.as_ref().unwrap();
    assert!(matches!(es[0], ClipEffect::Preset(_)));
    assert!(matches!(es[1], ClipEffect::Page(_)));
    assert!(es[1].is_page() && !es[0].is_page());
    assert_eq!((es[0].id(), es[1].id()), ("e2", "e1"));
    assert_eq!(serde_json::to_string(&item).unwrap(), CLIP);
}

#[test]
fn an_entry_that_is_no_preset_needs_a_project_path() {
    // Shaped like a page but named like a preset: neither.
    let e = page_with(json!({"effect":"shake"})).unwrap_err();
    assert!(!e.is_empty());
    assert!(
        page_with(json!({"effect":"effects/glow"})).is_ok(),
        "a folder"
    );
    assert!(page_with(json!({"effect":"effects/글리치 효과.html"})).is_ok());
    assert!(page_with(json!({"effect":"effects/.glow.html"})).is_ok());
}

/// One rule for every place that names an effect page: one level under effects/, a file (`effects/<name>.html`) or a
/// folder (`effects/<name>`, whose `index.html` is the page). A deeper path, a folder named by its `index.html`
/// included, is refused, saying so.
#[test]
fn an_effect_path_is_one_level_under_effects() {
    for deeper in [
        "effects/glitch/index.html",
        "effects/a/b.html",
        "effects/a/b",
        "effects/a/b/index.html",
    ] {
        let e = page_with(json!({"effect": deeper})).unwrap_err();
        assert!(e.contains("one level under effects/"), "{deeper}: {e}");
        assert!(!ovs_project::schema::is_effect_path(deeper), "{deeper}");
    }
}

#[test]
fn effect_paths_outside_effects_or_with_tricks_are_refused() {
    for bad in [
        "glow.html",
        "media/glow.html",
        "effects/",
        "effects/glow/",
        "effects/../x.html",
        "effects/a..b.html",
        "effects\\glow.html",
        "effects//glow.html",
        "effects/./glow.html",
        "effects/.",
        "effects/c:glow.html",
        "effects/gl\u{1}ow.html",
        "effects/gl\u{7f}ow.html",
        "effects/glow.",
        "effects/glow ",
        "effects/dir./glow.html",
        "effects/dir /glow.html",
        "effects/nul.html",
        "effects/CON",
        "effects/aux/index.html",
        "effects/com1.html",
        "effects/Lpt9.x.html",
        "effects/prn",
    ] {
        assert!(
            page_with(json!({"effect": bad})).is_err(),
            "{bad:?} was taken"
        );
    }
    for good in [
        "effects/console.html",
        "effects/com10.html",
        "effects/nullify",
    ] {
        assert!(page_with(json!({"effect": good})).is_ok(), "{good:?}");
    }
}

#[test]
fn setting_names_and_values_on_a_clip_are_checked() {
    let long = "x".repeat(41);
    for bad in [
        "ovs_x",
        "2x",
        "a-b",
        "",
        long.as_str(),
        "__proto__",
        "constructor",
        "prototype",
    ] {
        let r = page_with(json!({"settings": {bad: 1}}));
        assert!(r.is_err(), "{bad:?} was taken");
    }
    for bad in [json!(null), json!({"keys": []}), json!([1])] {
        assert!(
            page_with(json!({"settings": {"a": bad}})).is_err(),
            "{bad} was taken"
        );
    }
    let e = page_with(json!({"settings": {"a": {"keys": [{"f": 5, "v": 0}, {"f": 5, "v": 1}]}}}))
        .unwrap_err();
    assert!(e.contains("increasing"), "{e}");
}

#[test]
fn a_page_and_a_preset_share_no_id() {
    let mut v: Value = serde_json::from_str(CLIP).unwrap();
    v["effects"][1]["id"] = json!("e2");
    let e = parse_json::<Item>(v).unwrap_err().to_string();
    assert!(e.contains("unique"), "{e}");
}

#[test]
fn a_page_that_is_on_makes_the_clip_keyed() {
    // The clip has only that page: no keys, no colour, no preset.
    let one = |on: bool| page_with(json!({"on": on})).unwrap();
    assert!(item_uses_keys(&one(true)));
    assert!(!item_uses_keys(&one(false)));
}
