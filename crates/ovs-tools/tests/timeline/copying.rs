//! `copy_settings` against a core that applies what it sends.
use super::*;

/// 30 fps. Picture: a 0-60 (footage 300 on; fades in, blue, small, with its sound turned down), b 60-90, c 90-150
/// (double speed, warm); Voice: the sound of a, linked to it; Locked: d.
fn shots() -> World {
    let own = json!({"in": 300, "out": 360, "link": "l1", "audio": false, "color": {"temperature": -0.4},
        "transform": {"x": 40, "y": 0, "scale": 0.5, "rotation": 0,
            "opacity": {"keys": [{"f": 300, "v": 0}, {"f": 315, "v": 1}]}}});
    World::new(json!([
        track(
            "tp",
            "video",
            "Picture",
            json!([
                clip("a", 0, 60, own),
                clip("b", 60, 90, json!({"in": 600, "out": 630})),
                clip(
                    "c",
                    90,
                    150,
                    json!({"color": {"temperature": 0.3, "contrast": 0.2}})
                ),
            ]),
            json!({})
        ),
        track(
            "tl",
            "video",
            "Locked",
            json!([clip("d", 0, 30, json!({}))]),
            json!({"locked": true})
        ),
        track(
            "ta",
            "audio",
            "Voice",
            json!([
                clip(
                    "s",
                    0,
                    60,
                    json!({"in": 300, "out": 360, "link": "l1", "volumeDb": -9})
                ),
                clip("t", 60, 90, json!({}))
            ]),
            json!({})
        ),
    ]))
}

fn item(w: &World, id: &str) -> Value {
    let sq = w.seq();
    let tracks = sq["tracks"].as_array().unwrap().clone();
    let mut items = tracks
        .iter()
        .flat_map(|t| t["items"].as_array().unwrap().clone());
    items.find(|i| i["id"] == *id).unwrap()
}

#[tokio::test]
async fn gives_all_a_clip_has_in_one_edit() {
    let (w, s) = (shots(), agent());
    let r = ok(
        &s,
        &w,
        "copy_settings",
        json!({"from": "a", "to": ["b", "c", "t"]}),
    )
    .await;
    assert_eq!(r["parts"], json!(["place", "opacity", "color", "sound"]));
    assert_eq!(r["changed"], json!(["b", "c", "t"]));
    assert_eq!(w.edits().len(), 1);
    let (b, c, t) = (item(&w, "b"), item(&w, "c"), item(&w, "t"));
    assert_eq!(b["transform"]["scale"], 0.5);
    // The fade comes along from b's own first frame.
    assert_eq!(
        b["transform"]["opacity"],
        json!({"keys": [{"f": 600, "v": 0}, {"f": 615, "v": 1}]})
    );
    // Its colour in place of theirs.
    assert_eq!(c["color"], json!({"temperature": -0.4}));
    // A sound clip takes the sound alone.
    assert_eq!((&t["volumeDb"], t.get("color")), (&json!(-9.0), None));
}

#[tokio::test]
async fn gives_the_parts_named_and_takes_off_what_the_clip_lacks() {
    let (w, s) = (shots(), agent());
    ok(
        &s,
        &w,
        "copy_settings",
        json!({"from": "b", "to": ["c"], "what": ["color"]}),
    )
    .await;
    assert!(item(&w, "c").get("color").is_none());
    // Without keys: as it is at atSec, half way up the fade.
    let half = json!({"from": "a", "to": ["b"], "what": ["opacity"], "keys": false, "atSec": 0.25});
    ok(&s, &w, "copy_settings", half).await;
    let v = item(&w, "b")["transform"]["opacity"].as_f64().unwrap();
    assert!((0.4..0.6).contains(&v), "{v}");
}

#[tokio::test]
async fn says_what_stayed_as_it_was() {
    let (w, s) = (shots(), agent());
    let r = ok(
        &s,
        &w,
        "copy_settings",
        json!({"from": "a", "to": ["b", "d", "t"], "what": ["color"]}),
    )
    .await;
    assert_eq!(r["changed"], json!(["b"]));
    has(
        &r["stopped"],
        &["d on Locked", "locked", "t can have none of these parts"],
    );
    let (w, s) = (shots(), agent());
    for (a, why) in [
        (json!({"from": "a", "to": ["d"]}), "Locked"),
        (json!({"from": "a", "to": ["a"]}), "other clips"),
        (json!({"from": "b", "to": ["c"]}), "no settings of its own"),
        (
            json!({"from": "a", "to": ["b"], "atSec": 9}),
            "not inside a",
        ),
        (
            json!({"from": "a", "to": ["t"], "what": ["color"]}),
            "nothing changed",
        ),
        (json!({"from": "a", "to": ["zz"]}), "NotFound"),
    ] {
        let t = refused(&s, &w, "copy_settings", a.clone()).await;
        assert!(t.contains(why), "{a}: {t}");
    }
    assert!(w.edits().is_empty());
}
