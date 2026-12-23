//! Captions shown at the same time stand over each other: the shared cases, and a whole timeline cut anywhere.
use std::collections::HashMap;
use std::path::PathBuf;

use ovs_project::{CaptionLook, Item, Keyed, State, TrackKind};
use ovs_render::caption_stack::{StackBox, StackLine, stack_shifts};
use ovs_render::scene::{CancellationToken, scene_runtime_path};
use ovs_render::{
    CaptionSizes, CaptionStack, Graph, GraphOptions, Layer, Only, Range, build_graph,
    draw_captions, resolve_timeline,
};
use serde::Deserialize;
use serde_json::json;

use crate::common::{setup, track};

#[derive(Deserialize)]
struct Case {
    name: String,
    height: i64,
    lines: Vec<Line>,
    shifts: Vec<i64>,
}

#[derive(Deserialize)]
struct Line {
    #[serde(flatten)]
    line: StackLine,
    r#box: Option<StackBox>,
}

#[test]
fn the_shared_cases() {
    let file =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/captions/stack.json");
    let cases: Vec<Case> = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert!(cases.len() > 6);
    for c in cases {
        let lines: Vec<StackLine> = c.lines.iter().map(|l| l.line).collect();
        let boxes: Vec<_> = c.lines.iter().map(|l| l.r#box).collect();
        assert_eq!(
            stack_shifts(&lines, &boxes, c.height),
            c.shifts,
            "{}",
            c.name
        );
    }
}

fn line(id: &str, start: i64, duration: i64, text: &str) -> Item {
    let v = json!({"type": "caption", "id": id, "start": start, "version": 1, "duration": duration, "text": text, "style": "default"});
    serde_json::from_value(v).unwrap()
}

/// 320x180, the first caption track's lines and the second's.
fn two_tracks(one: Vec<Item>, two: Vec<Item>, look: Option<CaptionLook>) -> (State, String) {
    let (state, id) = setup();
    let mut project = state.project.clone();
    (project.width, project.height) = (320, 180);
    let mut seq = state.sequences[&id].clone();
    for (n, items) in [("c1", one), ("c2", two)] {
        let mut t = track(n, TrackKind::Caption, n, false, items);
        t.look = look.clone();
        seq.tracks.push(t);
    }
    (State::new(project, vec![seq]), id)
}

fn opts(range: Range) -> GraphOptions {
    GraphOptions {
        fps: 30.0,
        width: 320.0,
        height: 180.0,
        range,
        use_proxies: false,
        scene_files: HashMap::new(),
        project_width: Some(320.0),
        project_height: Some(180.0),
        sample_rate: None,
        font_file: Some("C:/Windows/Fonts/malgun.ttf".into()),
        only: Some(Only::Video),
        alpha_files: Default::default(),
        speed_files: Default::default(),
        speed_sounds: Default::default(),
        effect_files: Default::default(),
        caption_files: Default::default(),
        readings: Default::default(),
        ducking: Default::default(),
        lut_files: Default::default(),
    }
}

/// The captions of `range` moved as the render moves them, with the shift of each; only what `needed` names is drawn.
async fn placed(
    state: &State,
    seq: &str,
    range: Range,
    dir: &std::path::Path,
) -> (Vec<(String, f64)>, Graph) {
    let mut layers: Vec<Layer> = resolve_timeline(state, seq, range, "").unwrap();
    let sizes = CaptionSizes {
        width: 320,
        height: 180,
        out_width: 320,
        out_height: 180,
    };
    let stack = CaptionStack::of(state, seq, sizes).unwrap();
    let files = draw_captions(
        layers.iter().chain(stack.needed(&layers)),
        dir,
        sizes,
        &scene_runtime_path(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    stack.shifts(&files).apply(&mut layers);
    let mut o = opts(range);
    o.caption_files = files;
    let g = build_graph(&layers, &o).unwrap();
    let y = |l: &Layer| match l.transform.y {
        Keyed::Num(y) => (l.item_id.clone(), y),
        _ => unreachable!(),
    };
    (layers.iter().map(y).collect(), g)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_has_one_place_wherever_the_timeline_is_cut() {
    let dir = std::env::temp_dir().join(format!("ovs-stack-{:08x}", fastrand::u32(..)));
    let two_rows = "The first of them\ngoes over two rows";
    let (state, id) = two_tracks(
        vec![line("a", 0, 30, "One row"), line("b", 30, 30, two_rows)],
        vec![
            line("over", 10, 40, "Over both"),
            line("alone", 70, 20, "Alone"),
        ],
        Some(CaptionLook::default()),
    );
    let at = |start, end| placed(&state, &id, Range { start, end }, &dir);
    let (whole, g) = at(0, 90).await;
    let shift = whole.iter().find(|(i, _)| i == "over").unwrap().1;
    assert!((-60.0..=-24.0).contains(&shift), "over two rows: {whole:?}");
    assert!(whole.iter().all(|(i, y)| i == "over" || *y == 0.0));
    // A part where only the lower of the two shows with it, and a single frame, say the same.
    assert_eq!(
        at(0, 20).await.0,
        [("a".into(), 0.0), ("over".into(), shift)]
    );
    assert_eq!(
        at(40, 41).await.0,
        [("b".into(), 0.0), ("over".into(), shift)]
    );

    // Seen: rows of lit pixels with a clear row between the two captions.
    let script = dir.join("graph.txt");
    std::fs::write(&script, &g.filter).unwrap();
    let raw = dir.join("frame.raw");
    let mut args = ovs_render::compose::graph::input_args(&g.inputs);
    args.splice(0..0, ["-y".into(), "-v".into(), "error".into()]);
    args.extend(["-/filter_complex".into(), script.into_os_string()]);
    args.extend(["-map", &g.video_out, "-ss", "1.2", "-frames:v", "1"].map(Into::into));
    args.extend(["-pix_fmt", "gray", "-f", "rawvideo"].map(Into::into));
    args.push(raw.clone().into_os_string());
    ovs_media::run(
        &ovs_media::ffmpeg_path().unwrap(),
        &args,
        Default::default(),
    )
    .await
    .unwrap();
    let grey = std::fs::read(&raw).unwrap();
    if let Some(keep) = std::env::var_os("OVS_KEEP_PICTURES") {
        let _ = std::fs::copy(&raw, PathBuf::from(keep).join("stack-320x180.gray"));
    }
    let lit = |y: usize| grey[y * 320..(y + 1) * 320].iter().any(|v| *v > 200);
    let bands = (1..180).filter(|&y| lit(y) && !lit(y - 1)).count();
    assert_eq!(bands, 3, "three rows of words, none in another");
    let _ = std::fs::remove_dir_all(dir);
}

/// Two new caption tracks of a tall picture stand higher by themselves: still nobody put them there by hand.
#[test]
fn new_captions_of_a_tall_picture_step_aside_too() {
    let size = (1080, 1920);
    let waits = |look: CaptionLook| {
        let (mut state, id) = two_tracks(
            vec![line("a", 0, 30, "one")],
            vec![line("b", 10, 30, "two")],
            Some(look),
        );
        (state.project.width, state.project.height) = size;
        let sizes = CaptionSizes {
            width: 1080,
            height: 1920,
            out_width: 1080,
            out_height: 1920,
        };
        let stack = CaptionStack::of(&state, &id, sizes).unwrap();
        let layers = resolve_timeline(&state, &id, Range { start: 0, end: 40 }, "").unwrap();
        stack.needed(&layers).len()
    };
    let fresh = CaptionLook::fresh(size.0, size.1);
    assert_eq!(fresh.dy, Some(-230));
    assert_eq!(waits(fresh.clone()), 1);
    let by_hand = CaptionLook {
        dy: Some(-200),
        ..fresh
    };
    assert_eq!(waits(by_hand), 0);
}

#[tokio::test]
async fn plain_captions_move_only_when_they_meet() {
    let dir = std::env::temp_dir();
    let one = || vec![line("a", 0, 30, "one")];
    let (state, id) = two_tracks(one(), vec![line("b", 30, 30, "two")], None);
    let range = Range { start: 0, end: 60 };
    let (_, apart) = placed(&state, &id, range, &dir).await;
    let plain = build_graph(
        &resolve_timeline(&state, &id, range, "").unwrap(),
        &opts(range),
    );
    assert_eq!(apart.filter, plain.unwrap().filter);

    let (state, id) = two_tracks(one(), vec![line("b", 29, 30, "two")], None);
    let (at, met) = placed(&state, &id, range, &dir).await;
    assert_eq!(at, [("a".into(), 0.0), ("b".into(), -58.0)]);
    assert_eq!(met.filter.matches("-text_h'").count(), 1);
    assert_eq!(met.filter.matches("-text_h-58'").count(), 1);
}
