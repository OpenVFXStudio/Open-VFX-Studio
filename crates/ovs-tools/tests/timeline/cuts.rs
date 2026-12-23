//! `set_transition`, `remove_transition` and `set_fade` against a core that applies what they send.
use super::*;

pub const INK: &str = r##"<!-- ovs-effect: {"title": "Ink", "about": "x", "settings": [{"name": "progress", "kind": "number", "min": 0, "max": 1, "default": 0.5}, {"name": "side", "kind": "choice", "options": ["from", "to"], "default": "to"}, {"name": "tint", "kind": "color", "default": "#000000"}]} -->"##;
pub const GLOW: &str = r#"<!-- ovs-effect: {"title": "Glow", "about": "x", "settings": []} -->"#;

/// 30 fps. V1: a 0-30, b 30-60, c 60-90 (each with footage past its edges), d 120-150; A1: the sounds of a and b, linked to them.
fn joined() -> World {
    let shot = |id: &str, start: i64, more: Value| {
        let mut m = json!({"in": 300, "out": 330});
        for (k, v) in more.as_object().unwrap() {
            m[k] = v.clone();
        }
        clip(id, start, start + 30, m)
    };
    World::new(json!([
        track(
            "tp",
            "video",
            "Picture",
            json!([
                shot("a", 0, json!({"link": "la", "audio": false})),
                shot("b", 30, json!({"link": "lb", "audio": false})),
                shot("c", 60, json!({})),
                shot("d", 120, json!({}))
            ]),
            json!({})
        ),
        track(
            "tv",
            "audio",
            "Voice",
            json!([
                shot("sa", 0, json!({"link": "la"})),
                shot("sb", 30, json!({"link": "lb"}))
            ]),
            json!({})
        ),
    ]))
}

fn item(w: &World, id: &str) -> Value {
    let seq = w.seq();
    let tracks = seq["tracks"].as_array().unwrap();
    let mut items = tracks.iter().flat_map(|t| t["items"].as_array().unwrap());
    items.find(|i| i["id"] == id).unwrap().clone()
}

#[tokio::test]
async fn a_transition_goes_on_the_cut_after_each_clip_and_its_sound() {
    let w = joined();
    let r = ok(
        &agent(),
        &w,
        "set_transition",
        json!({"items": ["a", "b"], "kind": "push", "lengthSec": 0.4, "settings": {"direction": "up"}}),
    )
    .await;
    assert_eq!(
        item(&w, "a")["transition"],
        json!({"to": "b", "kind": "push", "length": 12, "settings": {"direction": "up"}})
    );
    assert_eq!(item(&w, "b")["transition"]["to"], "c");
    assert_eq!(
        item(&w, "sa")["transition"],
        json!({"to": "sb", "kind": "dissolve", "length": 12}),
        "sound crossfades"
    );
    assert_eq!(
        r["transitions"][0],
        json!({"item": "a", "to": "b", "track": "Picture (V1)", "kind": "push", "cutSec": 1.0, "startSec": 0.8, "endSec": 1.2})
    );
    assert_eq!(r["transitions"].as_array().unwrap().len(), 3);
    assert_eq!(w.edits().len(), 1, "one edit, one undo");
    assert_eq!(r["entryId"], "e1");
}

#[tokio::test]
async fn what_is_left_out_stays_as_it_is_and_a_new_one_has_the_usual() {
    let (w, s) = (joined(), agent());
    ok(&s, &w, "set_transition", json!({"items": ["b"]})).await;
    assert_eq!(
        item(&w, "b")["transition"],
        json!({"to": "c", "kind": "dissolve", "length": 30})
    );
    ok(
        &s,
        &w,
        "set_transition",
        json!({"items": ["b"], "align": "end", "sound": false}),
    )
    .await;
    ok(
        &s,
        &w,
        "set_transition",
        json!({"items": ["b"], "kind": "wipe", "settings": {"softness": 20}}),
    )
    .await;
    ok(
        &s,
        &w,
        "set_transition",
        json!({"items": ["b"], "settings": {"direction": "down"}}),
    )
    .await;
    assert_eq!(
        item(&w, "b")["transition"],
        json!({"to": "c", "kind": "wipe", "length": 30, "align": "end", "sound": false,
            "settings": {"softness": 20, "direction": "down"}})
    );
    // Another kind starts with its own settings; the usual place and sound are not written.
    ok(
        &s,
        &w,
        "set_transition",
        json!({"items": ["b"], "kind": "dissolve", "align": "center", "sound": true}),
    )
    .await;
    assert_eq!(
        item(&w, "b")["transition"],
        json!({"to": "c", "kind": "dissolve", "length": 30})
    );
}

