//! What a transition lets through: where a clip in it is cut out (a mask, a key, a copy on top), the tracks below show,
//! on every frame of it, in a film as in a still, whichever side the cut-out clip is.
use ovs_project::cuts::{CutLook, cut_look_in, cut_progress};
use ovs_project::{AssetKind, Chroma, Item, Mask, State};
use ovs_render::compose::graph::Only;
use ovs_render::scene::CancellationToken;
use ovs_render::{Range, TimelineRenderReq};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::cuts::{BLUE, Dir, H, RED, W, asset, clip, drawn, flat, into, made, mix, near};
use crate::cuts::{options, project, raw, set_of};

const BELOW: [f64; 3] = [180.0, 170.0, 40.0];
const OUT: (usize, usize) = (160, 90);

#[derive(Clone, Copy, Debug, PartialEq)]
enum CutOut {
    Mask,
    Key,
}

/// `BELOW` on a track of its own under a clip all red and one that is blue below its middle and cut out above it, 20
/// frames each. The cut-out one comes first with `first`; with `held` it has no footage past the cut.
async fn pair(dir: &Dir, cut_out: CutOut, first: bool, held: bool) -> (State, String) {
    let lossless = ["-c:v", "ffv1", "-frames:v", "60"];
    let film = |top: &str, bottom: &str| {
        format!(
            "color=c={top}:s={W}x{H}:r=30:d=2,format=gbrp,drawbox=x=0:y=ih/2:w=iw:h=ih/2:t=fill:color={bottom}"
        )
    };
    let blue = made(dir, "blue.mkv", &film("0x283cc8", "0x283cc8"), &lossless).await;
    let half = made(dir, "half.mkv", &film("black", "white"), &lossless).await;
    let screen = made(dir, "screen.mkv", &film("0x00ff00", "0x283cc8"), &lossless).await;
    let red = flat(dir, "red.png", "0xc82828").await;
    let below = flat(dir, "below.png", "0xb4aa28").await;
    let mut half = asset("half", &half, AssetKind::Video, 60);
    (half.mask_from_sec, half.mask_to_sec) = (Some(0.0), Some(2.0));
    let (red_at, cut_at) = if first { (20, 0) } else { (0, 20) };
    let from = match (held, first) {
        (false, _) => 20,
        (true, true) => 40,
        (true, false) => 0,
    };
    let source = if cut_out == CutOut::Key {
        "screen"
    } else {
        "blue"
    };
    let mut c = clip("c", cut_at, source, (from, from + 20));
    match cut_out {
        CutOut::Mask => {
            c.mask = Some(Mask {
                asset: "half".into(),
                invert: false,
                feather: 0.0,
                grow: 0.0,
            });
        }
        CutOut::Key => {
            c.chroma = Some(Chroma {
                color: "#00ff00".into(),
                range: 0.2,
                edge: 0.1,
                spill: 0.0,
            });
        }
    }
    let r = clip("r", red_at, "red", (0, 20));
    let items = if first { [c, r] } else { [r, c] };
    let (mut state, seq) = project(
        vec![
            asset("blue", &blue, AssetKind::Video, 60),
            asset("screen", &screen, AssetKind::Video, 60),
            half,
            asset("red", &red, AssetKind::Image, 300),
            asset("below", &below, AssetKind::Image, 300),
        ],
        items.map(Item::Clip).into(),
        vec![],
    );
    let q = state.sequences.get_mut(&seq).unwrap();
    let mut under = q.tracks[0].clone();
    under.id = "under".into();
    under.items = vec![Item::Clip(clip("under", 0, "below", (0, 40)))];
    q.tracks.insert(0, under);
    (state, seq)
}

/// The item with this id, a clip.
fn edit<'a>(state: &'a mut State, seq: &str, id: &str) -> &'a mut ovs_project::ClipItem {
    let q = state.sequences.get_mut(seq).unwrap();
    let all = q.tracks.iter_mut().flat_map(|t| &mut t.items);
    all.filter_map(|i| match i {
        Item::Clip(c) if c.id == id => Some(c),
        _ => None,
    })
    .next()
    .unwrap()
}

