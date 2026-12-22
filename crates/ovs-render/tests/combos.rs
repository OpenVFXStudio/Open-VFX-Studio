//! The parts of the editor together, two by two, in the one order they apply in (ARCHITECTURE.md, "The order things apply
//! in", in Open-VFX-Studio-dev): a clip's own look before its transition, what lies above after it; and that a chunk
//! border leaves no trace: once with all of it together, and two by two where that one has none of it.
use ovs_project::cuts::cut_progress;
use ovs_project::{AssetKind, Item, Keyed, Mask, State};
use ovs_render::compose::graph::{Only, SpeedSound, build_graph_on};
use ovs_render::{GraphOptions, resolve_timeline};
use serde_json::{Value, json};

use crate::cuts::{
    BLUE, Dir, Film, H, RED, W, asset, clip, counting, film, film_of, film_of_layers, flat, hears,
    into, level, loud, loud_of, made, mix, near, options, project, tone,
};

fn read<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).unwrap()
}

/// Twice as bright, cut off at white: what one stop of exposure does.
fn brighter(c: [f64; 3]) -> [f64; 3] {
    c.map(|v| (v * 2.0).min(255.0))
}

/// A track of its own above the first one.
fn above(state: &mut State, seq: &str, id: &str, items: Vec<Item>) {
    let q = state.sequences.get_mut(seq).unwrap();
    let mut t = q.tracks[0].clone();
    (t.id, t.items) = (id.into(), items);
    let at = q
        .tracks
        .iter()
        .rposition(|t| t.kind == ovs_project::TrackKind::Video);
    q.tracks.insert(at.unwrap() + 1, t);
}

fn adjustment(id: &str, start: i64, duration: i64, more: Value) -> Item {
    let mut v = json!({ "type": "adjustment", "id": id, "start": start, "version": 1, "duration": duration });
    v.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    read(v)
}

/// A move that stands still: the whole picture at `scale`.
fn sized(scale: f64) -> Value {
    json!({ "effects": [{ "id": "z", "effect": "zoomPunch", "on": true,
        "settings": { "at": 0, "length": 1, "strength": 1 }, "channels": { "scale": [{ "f": 0, "v": scale }] } }] })
}

/// Red for 20 frames, then blue for 20, `kind` on the cut for 12 (frames 14..26).
async fn pair(dir: &Dir, kind: &str, settings: Value) -> (State, String) {
    let red = flat(dir, "red.png", "0xc82828").await;
    let blue = flat(dir, "blue.png", "0x283cc8").await;
    let mut a = clip("a", 0, "r", (0, 20));
    a.transition = Some(into("b", kind, 12, &settings));
    project(
        vec![
            asset("r", &red, AssetKind::Image, 300),
            asset("b", &blue, AssetKind::Image, 300),
        ],
        vec![Item::Clip(a), Item::Clip(clip("b", 20, "b", (0, 20)))],
        vec![],
    )
}

fn first_clip<'a>(state: &'a mut State, seq: &str, n: usize) -> &'a mut ovs_project::ClipItem {
    match &mut state.sequences.get_mut(seq).unwrap().tracks[0].items[n] {
        Item::Clip(c) => c,
        other => panic!("{other:?}"),
    }
}

/// How far through the transition of [`pair`] frame `n` is.
fn through(n: usize) -> f64 {
    match n {
        0..14 => 0.0,
        14..26 => cut_progress(14, 26, n as f64),
        _ => 1.0,
    }
}

/// One render of frames `0..end` and the same in two parts, cut at each of `at`.
async fn no_trace(
    dir: &Dir,
    state: &State,
    seq: &str,
    o: &dyn Fn(i64, i64) -> GraphOptions,
    end: i64,
    at: &[i64],
) -> Film {
    traces(dir, state, seq, o, end, at, 0).await
}

/// How far a level may move where the picture is even: what rounding to 8-bit YUV and back does. A wrong matrix would
/// show here.
const EVEN: u8 = 2;

/// Whether the picture is one colour for 8 pixels around byte `i` of the frame `p`: further than the scaler reaches to
/// halve the colour's size and to double it again.
fn even(p: &[u8], i: usize) -> bool {
    let (x, y, c) = (i / 3 % W, i / 3 / W, i % 3);
    let rows = y.saturating_sub(8)..(y + 9).min(H);
    rows.into_iter().all(|v| {
        let mut across = x.saturating_sub(8)..(x + 9).min(W);
        across.all(|u| p[(v * W + u) * 3 + c].abs_diff(p[i]) <= 1)
    })
}