#[tokio::test]
async fn it_says_which_picture_stands_still_and_when_it_was_shortened() {
    let w = joined();
    // b shows the very first frames of its file.
    w.user(
        json!([{"op": "setItem", "sequence": "s1", "item": "b", "patch": {"asset": "v", "in": 0, "out": 30}}]),
    );
    let r = ok(
        &agent(),
        &w,
        "set_transition",
        json!({"items": ["a"], "lengthSec": 1, "linked": false}),
    )
    .await;
    assert_eq!(r["transitions"][0]["stillSec"], json!({"to": 0.5}));
    has(&r["note"], &["stands still", "trim"]);
    assert!(item(&w, "sa").get("transition").is_none(), "linked: false");
    let r = ok(
        &agent(),
        &w,
        "set_transition",
        json!({"items": ["a"], "lengthSec": 9, "align": "start"}),
    )
    .await;
    assert_eq!(
        (
            &r["transitions"][0]["startSec"],
            &r["transitions"][0]["endSec"]
        ),
        (&json!(1.0), &json!(2.0))
    );
    has(&r["note"], &["shorter than asked"]);
}

#[tokio::test]
async fn no_cut_no_kind_or_a_bad_setting_is_refused_in_words() {
    let (w, s) = (joined(), agent());
    let t = refused(&s, &w, "set_transition", json!({"items": ["c"]})).await;
    assert!(
        t.contains("c ends at 3 s") && t.contains("close_gap"),
        "{t}"
    );
    let t = refused(&s, &w, "set_transition", json!({"items": ["d"]})).await;
    assert!(t.contains("nothing comes after d"), "{t}");
    let t = refused(
        &s,
        &w,
        "set_transition",
        json!({"items": ["a"], "kind": "star"}),
    )
    .await;
    assert!(t.contains("dissolve, dip, push, wipe, zoom, whip"), "{t}");
    let t = refused(
        &s,
        &w,
        "set_transition",
        json!({"items": ["a"], "kind": "push", "settings": {"softness": 3}}),
    )
    .await;
    assert!(t.contains("push has no setting softness"), "{t}");
    refused(&s, &w, "set_transition", json!({"items": []})).await;
    refused(&s, &w, "set_transition", json!({"items": ["ghost"]})).await;
    refused(
        &s,
        &w,
        "set_transition",
        json!({"items": ["a"], "length": 3}),
    )
    .await;
}

#[tokio::test]
async fn a_locked_track_keeps_its_cuts() {
    let w = joined();
    w.user(json!([{"op": "setTrack", "sequence": "s1", "track": "tv", "patch": {"locked": true}}]));
    let r = ok(&agent(), &w, "set_transition", json!({"items": ["a"]})).await;
    has(&r["stopped"], &["sa on Voice (A1)", "ask them"]);
    assert!(item(&w, "sa").get("transition").is_none());
    w.user(json!([{"op": "setTrack", "sequence": "s1", "track": "tp", "patch": {"locked": true}}]));
    for (tool, more) in [
        ("set_transition", json!({"kind": "dip"})),
        ("remove_transition", json!({})),
        ("set_fade", json!({"inSec": 1})),
    ] {
        let mut a = json!({"items": ["a"]});
        for (k, v) in more.as_object().unwrap() {
            a[k] = v.clone();
        }
        let t = refused(&agent(), &w, tool, a).await;
        assert!(t.contains("Locked") && t.contains("Picture (V1)"), "{t}");
    }
}

#[tokio::test]
async fn remove_transition_takes_it_away_with_the_sounds() {
    let (w, s) = (joined(), agent());
    ok(&s, &w, "set_transition", json!({"items": ["a", "b"]})).await;
    let r = ok(&s, &w, "remove_transition", json!({"items": ["a"]})).await;
    assert_eq!(r["removed"], json!(["a", "sa"]));
    assert!(item(&w, "a").get("transition").is_none());
    assert!(item(&w, "b").get("transition").is_some());
    let t = refused(&s, &w, "remove_transition", json!({"items": ["a"]})).await;
    assert!(t.contains("no transition after a"), "{t}");
}

#[tokio::test]
async fn set_fade_fades_picture_and_sound_and_zero_takes_it_away() {
    let (w, s) = (joined(), agent());
    let r = ok(
        &s,
        &w,
        "set_fade",
        json!({"items": ["a"], "inSec": 0.5, "outSec": 20}),
    )
    .await;
    for id in ["a", "sa"] {
        let i = item(&w, id);
        assert_eq!(
            (&i["fadeIn"], &i["fadeOut"]),
            (&json!(15), &json!(30)),
            "{id}"
        );
    }
    assert_eq!(
        r["fades"][0],
        json!({"item": "a", "inSec": 0.5, "outSec": 1.0})
    );
    has(&r["note"], &["as long as its clip"]);
    ok(&s, &w, "set_fade", json!({"items": ["a"], "outSec": 0})).await;
    assert!(item(&w, "a").get("fadeOut").is_none());
    assert_eq!(item(&w, "a")["fadeIn"], 15);
    // It waits while a transition plays there.
    ok(&s, &w, "set_transition", json!({"items": ["a"]})).await;
    let r = ok(&s, &w, "set_fade", json!({"items": ["a"], "outSec": 0.2})).await;
    has(&r["note"], &["transition", "waits"]);
    let t = refused(&s, &w, "set_fade", json!({"items": ["a"]})).await;
    assert!(t.contains("inSec") && t.contains("outSec"), "{t}");
}