/// Frames `start..end` at 160×90, as a function of frame and pixel.
async fn seen(
    dir: &Dir,
    state: &State,
    seq: &str,
    (start, end): (i64, i64),
) -> impl Fn(i64, usize, usize) -> [u8; 3] + use<> {
    let mut o = options(start, end, Only::Video);
    (o.width, o.height) = (OUT.0 as f64, OUT.1 as f64);
    (o.project_width, o.project_height) = (Some(W as f64), Some(H as f64));
    let n = (end - start).to_string();
    let how = ["-frames:v", &n, "-f", "rawvideo", "-pix_fmt", "rgb24"];
    let b = raw(dir, state, seq, &o, &how).await;
    move |n, x, y| {
        let i = (((n - start) as usize * OUT.1 + y) * OUT.0 + x) * 3;
        [b[i], b[i + 1], b[i + 2]]
    }
}

/// What a pixel (of 320×180) shows on frame `n`; none where a moving edge is near.
fn wanted(
    kind: &str,
    settings: &Value,
    first: bool,
    n: i64,
    x: usize,
    y: usize,
) -> Option<[f64; 3]> {
    let set = set_of(settings);
    let look = cut_look_in(
        kind,
        set.as_ref(),
        cut_progress(14, 26, n as f64),
        1.0 / 12.0,
    );
    let cut_out = if y < H / 2 { BELOW } else { BLUE };
    let sides = if first {
        (cut_out, RED)
    } else {
        (RED, cut_out)
    };
    if let CutLook::Mix {
        mix: m,
        wash: Some(w),
        ..
    } = &look
    {
        // The colour a dip goes through covers what the pictures cover, no more.
        let covered = match (y < H / 2, first) {
            (false, _) => 1.0,
            (true, true) => *m,
            (true, false) => 1.0 - m,
        };
        let c = mix(sides.0, sides.1, *m);
        let hex = |i: usize| f64::from(u8::from_str_radix(&w.color[i..i + 2], 16).unwrap());
        let washed = [1, 3, 5].map(hex);
        return Some(std::array::from_fn(|i| {
            let straight = c[i] - (1.0 - covered) * BELOW[i];
            straight * (1.0 - w.amount)
                + covered * w.amount * washed[i]
                + (1.0 - covered) * BELOW[i]
        }));
    }
    let slack = match &look {
        CutLook::Strip { blur, .. } => 6 + (blur * W as f64 * 4.0) as usize,
        _ => 4,
    };
    let at = |x: usize| drawn(&look, sides, x, y);
    let want = at(x);
    let steady = [x.saturating_sub(slack), (x + slack).min(W - 1)]
        .iter()
        .all(|&x| (0..3).all(|i| (at(x)[i] - want[i]).abs() < 24.0));
    steady.then_some(want)
}

fn check(
    see: &impl Fn(i64, usize, usize) -> [u8; 3],
    frames: std::ops::Range<i64>,
    (kind, settings, first): (&str, &Value, bool),
    about: &str,
) -> Vec<String> {
    let mut wrong = vec![];
    for n in frames {
        let mut looked = 0;
        for (x, y) in [4, 24, 50, 79, 100, 130, 155]
            .iter()
            .flat_map(|&x| [(x, 20), (x, 70)])
        {
            let Some(want) = wanted(kind, settings, first, n, x * 2, y * 2) else {
                continue;
            };
            looked += 1;
            let got = see(n, x, y);
            if !near(got, want, 8.0) {
                wrong.push(format!(
                    "{about} {kind} {settings}, cut out first: {first}, frame {n} at {x},{y}: {got:?}, not {want:.0?}"
                ));
            }
        }
        assert!(
            looked > 1,
            "{kind} {settings} frame {n}: {looked} looked at"
        );
    }
    wrong
}