/// [`no_trace`], a level of any pixel apart by `by` at most, and by [`EVEN`] where the picture is even.
async fn traces(
    dir: &Dir,
    state: &State,
    seq: &str,
    o: &dyn Fn(i64, i64) -> GraphOptions,
    end: i64,
    at: &[i64],
    by: u8,
) -> Film {
    let whole = film_of(dir, state, seq, &o(0, end)).await;
    let mut found = vec![];
    for at in at {
        let mut parts = film_of(dir, state, seq, &o(0, *at)).await.0;
        parts.extend(film_of(dir, state, seq, &o(*at, end)).await.0);
        assert_eq!(whole.0.len(), parts.len(), "cut at {at}");
        let size = W * H * 3;
        let frames = whole.0.chunks(size).zip(parts.chunks(size));
        for (n, (a, b)) in frames.enumerate() {
            let apart = |(a, b): (&u8, &u8)| a.abs_diff(*b);
            let most = a.iter().zip(b).map(apart).max().unwrap_or(0);
            if most > by {
                let count = a.iter().zip(b).filter(|(a, b)| a != b).count();
                found.push(format!("cut at {at}, frame {n}: {most} in {count}"));
            }
            let off = (0..size).filter(|&i| a[i].abs_diff(b[i]) > EVEN);
            let wrong = off.filter(|&i| even(a, i)).count();
            if wrong > 0 {
                found.push(format!("cut at {at}, frame {n}: {wrong} in even places"));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
    whole
}

/// A clip's grade is its own: it is in the picture that goes into the transition.
#[tokio::test(flavor = "multi_thread")]
async fn a_graded_clip_crosses_over_as_it_looks() {
    let dir = Dir::new();
    let (mut state, seq) = pair(&dir, "dissolve", json!(null)).await;
    first_clip(&mut state, &seq, 0).color = Some(read(json!({ "exposure": 1 })));
    let film = film(&dir, &state, &seq, 0, 40).await;
    for n in 0..40 {
        let want = mix(brighter(RED), BLUE, through(n));
        let got = film.at(n, 100, 90);
        assert!(near(got, want, 7.0), "frame {n}: {got:?}, not {want:?}");
    }
}

/// A LUT that comes in slowly has filters of its own in the chain (its commands and those behind it wait for its two
/// copies): the fade behind it and the transition after it stay in step.
#[tokio::test(flavor = "multi_thread")]
async fn a_lut_coming_in_keeps_step_with_a_fade_and_a_transition() {
    use ovs_render::compose::grade::{lut_files, luts_of};
    let dir = Dir::new();
    let (mut state, seq) = pair(&dir, "dissolve", json!(null)).await;
    let mut cube = "LUT_3D_SIZE 2\n".to_string();
    for i in 0..8 {
        let at = |bit: i32| 1 - (i >> bit & 1);
        cube += &format!("{} {} {}\n", at(0), at(1), at(2));
    }
    std::fs::create_dir_all(dir.0.join("luts")).unwrap();
    std::fs::write(dir.0.join("luts/negative.cube"), cube).unwrap();
    let a = first_clip(&mut state, &seq, 0);
    a.fade_in = Some(8);
    a.color = Some(read(json!({ "lut": "luts/negative.cube",
        "lutStrength": { "keys": [{ "f": 0, "v": 0 }, { "f": 20, "v": 1 }] } })));
    let layers = resolve_timeline(&state, &seq, options(0, 40, Only::Video).range, "").unwrap();
    let files = lut_files(luts_of(&layers), &dir.0).await.unwrap();
    let o = GraphOptions {
        lut_files: files,
        ..options(0, 40, Only::Video)
    };
    let film = film_of(&dir, &state, &seq, &o).await;
    let negative = RED.map(|v| 255.0 - v);
    for n in 0..40 {
        let own = mix(RED, negative, (n as f64 / 20.0).min(1.0));
        let faded = own.map(|v| v * (n as f64 / 8.0).min(1.0));
        let (got, want) = (film.at(n, 100, 90), mix(faded, BLUE, through(n)));
        assert!(near(got, want, 7.0), "frame {n}: {got:?}, not {want:?}");
    }
}

/// An adjustment clip changes what the transition made, not its two sides (one stop of exposure cuts off at white, so
/// the two differ), also when it begins or ends inside the transition.
#[tokio::test(flavor = "multi_thread")]
async fn an_adjustment_clip_changes_the_transition_beneath_it() {
    let dir = Dir::new();
    let (mut state, seq) = pair(&dir, "dissolve", json!(null)).await;
    let bright = json!({ "color": { "exposure": 1 } });
    above(
        &mut state,
        &seq,
        "adj",
        vec![adjustment("j", 17, 6, bright)],
    );
    let film = film(&dir, &state, &seq, 0, 40).await;
    for n in 0..40 {
        let mixed = mix(RED, BLUE, through(n));
        let want = if (17..23).contains(&n) {
            brighter(mixed)
        } else {
            mixed
        };
        let got = film.at(n, 100, 90);
        assert!(near(got, want, 7.0), "frame {n}: {got:?}, not {want:?}");
    }
}

/// An adjustment clip that makes the picture smaller takes a push along whole: its edge runs inside the smaller picture.
#[tokio::test(flavor = "multi_thread")]
async fn an_adjustment_clip_moves_a_push_as_one_picture() {
    let dir = Dir::new();
    let (mut state, seq) = pair(&dir, "push", json!({ "direction": "left" })).await;
    above(
        &mut state,
        &seq,
        "adj",
        vec![adjustment("j", 0, 40, sized(0.5))],
    );
    let film = film(&dir, &state, &seq, 0, 40).await;
    for n in 0..40 {
        // The blue one comes in from the right; the picture is 80..240 wide.
        let edge = 80.0 + 160.0 * (1.0 - film_shift(n));
        for x in [90usize, 120, 160, 200, 230] {
            if (x as f64 - edge).abs() < 5.0 {
                continue;
            }
            let want = if (x as f64) < edge { RED } else { BLUE };
            let got = film.at(n, x, 90);
            assert!(near(got, want, 8.0), "frame {n} at {x}: {got:?}");
        }
        assert!(near(film.at(n, 40, 90), [0.0; 3], 3.0), "outside, {n}");
        assert!(near(film.at(n, 160, 20), [0.0; 3], 3.0), "over it, {n}");
    }
}
/// How far a push of [`pair`] has moved on frame `n`.
fn film_shift(n: usize) -> f64 {
    use ovs_project::cuts::{CutLook, cut_look};
    match cut_look("push", None, through(n)) {
        CutLook::Strip { shift, .. } => shift,
        other => panic!("{other:?}"),
    }
}

/// A clip at twice its speed plays by its map; its fade, laid on the timeline, goes by the timeline.
#[tokio::test(flavor = "multi_thread")]
async fn a_sped_up_clip_fades_by_the_timeline() {
    let dir = Dir::new();
    let long = counting(&dir, "long.mkv", 40).await;
    let mut a = clip("a", 0, "v", (0, 40));
    a.speed = Some(Keyed::Num(2.0));
    (a.speed_from, a.speed_cut, a.duration) = (Some(0), Some(0), Some(20));
    (a.fade_in, a.fade_out) = (Some(8), Some(5));
    let (state, seq) = project(
        vec![asset("v", &long, AssetKind::Video, 40)],
        vec![Item::Clip(a)],
        vec![],
    );
    let film = film(&dir, &state, &seq, 0, 20).await;
    for n in 0..20i64 {
        let fade = (n as f64 / 8.0).min((19 - n) as f64 / 5.0).min(1.0);
        let (got, want) = (film.grey(n), level(2 * n) * fade);
        assert!((got - want).abs() <= 2.6, "frame {n}: {got}, not {want}");
    }
}

/// A clip in front of a green screen, half of it cut away by its mask, graded, on its way out: the key is on the clip as it
/// was shot (one stop brighter the green would not be that green), and only then comes the grade.
#[tokio::test(flavor = "multi_thread")]
async fn a_keyed_clip_with_a_mask_and_a_grade_crosses_over() {
    let dir = Dir::new();
    let (mut state, seq) = pair(&dir, "dissolve", json!(null)).await;
    let studio = format!(
        "color=c=0x1ec832:s={W}x{H},format=rgb24,drawbox=x=0:y=60:w=320:h=60:color=0x642828:t=fill"
    );
    let screen = made(&dir, "screen.png", &studio, &["-frames:v", "1"]).await;
    let graph = format!(
        "color=c=black:s={W}x{H},format=gray,drawbox=x=0:y=0:w=160:h=180:color=white:t=fill"
    );
    let half = made(&dir, "half.png", &graph, &["-frames:v", "1"]).await;
    let under = flat(&dir, "under.png", "0x504030").await;
    for (id, file) in [("s", &screen), ("m", &half), ("u", &under)] {
        let a = asset(id, file, AssetKind::Image, 300);
        state.project.assets.insert(id.into(), a);
    }
    let a = first_clip(&mut state, &seq, 0);
    a.asset = "s".into();
    a.mask = Some(Mask {
        asset: "m".into(),
        invert: false,
        feather: 0.0,
        grow: 0.0,
    });
    a.chroma = Some(read(
        json!({ "color": "#1ec832", "range": 0.3, "edge": 0.1, "spill": 0 }),
    ));
    a.color = Some(read(json!({ "exposure": 1 })));
    let q = state.sequences.get_mut(&seq).unwrap();
    let mut below = q.tracks[0].clone();
    below.id = "below".into();
    below.items = vec![Item::Clip(clip("under", 0, "u", (0, 40)))];
    q.tracks.insert(0, below);
    let video = |a, b| options(a, b, Only::Video);
    let film = no_trace(&dir, &state, &seq, &video, 40, &[15]).await;
    let (person, under) = ([200.0, 80.0, 80.0], [80.0, 64.0, 48.0]);
    for n in 0..40 {
        let m = through(n);
        for (what, x, y, from) in [
            ("person", 60, 90, person),
            ("screen", 60, 20, under),
            ("cut away", 260, 90, under),
        ] {
            let (got, want) = (film.at(n, x, y), mix(from, BLUE, m));
            assert!(
                near(got, want, 8.0),
                "{what}, frame {n}: {got:?}, not {want:?}"
            );
        }
    }
}

/// Drawn masks on a clip whose LUT comes in slowly while it fades and grows: every command goes to its filter once, before
/// the masks or behind them.
#[tokio::test(flavor = "multi_thread")]
async fn drawn_masks_keep_step_with_a_lut_coming_in_and_a_fade() {
    use ovs_render::compose::grade::{lut_files, luts_of};
    let dir = Dir::new();
    let (mut state, seq) = pair(&dir, "dissolve", json!(null)).await;
    let mut cube = "LUT_3D_SIZE 2\n".to_string();
    for i in 0..8 {
        let at = |bit: i32| 1 - (i >> bit & 1);
        cube += &format!("{} {} {}\n", at(0), at(1), at(2));
    }
    std::fs::create_dir_all(dir.0.join("luts")).unwrap();
    std::fs::write(dir.0.join("luts/negative.cube"), cube).unwrap();
    let a = first_clip(&mut state, &seq, 0);
    a.fade_in = Some(8);
    a.color = Some(read(json!({ "lut": "luts/negative.cube",
        "lutStrength": { "keys": [{ "f": 0, "v": 0 }, { "f": 20, "v": 1 }] } })));
    a.transform.scale = read(json!({ "keys": [{ "f": 0, "v": 0.5 }, { "f": 26, "v": 1 }] }));
    // 160 wide about the middle, before the clip's own size.
    a.shapes = Some(read(
        json!([{ "id": "r", "kind": "rect", "x": 0, "y": 0, "w": 160, "h": 180 }]),
    ));
    let layers = resolve_timeline(&state, &seq, options(0, 40, Only::Video).range, "").unwrap();
    let files = lut_files(luts_of(&layers), &dir.0).await.unwrap();
    let video = |a, b| GraphOptions {
        lut_files: files.clone(),
        ..options(a, b, Only::Video)
    };
    let film = no_trace(&dir, &state, &seq, &video, 40, &[5, 17]).await;
    let negative = RED.map(|v| 255.0 - v);
    for n in 0..40 {
        let own = mix(RED, negative, (n as f64 / 20.0).min(1.0));
        let faded = own.map(|v| v * (n as f64 / 8.0).min(1.0));
        let half = 80.0 * (0.5 + 0.5 * (n as f64 / 26.0).min(1.0));
        for x in [90usize, 100, 110, 130, 160] {
            let from = (160 - x) as f64;
            if (from - half).abs() < 4.0 {
                continue;
            }
            let inside = if from < half { faded } else { [0.0; 3] };
            let (got, want) = (film.at(n, x, 90), mix(inside, BLUE, through(n)));
            assert!(
                near(got, want, 7.0),
                "frame {n} at {x}: {got:?}, not {want:?}"
            );
        }
    }
}

/// Everything at once, cut everywhere: speed, keys, grade, fade, transition, blend, an adjustment clip that moves and a
/// hidden area above.
#[tokio::test(flavor = "multi_thread")]
async fn a_chunk_border_leaves_no_trace_in_all_of_it_together() {
    all_together(&["dissolve"], None, &[3, 12, 15, 20, 24, 28, 35], 0).await;
    let others = ["push", "wipe", "whip", "zoom"];
    all_together(&others, None, &[12, 20], 0).await;
}

/// A picture that blends turns all of its chunk to RGB and back, before its first frame too, as it always has: a chunk
/// without it is a few levels off there, never more. The colour has half the picture's size, so on the way to RGB and
/// back an edge lends its colour to what is beside it (5 levels were seen, doubled by the exposure here); where the
/// picture is even only the rounding is left ([`EVEN`]).
#[tokio::test(flavor = "multi_thread")]
async fn a_chunk_border_beside_a_blend_shows_a_few_levels_at_most() {
    let screen = Some(ovs_project::Blend::Screen);
    all_together(&["dissolve"], screen, &[3, 12, 20], 6).await;
}

async fn all_together(kinds: &[&str], blend: Option<ovs_project::Blend>, at: &[i64], by: u8) {
    let dir = Dir::new();
    let long = counting(&dir, "long.mkv", 40).await;
    for kind in kinds {
        let (mut state, seq) = pair(&dir, kind, json!(null)).await;
        state
            .project
            .assets
            .insert("v".into(), asset("v", &long, AssetKind::Video, 40));
        {
            let a = first_clip(&mut state, &seq, 0);
            a.asset = "v".into();
            a.speed = Some(Keyed::Num(1.5));
            (a.r#in, a.out) = (0, 30);
            (a.speed_from, a.speed_cut, a.duration) = (Some(0), Some(0), Some(20));
            a.fade_in = Some(6);
            a.color = Some(read(
                json!({ "exposure": { "keys": [{ "f": 0, "v": 0 }, { "f": 25, "v": 1 }] }, "saturation": 0.3 }),
            ));
            a.transform.scale =
                read(json!({ "keys": [{ "f": 0, "v": 0.6 }, { "f": 25, "v": 1 }] }));
        }
        let b = first_clip(&mut state, &seq, 1);
        b.fade_out = Some(9);
        b.transform.blend = blend;
        let shake = json!({ "color": { "contrast": 0.3 }, "effects": [{ "id": "s", "effect": "shake", "on": true,
            "settings": { "at": 0, "length": 20, "strength": 1 },
            "channels": { "x": [{ "f": 0, "v": -8 }, { "f": 20, "v": 9 }], "scale": [{ "f": 0, "v": 1 }, { "f": 20, "v": 1.2 }] } }] });
        above(
            &mut state,
            &seq,
            "adj",
            vec![adjustment("j", 11, 20, shake)],
        );
        let hidden = read(
            json!({ "type": "blur", "id": "h", "start": 9, "version": 1, "duration": 12,
            "region": { "x": 40, "y": 30, "w": 80, "h": 60 }, "kind": "blur", "strength": 8 }),
        );
        above(&mut state, &seq, "hide", vec![hidden]);
        let video = |a, b| options(a, b, Only::Video);
        traces(&dir, &state, &seq, &video, 40, at, by).await;
    }
}

/// A clip graded on one colour alone, pushed out with motion blur under two captions of their own look, the upper one
/// moved over the lower and its words lit as they are said. The push blurs the picture as graded (it is what the same
/// push makes of a picture that already looks so), and the captions stand still and sharp over it, at a chunk border too.
#[tokio::test(flavor = "multi_thread")]
async fn a_picked_colour_goes_through_a_blurred_push_beneath_stacked_captions() {
    use ovs_render::compose::grade::{lut_files, luts_of};
    use ovs_render::scene::{CancellationToken, scene_runtime_path};
    use ovs_render::{CaptionSizes, CaptionStack, draw_captions};
    let dir = Dir::new();
    let push = json!({ "direction": "left", "motionBlur": 100 });
    let (mut state, seq) = pair(&dir, "push", push).await;
    // Red and green in turns, so that the blur of the way it moves shows.
    let stripes = |red: &str| {
        let bar = |x: i32| format!("drawbox=x={x}:y=0:w=80:h=180:color={red}:t=fill");
        format!(
            "color=c=0x28a03c:s={W}x{H},format=rgb24,{},{}",
            bar(0),
            bar(160)
        )
    };
    let still = ["-frames:v", "1"];
    let shot = made(&dir, "shot.png", &stripes("0xc82828"), &still).await;
    let shot = asset("r", &shot, AssetKind::Image, 300);
    state.project.assets.insert("r".into(), shot);
    let one = json!({ "saturation": -1, "pick": "#c82828", "pickRange": 0.2, "pickEdge": 0.1 });
    first_clip(&mut state, &seq, 0).color = Some(read(one));
    let bare = state.clone();
    for (id, text) in [("c1", "Under"), ("c2", "One two")] {
        let mut line = json!({ "type": "caption", "id": id, "start": 0, "version": 1, "duration": 40, "text": text,
            "style": "default", "look": { "size": 24, "background": "#101010", "backgroundOpacity": 100, "spoken": "color" } });
        if id == "c2" {
            line["words"] = json!([{ "text": "One", "start": 0, "end": 18 }, { "text": " two", "start": 18, "end": 40 }]);
        }
        let q = state.sequences.get_mut(&seq).unwrap();
        let mut t = q.tracks[0].clone();
        (t.id, t.kind, t.items) = (id.into(), ovs_project::TrackKind::Caption, vec![read(line)]);
        q.tracks.push(t);
    }
    let sizes = CaptionSizes {
        width: W as u32,
        height: H as u32,
        out_width: W as u32,
        out_height: H as u32,
    };
    let shown = async |state: &State, from: i64, to: i64| {
        let mut o = options(from, to, Only::Video);
        let mut layers = resolve_timeline(state, &seq, o.range, "").unwrap();
        let stack = CaptionStack::of(state, &seq, sizes).unwrap();
        let every = layers.iter().chain(stack.needed(&layers));
        let (runtime, on) = (scene_runtime_path(), CancellationToken::new());
        let files = draw_captions(every, &dir.0, sizes, &runtime, &on)
            .await
            .unwrap();
        stack.shifts(&files).apply(&mut layers);
        o.caption_files = files;
        o.lut_files = lut_files(luts_of(&layers), &dir.0).await.unwrap();
        film_of_layers(&dir, &layers, &o).await
    };
    let under = shown(&bare, 0, 40).await;

    // The red went grey, the green stayed.
    let (grey, green) = (under.at(5, 40, 20), under.at(5, 120, 20));
    assert!(
        grey[0].abs_diff(grey[1]) < 6 && grey[1].abs_diff(grey[2]) < 6,
        "{grey:?}"
    );
    assert!(near(green, [40.0, 160.0, 60.0], 6.0), "{green:?}");
    // The same push of a picture that looks so already.
    let [r, g, b] = grey;
    let ready = made(
        &dir,
        "ready.png",
        &stripes(&format!("0x{r:02x}{g:02x}{b:02x}")),
        &still,
    )
    .await;
    let ready = asset("r", &ready, AssetKind::Image, 300);
    let mut plain = bare.clone();
    plain.project.assets.insert("r".into(), ready);
    first_clip(&mut plain, &seq, 0).color = None;
    let plain = shown(&plain, 0, 40).await;
    let pure = [grey.map(f64::from), green.map(f64::from), BLUE];
    let mut blurred = 0;
    for n in 0..40 {
        for x in (4..W).step_by(4) {
            let (got, want) = (under.at(n, x, 20), plain.at(n, x, 20));
            assert!(
                near(got, want.map(f64::from), 8.0),
                "frame {n} at {x}: {got:?}, not {want:?}"
            );
            blurred += usize::from(!pure.iter().any(|c| near(got, *c, 12.0)));
        }
    }
    assert!(blurred > 60, "no blur: {blurred}");

    // The boxes of the two captions: the rows with their ground in them, which the picture has none of.
    let film = shown(&state, 0, 40).await;
    let ground = |n: usize, x: usize, y: usize| near(film.at(n, x, y), [16.0; 3], 6.0);
    let rows: Vec<usize> = (0..H)
        .filter(|&y| (0..W).any(|x| ground(3, x, y)))
        .collect();
    let gap = rows.windows(2).filter(|w| w[1] > w[0] + 1).count();
    assert!(rows.len() > 40 && gap <= 1, "{rows:?}");
    for n in 0..40 {
        // The picture above the captions is the picture without them.
        for (y, x) in (0..rows[0] - 8)
            .step_by(6)
            .flat_map(|y| (0..W).step_by(8).map(move |x| (y, x)))
        {
            assert!(
                near(film.at(n, x, y), under.at(n, x, y).map(f64::from), 2.0),
                "frame {n}: {x} {y}"
            );
        }
        // Where there is ground in the boxes, it stays: nothing of the push gets into it.
        for (y, x) in rows
            .iter()
            .flat_map(|&y| (W / 2 - 24..W / 2 + 24).map(move |x| (y, x)))
        {
            let inside = |y: usize| (y - 2..y + 3).all(|v| rows.contains(&v));
            if inside(y) && (x - 2..x + 3).all(|u| ground(3, u, y) && ground(30, u, y)) {
                assert!(
                    ground(n, x, y),
                    "frame {n} at {x} {y}: {:?}",
                    film.at(n, x, y)
                );
            }
        }
    }
    let mut parts = shown(&state, 0, 19).await.0;
    parts.extend(shown(&state, 19, 40).await.0);
    let most = film.0.iter().zip(&parts).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(most <= Some(2), "a chunk border shows: {most:?}");
}

/// A shaken clip steadied, with a mask that shakes with it, played faster, graded on one colour alone and pushed out with
/// motion blur, is what the same clip makes that was never shaken: steadying comes first, all the rest works on its still
/// picture. Through the whole renderer, with a chunk border inside the push.
#[tokio::test(flavor = "multi_thread")]
async fn a_steadied_clip_goes_through_all_the_rest_as_a_still_one() {
    use ovs_media::track::steady;
    use ovs_render::effects::steady_moves;
    use ovs_render::scene::{CancellationToken, scene_runtime_path};
    use ovs_render::{TimelineRenderReq, render_timeline};
    let dir = Dir::new();
    let (still, shaken) = (
        ("40", "40"),
        ("40-round(6*sin(n*1.3))", "40-round(4*cos(n*2.1))"),
    );
    let film = async |name: &str, what: &str, (x, y): (&str, &str)| {
        let graph = format!("{what},loop=-1:1,setpts=N/30/TB,crop={W}:{H}:x='{x}':y='{y}':exact=1");
        let how = ["-c:v", "ffv1", "-frames:v", "70"];
        let file = made(&dir, name, &graph, &how).await;
        asset(name, &file, AssetKind::Video, 70)
    };
    let pattern = "testsrc2=s=400x260:r=30:d=0.03,format=gbrp";
    let disc =
        "color=c=black:s=400x260:r=30:d=0.03,format=gray,geq=lum='255*lt(hypot(X-200,Y-130),75)'";
    let none = CancellationToken::new();
    let shaky = film("shaky.mkv", pattern, shaken).await;
    let moves = steady_moves(&dir.0, shaky.path.as_ref(), (0, 50), 30.0, &none, None)
        .await
        .unwrap();
    let zoom = steady::zoom_over(&moves, 0..50, 1.0, H as f64 / W as f64, 30.0);
    let films = [
        shaky,
        film("still.mkv", pattern, still).await,
        film("shaky-mask.mkv", disc, shaken).await,
        film("still-mask.mkv", disc, still).await,
    ];
    let (mut state, seq) = pair(&dir, "push", json!({ "motionBlur": 60 })).await;
    for mut a in films {
        if a.id.ends_with("mask.mkv") {
            a.role = Some("mask".into());
            (a.mask_from_sec, a.mask_to_sec) = (Some(0.0), Some(70.0 / 30.0));
        }
        state.project.assets.insert(a.id.clone(), a);
    }
    let shown = async |of: &str, amount: f64| {
        let mut state = state.clone();
        let c = first_clip(&mut state, &seq, 0);
        c.asset = format!("{of}.mkv");
        c.mask = Some(Mask {
            asset: format!("{of}-mask.mkv"),
            invert: false,
            feather: 2.0,
            grow: 0.0,
        });
        c.speed = Some(Keyed::Num(1.5));
        (c.r#in, c.out) = (0, 30);
        (c.speed_from, c.speed_cut, c.duration) = (Some(0), Some(0), Some(20));
        let one = json!({ "saturation": -1, "pick": "#ff0000", "pickRange": 0.2, "pickEdge": 0.1 });
        c.color = Some(read(one));
        c.steady = Some(ovs_project::Steady { amount, zoom });
        let out = dir.0.join(format!("{of}-{amount}.mp4"));
        let (tx, rx) = tokio::sync::mpsc::channel(4096);
        drop(rx);
        render_timeline(TimelineRenderReq {
            project_dir: dir.0.clone(),
            state: std::sync::Arc::new(state),
            seq_id: seq.clone(),
            preset: crate::render_timeline::small(),
            out_file: out.clone(),
            chunk_sec: Some(20.0 / 30.0),
            cancel: CancellationToken::new(),
            progress: tx,
            runtime_js: scene_runtime_path(),
            range: None,
        })
        .await
        .unwrap();
        let raw = out.with_extension("raw");
        let mut args: Vec<std::ffi::OsString> = vec!["-y".into(), "-i".into(), out.into()];
        args.extend(["-f", "rawvideo", "-pix_fmt", "rgb24"].map(Into::into));
        args.push(raw.clone().into());
        crate::cuts::ffmpeg(args, "read back").await;
        let b = std::fs::read(raw).unwrap();
        assert_eq!(b.len(), 40 * W * H * 3, "{of}");
        b
    };
    let want = shown("still", 1.0).await;
    let apart = |got: &[u8]| -> Vec<f64> {
        let size = W * H * 3;
        (got.chunks(size).zip(want.chunks(size)))
            .map(|(a, b)| {
                let sum: u64 = a
                    .iter()
                    .zip(b)
                    .map(|(a, b)| u64::from(a.abs_diff(*b)))
                    .sum();
                sum as f64 / size as f64
            })
            .collect()
    };
    let steadied = apart(&shown("shaky", 1.0).await);
    let shaking = apart(&shown("shaky", 0.0).await);
    // Up to the push's end; after it the blue picture is alone.
    for n in 0..24 {
        assert!(
            steadied[n] < 3.0,
            "frame {n}: {steadied:.1?}, unsteadied {shaking:.1?}"
        );
    }
    let sum = |v: &[f64]| v[..24].iter().sum::<f64>();
    assert!(
        sum(&steadied) * 4.0 < sum(&shaking),
        "{steadied:.1?}, unsteadied {shaking:.1?}"
    );
}

/// On a transparent ground a transition's soft edges and an adjustment clip above keep the picture's own transparency.
#[tokio::test(flavor = "multi_thread")]
async fn an_adjustment_clip_leaves_transparency_as_it_is() {
    let dir = Dir::new();
    let (mut state, seq) = pair(&dir, "dissolve", json!(null)).await;
    for n in 0..2 {
        first_clip(&mut state, &seq, n).transform.opacity = Keyed::Num(0.5);
    }
    let bright = json!({ "color": { "exposure": 1 } });
    above(
        &mut state,
        &seq,
        "adj",
        vec![adjustment("j", 0, 40, bright)],
    );
    let o = options(0, 40, Only::Video);
    let layers = resolve_timeline(&state, &seq, o.range, "").unwrap();
    let g = build_graph_on(&layers, &o, true).unwrap();
    let out = dir.0.join("clear.raw");
    let mut args = ovs_render::compose::graph::input_args(&g.inputs);
    args.extend(
        [
            "-filter_complex",
            &g.filter,
            "-map",
            &g.video_out,
            "-frames:v",
            "40",
        ]
        .map(Into::into),
    );
    args.extend(["-f", "rawvideo", "-pix_fmt", "rgba", "-y"].map(Into::into));
    args.push(out.clone().into_os_string());
    let ffmpeg = ovs_media::ffmpeg_path().unwrap();
    let r = ovs_media::run(&ffmpeg, &args, Default::default()).await;
    assert!(r.is_ok(), "{r:?}\n{}", g.filter);
    let b = std::fs::read(out).unwrap();
    for n in 0..40 {
        let i = (n * W * H + 90 * W + 100) * 4;
        let want = brighter(mix(RED, BLUE, through(n)));
        let got = [b[i], b[i + 1], b[i + 2]];
        // Whole levels of a picture at half: the mix may lose two, which its transparency and the stop make eight.
        assert!(near(got, want, 10.0), "frame {n}: {got:?}, not {want:?}");
        assert!(b[i + 3].abs_diff(128) <= 3, "frame {n}: {}", b[i + 3]);
    }
}

/// Two music clips that cross over while a voice speaks: the track's step back and the crossfade are one gain, a step
/// back times a share, and a chunk border inside both leaves no step.
#[tokio::test(flavor = "multi_thread")]
async fn music_steps_back_through_its_own_crossfade() {
    let dir = Dir::new();
    let music = tone(&dir, "music.wav", 0.5).await;
    let silent = tone(&dir, "silent.wav", 0.0).await;
    let voice = tone(&dir, "voice.wav", 0.5).await;
    let mut a = clip("a", 0, "m", (0, 60));
    a.transition = Some(into("z", "dissolve", 30, &json!(null)));
    let z = clip("z", 60, "z", (30, 60));
    let (mut state, seq) = project(
        vec![
            asset("m", &music, AssetKind::Audio, 120),
            asset("z", &silent, AssetKind::Audio, 120),
            asset("s", &voice, AssetKind::Audio, 120),
        ],
        vec![],
        vec![Item::Clip(a), Item::Clip(z)],
    );
    let q = state.sequences.get_mut(&seq).unwrap();
    let mut speech = q.tracks[1].clone();
    speech.id = "speech".into();
    speech.items = vec![Item::Clip(clip("v", 45, "s", (0, 45)))];
    q.tracks[1].duck = Some(read(json!({ "by": 12, "fade": 0.5 })));
    q.tracks.push(speech);
    let found = ovs_render::duck::ducking(&state, &seq, &dir.0)
        .await
        .unwrap();
    // Heard without the voice.
    let q = state.sequences.get_mut(&seq).unwrap();
    q.tracks.retain(|t| t.id != "speech");
    let sound = |a, b| {
        let mut o = options(a, b, Only::Audio);
        o.ducking = found.clone();
        o
    };
    let whole = loud_of(&dir, &state, &seq, &sound(0, 90)).await;
    let down = 10f64.powf(-12.0 / 20.0);
    // The transition is 1.5 s to 2.5 s; the voice from 1.5 s, so the music is all the way down at 1.45 s.
    let points = [
        (0.8, 0.5),
        (1.47, 0.5 * down),
        (2.0, 0.375 * down),
        (2.25, 0.5 * 0.4375 * down),
        (2.6, 0.0),
    ];
    hears(&whole, &points, 0.012);
    let mut parts = loud_of(&dir, &state, &seq, &sound(0, 52)).await;
    let cut = parts.len();
    parts.extend(loud_of(&dir, &state, &seq, &sound(52, 90)).await);
    for (i, (a, b)) in whole.iter().zip(&parts).enumerate() {
        assert!((a - b).abs() < 0.004, "at {i} (cut at {cut}): {a} {b}");
    }
}

/// A clip with a tone crosses over as one without: its made sound reaches past the cut.
#[tokio::test(flavor = "multi_thread")]
async fn a_clip_with_a_tone_plays_on_into_its_crossfade() {
    let dir = Dir::new();
    let music = tone(&dir, "music.wav", 0.25).await;
    let silent = tone(&dir, "silent.wav", 0.0).await;
    let mut a = clip("a", 0, "m", (10, 70));
    a.transition = Some(into("z", "dissolve", 30, &json!(null)));
    let z = clip("z", 60, "z", (30, 60));
    let (mut state, seq) = project(
        vec![
            asset("m", &music, AssetKind::Audio, 120),
            asset("z", &silent, AssetKind::Audio, 120),
        ],
        vec![],
        vec![Item::Clip(a), Item::Clip(z)],
    );
    let plain = loud(&dir, &state, &seq, 0, 90).await;
    let a = {
        let Item::Clip(c) = &mut state.sequences.get_mut(&seq).unwrap().tracks[1].items[0] else {
            panic!()
        };
        // Six up in the middle: about twice as loud at 1 kHz.
        c.sound = Some(read(json!({ "mid": 6 })));
        c.clone()
    };
    let req = ovs_render::tone::ClipSoundReq::of(&state, &a, music.into()).unwrap();
    assert_eq!((req.range, req.len, req.cut()), ((10, 85), 75, 10));
    let file = ovs_render::tone::clip_sound_run(&req, &dir.0, None)
        .await
        .unwrap();
    let mut o = options(0, 90, Only::Audio);
    let made = SpeedSound {
        file: file.to_string_lossy().into_owned(),
        cut: req.cut(),
    };
    o.speed_sounds.insert("a".into(), made);
    let toned = loud_of(&dir, &state, &seq, &o).await;
    let up = toned[100] / plain[100];
    assert!((1.7..2.1).contains(&up), "{up}");
    for sec in [1.4, 1.75, 2.0, 2.25] {
        let i = (sec * 100.0) as usize;
        let (got, want) = (toned[i], plain[i] * up);
        assert!((got - want).abs() < 0.02, "at {sec}: {got}, not {want}");
    }
    assert!(toned[265] < 0.002);
}

/// A picture without anything new is asked of ffmpeg exactly as before the pro editor, but for the colour it goes out in.
#[test]
fn nothing_new_is_asked_for_a_project_that_uses_none_of_it() {
    let (state, seq) = project(
        vec![asset("v", "long.mkv", AssetKind::Video, 40)],
        vec![Item::Clip(clip("a", 0, "v", (0, 40)))],
        vec![],
    );
    let o = options(0, 40, Only::Video);
    let layers = resolve_timeline(&state, &seq, o.range, "").unwrap();
    let filter = build_graph_on(&layers, &o, false).unwrap().filter;
    for new in [
        "alphamerge",
        "maskedmerge",
        "sendcmd",
        "split",
        "gbrp",
        "rgba@",
    ] {
        assert!(!filter.contains(new), "{new}: {filter}");
    }
}
