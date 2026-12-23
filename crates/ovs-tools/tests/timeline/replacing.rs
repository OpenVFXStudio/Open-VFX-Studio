//! `replace_clip` against a core that applies what it sends.
use super::*;

/// 30 fps, files of 3000 frames; Picture: a 0-60 (footage 300 on, small, steadied, fading in), linked to s on Voice.
fn shot() -> World {
    let own = json!({"in": 300, "out": 360, "link": "l1", "audio": false, "steady": {"amount": 0.5, "zoom": 1.1},
        "transform": {"x": 0, "y": 0, "scale": 0.5, "rotation": 0,
            "opacity": {"keys": [{"f": 300, "v": 0}, {"f": 315, "v": 1}]}}});
    let sound = json!({"in": 300, "out": 360, "link": "l1"});
    let w = World::new(json!([
        track(
            "tp",
            "video",
            "Picture",
            json!([clip("a", 0, 60, own), clip("b", 60, 90, json!({}))]),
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
            json!([clip("s", 0, 60, sound)]),
            json!({})
        ),
    ]));
    {
        let mut st = w.state.lock().unwrap();
        for (id, frames) in [("take2", 3001), ("other", 90), ("tiny", 30)] {
            let mut a = st.project.assets["v"].clone();
            (a.id, a.duration_frames) = (id.into(), frames);
            st.project.assets.insert(id.into(), a);
        }
    }
    w
}

fn item(w: &World, id: &str) -> Value {
    let sq = w.seq();
    let mut items = sq["tracks"].as_array().unwrap().clone().into_iter();
    items
        .find_map(|t| {
            let items = t["items"].as_array().unwrap().clone();
            items.into_iter().find(|i| i["id"] == *id)
        })
        .unwrap()
}

#[tokio::test]
async fn a_new_version_goes_on_at_the_same_moment_with_its_sound() {
    let (w, s) = (shot(), agent());
    let r = ok(
        &s,
        &w,
        "replace_clip",
        json!({"item": "a", "asset": "take2"}),
    )
    .await;
    assert_eq!(
        (&r["changed"], &r["fromSec"]),
        (&json!(["a", "s"]), &json!(10.0))
    );
    has(&json!(r["takenOff"].to_string()), &["set_steady"]);
    let (a, snd) = (item(&w, "a"), item(&w, "s"));
    assert_eq!(
        (&a["asset"], &a["in"], &a["out"]),
        (&json!("take2"), &json!(300), &json!(360))
    );
    assert_eq!(a["transform"]["opacity"]["keys"][0]["f"], 300);
    assert!(a.get("steady").is_none());
    assert_eq!(snd["asset"], "take2");
    assert_eq!(w.edits().len(), 1);
}

#[tokio::test]
async fn another_file_starts_at_its_beginning_and_a_short_one_asks() {
    let (w, s) = (shot(), agent());
    let alone = json!({"item": "a", "asset": "other", "linked": false});
    let r = ok(&s, &w, "replace_clip", alone).await;
    assert_eq!((&r["changed"], &r["fromSec"]), (&json!(["a"]), &json!(0.0)));
    let a = item(&w, "a");
    assert_eq!(
        (&a["in"], &a["transform"]["opacity"]["keys"][1]["f"]),
        (&json!(0), &json!(15))
    );
    assert_eq!(item(&w, "s")["asset"], "v");

    let t = refused(
        &s,
        &w,
        "replace_clip",
        json!({"item": "a", "asset": "tiny"}),
    )
    .await;
    for part in ["1 s", "2 s", "\"cut\"", "\"slow\""] {
        assert!(t.contains(part), "{part}: {t}");
    }
    ok(
        &s,
        &w,
        "replace_clip",
        json!({"item": "a", "asset": "tiny", "short": "slow"}),
    )
    .await;
    let a = item(&w, "a");
    assert_eq!((&a["speed"], &a["duration"]), (&json!(0.5), &json!(60)));
}

#[tokio::test]
async fn refuses_what_cannot_be_shown_there() {
    let (w, s) = (shot(), agent());
    for (a, why) in [
        (json!({"item": "a", "asset": "snd"}), "cannot go there"),
        (json!({"item": "s", "asset": "mute"}), "cannot go there"),
        (json!({"item": "a", "asset": "zz"}), "NotFound"),
        (json!({"item": "d", "asset": "take2"}), "Locked is locked"),
        (json!({"item": "zz", "asset": "take2"}), "NotFound"),
    ] {
        let t = refused(&s, &w, "replace_clip", a.clone()).await;
        assert!(t.contains(why), "{a}: {t}");
    }
    assert!(w.edits().is_empty());
}