fn kinds() -> Vec<(&'static str, Value)> {
    let blur = json!({"motionBlur": 100});
    vec![
        ("dissolve", json!(null)),
        ("dip", json!(null)),
        ("push", json!(null)),
        ("push", blur.clone()),
        ("wipe", json!(null)),
        ("wipe", blur.clone()),
        ("zoom", json!(null)),
        ("zoom", blur.clone()),
        ("whip", json!(null)),
        ("whip", blur),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_mask_or_a_key_cuts_out_shows_the_tracks_below_all_through_a_transition() {
    let mut wrong = vec![];
    for cut_out in [CutOut::Mask, CutOut::Key] {
        for first in [false, true] {
            let dir = Dir::new();
            let (mut state, seq) = pair(&dir, cut_out, first, false).await;
            for (kind, settings) in kinds() {
                let (a, b) = if first { ("c", "r") } else { ("r", "c") };
                edit(&mut state, &seq, a).transition = Some(into(b, kind, 12, &settings));
                let about = format!("{cut_out:?}");
                let case = (kind, &settings, first);
                if cut_out == CutOut::Mask {
                    let see = seen(&dir, &state, &seq, (15, 24)).await;
                    wrong.extend(check(&see, 15..24, case, &about));
                } else {
                    // Before the cut and after it, each a still.
                    for n in [17, 22] {
                        let see = seen(&dir, &state, &seq, (n, n + 1)).await;
                        wrong.extend(check(&see, n..n + 1, case, &about));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// No footage past the cut: the frame that stands still keeps its own mask.
#[tokio::test(flavor = "multi_thread")]
async fn a_picture_that_stands_still_past_its_footage_is_cut_out_too() {
    let mut wrong = vec![];
    for first in [false, true] {
        let dir = Dir::new();
        let (mut state, seq) = pair(&dir, CutOut::Mask, first, true).await;
        let (a, b) = if first { ("c", "r") } else { ("r", "c") };
        for kind in ["dissolve", "push"] {
            edit(&mut state, &seq, a).transition = Some(into(b, kind, 12, &json!(null)));
            let see = seen(&dir, &state, &seq, (15, 24)).await;
            wrong.extend(check(&see, 15..24, (kind, &json!(null), first), "held"));
            for n in [17, 22] {
                let see = seen(&dir, &state, &seq, (n, n + 1)).await;
                wrong.extend(check(
                    &see,
                    n..n + 1,
                    (kind, &json!(null), first),
                    "held still",
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Fades of a cut-out clip, and of a clip beside it, go to what is below; a copy on top covers the transition under it.
#[tokio::test(flavor = "multi_thread")]
async fn fades_beside_a_cut_out_clip_and_a_copy_on_top_show_what_is_below() {
    let dir = Dir::new();
    let (mut state, seq) = pair(&dir, CutOut::Mask, false, false).await;
    edit(&mut state, &seq, "r").fade_out = Some(10);
    edit(&mut state, &seq, "c").fade_in = Some(10);
    let see = seen(&dir, &state, &seq, (10, 30)).await;
    for n in 10..30 {
        let v = if n < 20 {
            (19 - n) as f64 / 10.0
        } else {
            (n - 20) as f64 / 10.0
        };
        for (y, cover) in [
            (20, if n < 20 { RED } else { BELOW }),
            (70, if n < 20 { RED } else { BLUE }),
        ] {
            let (got, want) = (see(n, 60, y), mix(BELOW, cover, v));
            assert!(
                near(got, want, 8.0),
                "fade, frame {n} at {y}: {got:?}, not {want:?}"
            );
        }
    }
    // The whole clip dissolves in; its cut-out copy stands on a track above, fading in.
    let (c, r) = (edit(&mut state, &seq, "c"), "r");
    let mut copy = c.clone();
    (c.mask, c.fade_in) = (None, None);
    (copy.id, copy.linked_to, copy.fade_in) = ("copy".into(), Some("c".into()), Some(10));
    let a = edit(&mut state, &seq, r);
    (a.fade_out, a.transition) = (None, Some(into("c", "dissolve", 12, &json!(null))));
    let q = state.sequences.get_mut(&seq).unwrap();
    let mut above = q.tracks[0].clone();
    (above.id, above.items) = ("above".into(), vec![Item::Clip(copy)]);
    q.tracks.insert(2, above);
    let see = seen(&dir, &state, &seq, (15, 24)).await;
    for n in 15..24 {
        let under = mix(RED, BLUE, cut_progress(14, 26, n as f64));
        let v = if n < 20 { 0.0 } else { (n - 20) as f64 / 10.0 };
        for (y, want) in [(20, under), (70, mix(under, BLUE, v))] {
            let got = see(n, 60, y);
            assert!(
                near(got, want, 8.0),
                "copy, frame {n} at {y}: {got:?}, not {want:?}"
            );
        }
    }
}

/// A page that uncovers the second picture from the left, and leaves both as they are.
const PLAIN: &str = r##"<!-- ovs-effect: {"title": "Plain", "about": "Uncovers the next picture.", "alpha": true, "settings": [{"name": "progress", "kind": "number", "min": 0, "max": 1, "default": 0.5}, {"name": "side", "kind": "choice", "options": ["from", "to"], "default": "to"}]} -->
<!doctype html>
<html><head><meta charset="utf-8"></head><body>
<script>
ovs.shader({glsl: `
void main() {
  vec4 c = texture(ovs_input, ovs_uv);
  bool on = side == 0 ? ovs_uv.x >= progress : ovs_uv.x < progress;
  ovs_color = on ? c : vec4(0.0);
}
`})
</script>
</body></html>
"##;

#[tokio::test(flavor = "multi_thread")]
async fn a_transition_page_of_a_cut_out_clip_shows_the_tracks_below() {
    let mut wrong = vec![];
    for (cut_out, first) in [
        (CutOut::Mask, false),
        (CutOut::Mask, true),
        (CutOut::Key, false),
    ] {
        let dir = Dir::new();
        std::fs::create_dir_all(dir.0.join("effects")).unwrap();
        std::fs::write(dir.0.join("effects/plain.html"), PLAIN).unwrap();
        let (mut state, seq) = pair(&dir, cut_out, first, false).await;
        let (a, b) = if first { ("c", "r") } else { ("r", "c") };
        edit(&mut state, &seq, a).transition =
            Some(into(b, "effects/plain.html", 12, &json!(null)));
        let (progress, _) = tokio::sync::mpsc::channel(4096);
        let r = ovs_render::render_timeline(TimelineRenderReq {
            project_dir: dir.0.clone(),
            state: Arc::new(state.clone()),
            seq_id: seq.clone(),
            preset: crate::render_timeline::small(),
            out_file: dir.0.join("out.mp4"),
            chunk_sec: None,
            cancel: CancellationToken::new(),
            progress,
            runtime_js: ovs_render::scene::scene_runtime_path(),
            range: Some(Range { start: 16, end: 24 }),
        })
        .await
        .unwrap();
        let film = made_from(&dir, &r.out_file).await;
        for n in [17i64, 22] {
            let p = cut_progress(14, 26, n as f64);
            for (x, y) in [20usize, 80, 160, 240, 300]
                .iter()
                .flat_map(|&x| [(x, 40), (x, 140)])
            {
                let at = (x as f64 + 0.5) / W as f64;
                if (at - p).abs() < 0.05 {
                    continue;
                }
                let cut_side = (at < p) != first;
                let want = match (cut_side, y < H / 2) {
                    (false, _) => RED,
                    (true, true) => BELOW,
                    (true, false) => BLUE,
                };
                let i = ((n - 16) as usize * W * H + y * W + x) * 3;
                let got = [film[i], film[i + 1], film[i + 2]];
                if !near(got, want, 14.0) {
                    wrong.push(format!(
                        "{cut_out:?} first {first} frame {n} at {x},{y}: {got:?}, not {want:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The film's frames, 320×180 of rgb24.
async fn made_from(dir: &Dir, film: &std::path::Path) -> Vec<u8> {
    let out = dir.0.join("back.raw");
    let size = format!("scale={W}x{H}:flags=area,format=rgb24");
    let mut args: Vec<std::ffi::OsString> = ["-y", "-hide_banner", "-i"].map(Into::into).into();
    args.push(film.into());
    args.extend(["-vf", &size, "-f", "rawvideo"].map(Into::into));
    args.push(out.clone().into());
    crate::cuts::ffmpeg(args, "read back").await;
    std::fs::read(out).unwrap()
}
