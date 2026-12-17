//! Stage 3 Task 8: the built-in effect pages (`playbooks/effects/`: glitch, chromatic aberration, vignette, film
//! grain) parse, compile and draw the same picture twice (ovs-dev `docs/superpowers/plans/2026-12-18-effect-pages.md`).
//! Real Chrome on SwiftShader through the effect worker; needs the built scene package like `effect_worker`.
use super::effect_worker::{default_hold, first_diff, meta, open, rig};
use ovs_project::effect_page::{SettingKind, parse_effect_header};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const BUILTINS: [&str; 4] = ["glitch", "chromatic-aberration", "vignette", "film-grain"];

fn playbooks() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join("playbooks")
}

fn page_text(name: &str) -> String {
    let file = playbooks().join("effects").join(format!("{name}.html"));
    std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

/// Removes the temporary project folder when the test ends, panic or not (the browser is killed when it drops).
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn props(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The picture: 160x96, an opaque noise block (x 40..120, y 24..72) inside fully transparent margins.
const W: u32 = 160;
const H: u32 = 96;
const BLOCK: (u32, u32, u32, u32) = (40, 24, 120, 72);

fn picture() -> Vec<u8> {
    let mut rng = fastrand::Rng::with_seed(7);
    let mut px = vec![0u8; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            if (BLOCK.0..BLOCK.2).contains(&x) && (BLOCK.1..BLOCK.3).contains(&y) {
                // Mid-range colours (grain and vignette have room both ways), some structure for the shifts.
                let v = ((x * 3 + y * 2) % 200) as u8 + 20;
                px[i] = v;
                px[i + 1] = rng.u8(40..215);
                px[i + 2] = 255 - v;
                px[i + 3] = 255;
            }
        }
    }
    px
}

/// How far (px) from the opaque block an effect may draw alpha, by name: the glitch moves rows sideways (the whole
/// width, no rows above or below the block), the aberration's fringe is its amount, the others draw none.
fn reach(name: &str) -> (u32, u32) {
    match name {
        "glitch" => (W, 0),
        "chromatic-aberration" => (8, 8),
        _ => (0, 0),
    }
}

/// The same at the largest settings: the aberration's fringe is up to 40 pixels.
fn max_reach(name: &str) -> (u32, u32) {
    match name {
        "chromatic-aberration" => (41, 41),
        other => reach(other),
    }
}

#[test]
fn every_builtin_has_a_complete_header() {
    // The settings the plan names, with their ranges and defaults.
    type Range = (&'static str, f64, f64, f64);
    let expected: [(&str, &[Range]); 4] = [
        (
            "glitch",
            &[
                ("strength", 0.0, 1.0, 0.5),
                ("blocks", 2.0, 64.0, 16.0),
                ("speed", 0.0, 30.0, 8.0),
            ],
        ),
        (
            "chromatic-aberration",
            &[("amount", 0.0, 40.0, 6.0), ("angle", 0.0, 360.0, 0.0)],
        ),
        (
            "vignette",
            &[("amount", 0.0, 1.0, 0.4), ("softness", 0.0, 1.0, 0.5)],
        ),
        (
            "film-grain",
            &[("amount", 0.0, 1.0, 0.25), ("size", 0.5, 4.0, 1.0)],
        ),
    ];
    for (name, numbers) in expected {
        let text = page_text(name);
        let h = parse_effect_header(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!h.alpha, "{name} makes no transparency of its own");
        assert!(!h.title.is_empty() && !h.about.is_empty(), "{name}");
        let ko = h.ko.as_ref().unwrap_or_else(|| panic!("{name}: no ko"));
        assert!(!ko.title.is_empty() && !ko.about.is_empty(), "{name}: ko");
        for s in &h.settings {
            assert!(
                s.label.as_deref().is_some_and(|l| !l.is_empty()),
                "{name}.{}: English label",
                s.name
            );
            assert!(
                ko.labels.get(&s.name).is_some_and(|l| !l.is_empty()),
                "{name}.{}: Korean label",
                s.name
            );
        }
        assert_eq!(ko.labels.len(), h.settings.len(), "{name}: ko labels");
        for (setting, min, max, default) in numbers {
            let s = h
                .settings
                .iter()
                .find(|s| s.name == *setting)
                .unwrap_or_else(|| panic!("{name}: no setting {setting}"));
            match s.kind {
                SettingKind::Number {
                    min: a,
                    max: b,
                    default: d,
                    ..
                } => assert_eq!((a, b, d), (*min, *max, *default), "{name}.{setting}"),
                _ => panic!("{name}.{setting} is a number"),
            }
        }
        // Pure per frame, GLSL ES 3.00 from the host's prelude.
        assert!(text.contains("ovs.shader("), "{name} is shader form");
        for banned in ["#version", "Math.random", "Date.now", "performance.now"] {
            assert!(!text.contains(banned), "{name} uses {banned}");
        }
        assert!(
            !matches!(name, "glitch" | "film-grain")
                || text.contains("ovs_frame")
                || text.contains("ovs_time"),
            "{name} varies with the frame"
        );
    }
    let vignette = parse_effect_header(&page_text("vignette")).unwrap();
    let color = vignette
        .settings
        .iter()
        .find(|s| s.name == "color")
        .unwrap();
    assert!(matches!(&color.kind, SettingKind::Color { default } if default == "#000000"));
    let grain = parse_effect_header(&page_text("film-grain")).unwrap();
    let mono = grain.settings.iter().find(|s| s.name == "mono").unwrap();
    assert!(matches!(mono.kind, SettingKind::Toggle { default: true }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_builtin_renders() {
    let rig = rig(false).await;
    let root = std::env::temp_dir().join(format!(
        "ovs-effect-builtins-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    ));
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("효과 테스트");
    std::fs::create_dir_all(dir.join("effects")).unwrap();
    for name in BUILTINS {
        std::fs::write(dir.join(format!("effects/{name}.html")), page_text(name)).unwrap();
    }
    let px = picture();
    let mut failures = Vec::new();
    for name in BUILTINS {
        let path = format!("effects/{name}.html");
        let mut worker = open(&rig, &dir, &[&path], (W, H), default_hold())
            .await
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));

        let mut out0 = Vec::new();
        let mut out1 = Vec::new();
        let mut again = Vec::new();
        worker
            .draw(&meta(0, vec![Map::new()]), &px, &mut out0)
            .await
            .unwrap_or_else(|e| panic!("{name} frame 0: {e:?}"));
        worker
            .draw(&meta(15, vec![Map::new()]), &px, &mut out1)
            .await
            .unwrap_or_else(|e| panic!("{name} frame 15: {e:?}"));
        worker
            .draw(&meta(0, vec![Map::new()]), &px, &mut again)
            .await
            .unwrap_or_else(|e| panic!("{name} frame 0 again: {e:?}"));

        if out0 == px {
            failures.push(format!("{name}: frame 0 at the defaults equals the input"));
        }
        if out0 != again {
            failures.push(format!(
                "{name}: the same frame drew twice differently: {}",
                first_diff(&out0, &again, W)
            ));
        }
        if matches!(name, "glitch" | "film-grain") && out0 == out1 {
            failures.push(format!(
                "{name}: frames 0 and 15 are the same: it ignores the frame"
            ));
        }

        // Alpha outside the picture (and the effect's reach) stays 0.
        let (rx, ry) = reach(name);
        let alpha_of = |out: &[u8], x: u32, y: u32| out[((y * W + x) * 4 + 3) as usize];
        let mut stray = None;
        let mut hollowed = None;
        for y in 0..H {
            for x in 0..W {
                let near_x = x + rx >= BLOCK.0 && x < BLOCK.2 + rx;
                let near_y = y + ry >= BLOCK.1 && y < BLOCK.3 + ry;
                if !(near_x && near_y) && alpha_of(&out0, x, y) != 0 {
                    stray.get_or_insert((x, y));
                }
                let inside = (BLOCK.0..BLOCK.2).contains(&x) && (BLOCK.1..BLOCK.3).contains(&y);
                if inside && rx == 0 && alpha_of(&out0, x, y) != 255 {
                    hollowed.get_or_insert((x, y));
                }
            }
        }
        if let Some(p) = stray {
            failures.push(format!("{name}: alpha {p:?} is not 0 outside the picture"));
        }
        if let Some(p) = hollowed {
            failures.push(format!("{name}: alpha {p:?} inside the picture is not 255"));
        }

        // Every setting at its smallest and its largest still renders (a number at min, max; a toggle both ways).
        let h = parse_effect_header(&page_text(name)).unwrap();
        let mut corners: Vec<Vec<u8>> = Vec::new();
        for corner in 0..2 {
            let mut p = Map::new();
            for s in &h.settings {
                match &s.kind {
                    SettingKind::Number { min, max, .. } => {
                        p.insert(s.name.clone(), json!(if corner == 0 { min } else { max }));
                    }
                    SettingKind::Toggle { .. } => {
                        p.insert(s.name.clone(), json!(corner == 1));
                    }
                    SettingKind::Color { .. } => {
                        p.insert(
                            s.name.clone(),
                            json!(if corner == 0 { "#ffffff" } else { "#ff0000" }),
                        );
                    }
                    SettingKind::Choice { options, .. } => {
                        p.insert(s.name.clone(), json!(options[0]));
                    }
                }
            }
            let mut out = Vec::new();
            worker
                .draw(&meta(3, vec![p]), &px, &mut out)
                .await
                .unwrap_or_else(|e| panic!("{name} at corner {corner}: {e:?}"));
            assert_eq!(out.len(), px.len(), "{name} corner {corner}");
            corners.push(out);
        }
        if corners[0] == corners[1] {
            failures.push(format!(
                "{name}: its settings at min and at max draw the same picture"
            ));
        }
        // At its largest the effect still draws no alpha beyond its largest reach.
        let (mx, my) = max_reach(name);
        let far = (0..H)
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .find(|&(x, y)| {
                let near_x = x + mx >= BLOCK.0 && x < BLOCK.2 + mx;
                let near_y = y + my >= BLOCK.1 && y < BLOCK.3 + my;
                !(near_x && near_y) && corners[1][((y * W + x) * 4 + 3) as usize] != 0
            });
        if let Some(p) = far {
            failures.push(format!(
                "{name}: at its largest, alpha {p:?} is not 0 beyond its reach"
            ));
        }
        worker.close().await;
    }
    rig.browser.close().await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The neutral setting of each effect gives the picture back, byte for byte.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn neutral_settings_are_the_identity() {
    let rig = rig(false).await;
    let root = std::env::temp_dir().join(format!(
        "ovs-effect-builtins-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    ));
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("neutral");
    std::fs::create_dir_all(dir.join("effects")).unwrap();
    let px = picture();
    let neutral = [
        ("glitch", json!({"strength": 0})),
        ("chromatic-aberration", json!({"amount": 0})),
        ("vignette", json!({"amount": 0})),
        ("film-grain", json!({"amount": 0})),
    ];
    for (name, p) in neutral {
        std::fs::write(dir.join(format!("effects/{name}.html")), page_text(name)).unwrap();
        let path = format!("effects/{name}.html");
        let mut worker = open(&rig, &dir, &[&path], (W, H), default_hold())
            .await
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let mut out = Vec::new();
        for frame in [0, 5] {
            worker
                .draw(&meta(frame, vec![props(p.clone())]), &px, &mut out)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert!(
                out == px,
                "{name} at its neutral setting changed frame {frame}: {}",
                first_diff(&px, &out, W)
            );
        }
        worker.close().await;
    }
    rig.browser.close().await;
}