/// A page draws clips only: the answer says what shows on a scene's cut, and what to do for the page's own look.
#[tokio::test]
async fn a_transition_page_beside_a_scene_says_what_shows_instead() {
    let (w, s) = (joined(), agent());
    let scene = |id: &str, start: i64| json!({"id": id, "type": "scene", "start": start, "duration": 30, "src": "scenes/x.tsx", "props": {}, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}, "version": 1});
    w.user(json!([
        {"op": "addItem", "sequence": "s1", "track": "tp", "item": scene("n1", 150)},
        {"op": "addItem", "sequence": "s1", "track": "tp", "item": scene("n2", 180)},
        {"op": "addItem", "sequence": "s1", "track": "tp", "item": clip("e", 210, 240, json!({"in": 300, "out": 330}))},
    ]));
    let put = |item: &str, kind: &str| json!({"items": [item], "kind": kind});
    for into in ["d", "n1"] {
        let r = ok(&s, &w, "set_transition", put(into, "kept:ink")).await;
        has(
            &r["note"],
            &["dissolves", "save_frame", "progress", "add_effect"],
        );
    }
    let r = ok(&s, &w, "set_transition", put("n2", "kept:ink")).await;
    has(&r["note"], &["n2 is a scene", "stands under it as it is"]);
    // A built-in kind does scenes, and two clips need no word about them.
    for (item, kind) in [("d", "push"), ("b", "kept:ink")] {
        let r = ok(&s, &w, "set_transition", put(item, kind)).await;
        assert!(!r["note"].as_str().unwrap_or("").contains("scene"), "{r}");
    }
}

#[tokio::test]
async fn a_transition_page_is_checked_then_copied_and_put_on_the_cut() {
    let (w, s) = (joined(), agent());
    let copies = |w: &World| {
        let sent = w.sent.lock().unwrap();
        sent.iter().filter(|(p, _)| p == "/api/effects/use").count()
    };
    for (args, want) in [
        (
            json!({"items": ["a"], "kind": "kept:glow"}),
            "is an effect page, not a transition",
        ),
        (
            json!({"items": ["a"], "kind": "kept:ink", "settings": {"tint": "red"}}),
            "#rrggbb",
        ),
        (
            json!({"items": ["a"], "kind": "kept:ink", "settings": {"progress": 0.2}}),
            "OVS sets progress itself",
        ),
        (
            json!({"items": ["a"], "kind": "kept:ink", "settings": {"size": 2}}),
            "not a setting",
        ),
        (
            json!({"items": ["a"], "kind": "swirl"}),
            "effects/<name>.html",
        ),
    ] {
        let t = refused(&s, &w, "set_transition", args).await;
        assert!(t.contains(want), "{t}");
    }
    assert_eq!(copies(&w), 0, "a refusal leaves no copy");
    let ink = json!({"items": ["a"], "kind": "kept:ink", "settings": {"tint": "#ff0000"}});
    ok(&s, &w, "set_transition", ink).await;
    assert_eq!(copies(&w), 1);
    assert_eq!(
        item(&w, "a")["transition"],
        json!({"to": "b", "kind": "effects/ink.html", "length": 30, "settings": {"tint": "#ff0000"}})
    );
    assert_eq!(item(&w, "sa")["transition"]["kind"], "dissolve");
    // Its length alone, then a setting without saying which page it is for.
    ok(
        &s,
        &w,
        "set_transition",
        json!({"items": ["a"], "lengthSec": 0.5}),
    )
    .await;
    assert_eq!(
        item(&w, "a")["transition"]["settings"],
        json!({"tint": "#ff0000"})
    );
    let bare = json!({"items": ["a"], "settings": {"tint": "#00ff00"}});
    let t = refused(&s, &w, "set_transition", bare).await;
    assert!(t.contains("give kind"), "{t}");
}

/// The page the guide shows is one `set_transition` takes.
#[test]
fn the_guides_transition_page_is_one() {
    let guide = include_str!("../../../../playbooks/guide/effects.md").replace("\r\n", "\n");
    let part = guide.split("## A transition page").nth(1).unwrap();
    let page = part
        .split("```html\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    let h = ovs_project::effect_page::parse_effect_header(page).unwrap();
    assert!(ovs_project::effect_page::is_cut_page(&h), "{h:?}");
}

#[tokio::test]
async fn a_clip_the_user_changed_is_not_changed_unseen() {
    let (w, s) = (joined(), agent());
    ok(&s, &w, "get_timeline", json!({})).await;
    w.user(json!([{"op": "setItem", "sequence": "s1", "item": "a", "patch": {"volumeDb": -6}}]));
    let t = refused(&s, &w, "set_transition", json!({"items": ["a"]})).await;
    assert!(t.contains("The user changed a "), "{t}");
}
