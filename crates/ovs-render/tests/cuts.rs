//! Transitions and fades in the real render: every kind's pixels against `cut_look`, still frames past a clip's
//! footage, chunk borders inside a transition, cached chunks, sound. The filters are run as the render runs them (a
//! picture kept lossless, so what is read back is the graph's own).
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ovs_project::cuts::{CutLook, CutSettings, cut_look, cut_progress, picture_reach, sound_reach};
use ovs_project::{
    Asset, AssetKind, ClipItem, CreateProjectOpts, CutAlign, DEFAULT_TRANSFORM, Item, Keyed,
    SceneItem, State, Transition, create_project,
};
use ovs_render::compose::graph::{Only, Reversed, SpeedFiles, SpeedSound};
use ovs_render::scene::CancellationToken;
use ovs_render::{GraphOptions, Layer, Range, TimelineRenderReq, build_graph, resolve_timeline};
use serde_json::{Map, Value, json};

pub(crate) const W: usize = 320;
pub(crate) const H: usize = 180;

pub(crate) struct Dir(pub(crate) PathBuf);
impl Dir {
    pub(crate) fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ovs-cuts 전환-{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) async fn ffmpeg(args: Vec<OsString>, about: &str) {
    let r = ovs_media::run(
        &ovs_media::ffmpeg_path().expect("ffmpeg not found: set OVS_FFMPEG"),
        &args,
        Default::default(),
    )
    .await;
    assert!(r.is_ok(), "{r:?}\n{about}");
}

/// Makes `name` from a lavfi graph.
pub(crate) async fn made(dir: &Dir, name: &str, graph: &str, more: &[&str]) -> String {
    let out = dir.0.join(name);
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-f", "lavfi", "-i", graph]
        .iter()
        .chain(more)
        .map(OsString::from)
        .collect();
    args.push(out.clone().into_os_string());
    ffmpeg(args, graph).await;
    out.to_string_lossy().into_owned()
}

/// A picture of one colour, the size of the frame.
pub(crate) async fn flat(dir: &Dir, name: &str, color: &str) -> String {
    let graph = format!("color=c={color}:s={W}x{H},format=rgb24");
    made(dir, name, &graph, &["-frames:v", "1"]).await
}

/// A film of `frames` frames whose frame `n` is grey `20 + 5n`.
pub(crate) async fn counting(dir: &Dir, name: &str, frames: i64) -> String {
    let d = frames as f64 / 30.0;
    let graph = format!(
        "color=c=black:s={W}x{H}:r=30:d={d},format=gbrp,geq=r='20+5*N':g='20+5*N':b='20+5*N'"
    );
    let n = frames.to_string();
    made(dir, name, &graph, &["-c:v", "ffv1", "-frames:v", &n]).await
}

/// The grey of frame `f` of a [`counting`] film of 40 frames, its first and last standing still.
pub(crate) fn level(f: i64) -> f64 {
    20.0 + 5.0 * f.clamp(0, 39) as f64
}

pub(crate) fn asset(id: &str, path: &str, kind: AssetKind, frames: i64) -> Asset {
    Asset {
        id: id.into(),
        path: path.into(),
        kind,
        duration_frames: frames,
        src_fps: (kind == AssetKind::Video).then_some(30.0),
        width: Some(W as f64),
        height: Some(H as f64),
        has_audio: kind == AssetKind::Audio,
        vfr: false,
        proxy: None,
        missing: None,
        meta: Map::new(),
        role: None,
        of: None,
        mask_from_sec: None,
        mask_to_sec: None,
        alpha: None,
        marks: None,
    }
}

pub(crate) fn clip(id: &str, start: i64, asset: &str, (from, to): (i64, i64)) -> ClipItem {
    ClipItem {
        id: id.into(),
        start,
        version: 1,
        asset: asset.into(),
        r#in: from,
        out: to,
        volume_db: Keyed::Num(0.0),
        transform: DEFAULT_TRANSFORM,
        color: None,
        effects: None,
        mask: None,
        chroma: None,
        steady: None,
        shapes: None,
        audio: None,
        linked_to: None,
        link: None,
        speed: None,
        speed_from: None,
        speed_cut: None,
        smooth: None,
        duration: None,
        transition: None,
        fade_in: None,
        fade_out: None,
        sound_fade_in: None,
        sound_fade_out: None,
        sound: None,
        beats: None,
    }
}

pub(crate) fn set_of(settings: &Value) -> Option<CutSettings> {
    serde_json::from_value(settings.clone()).unwrap()
}

pub(crate) fn into(to: &str, kind: &str, length: i64, settings: &Value) -> Transition {
    Transition {
        to: to.into(),
        kind: kind.into(),
        length,
        align: None,
        sound: None,
        settings: set_of(settings),
    }
}

/// A 320×180 project at 30 fps with these assets and, on its first video track (audio: its first audio track), these
/// items.
pub(crate) fn project(assets: Vec<Asset>, video: Vec<Item>, audio: Vec<Item>) -> (State, String) {
    let (mut project, mut sequence) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            width: Some(W as i64),
            height: Some(H as i64),
        },
    );
    for a in assets {
        project.assets.insert(a.id.clone(), a);
    }
    sequence.tracks[0].items = video;
    sequence.tracks[1].items = audio;
    let id = sequence.id.clone();
    (State::new(project, vec![sequence]), id)
}

pub(crate) fn options(start: i64, end: i64, only: Only) -> GraphOptions {
    GraphOptions {
        fps: 30.0,
        width: W as f64,
        height: H as f64,
        range: Range { start, end },
        use_proxies: false,
        scene_files: Default::default(),
        project_width: None,
        project_height: None,
        sample_rate: None,
        font_file: None,
        only: Some(only),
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

/// Runs the graph of `o`'s part and gives back the raw file it wrote.
pub(crate) async fn raw(
    dir: &Dir,
    state: &State,
    seq: &str,
    o: &GraphOptions,
    how: &[&str],
) -> Vec<u8> {
    let layers = resolve_timeline(state, seq, o.range, "").unwrap();
    raw_of(dir, &layers, o, how).await
}

async fn raw_of(dir: &Dir, layers: &[Layer], o: &GraphOptions, how: &[&str]) -> Vec<u8> {
    let g = build_graph(layers, o).unwrap();
    // The pictures of the drawn masks are there until ffmpeg is done.
    let _masks = ovs_render::compose::shapes::write_all(&g.masks).unwrap();
    let tag = format!("{:08x}", fastrand::u32(..));
    let script = dir.0.join(format!("filter-{tag}.txt"));
    std::fs::write(&script, &g.filter).unwrap();
    let out = dir.0.join(format!("out-{tag}.raw"));
    let mut args: Vec<OsString> = vec!["-y".into(), "-hide_banner".into()];
    let video = o.only == Some(Only::Video);
    if video {
        args.extend(ovs_render::compose::graph::input_args(&g.inputs));
    } else {
        args.extend(g.inputs.iter().flatten().map(OsString::from));
    }
    args.extend(["-/filter_complex".into(), script.into_os_string()]);
    let label = if video { &g.video_out } else { &g.audio_out };
    args.extend(["-map".into(), OsString::from(label)]);
    args.extend(how.iter().map(OsString::from));
    args.push(out.clone().into_os_string());
    ffmpeg(args, &g.filter).await;
    std::fs::read(out).unwrap()
}

/// Frames of rgb24.
pub(crate) struct Film(pub(crate) Vec<u8>);
impl Film {
    pub(crate) fn at(&self, n: usize, x: usize, y: usize) -> [u8; 3] {
        let i = (n * W * H + y * W + x) * 3;
        [self.0[i], self.0[i + 1], self.0[i + 2]]
    }
    pub(crate) fn grey(&self, n: i64) -> f64 {
        f64::from(self.at(n as usize, 160, 90)[0])
    }
}

pub(crate) async fn film_of(dir: &Dir, state: &State, seq: &str, o: &GraphOptions) -> Film {
    film_of_layers(dir, &resolve_timeline(state, seq, o.range, "").unwrap(), o).await
}

pub(crate) async fn film_of_layers(dir: &Dir, layers: &[Layer], o: &GraphOptions) -> Film {
    let frames = o.range.end - o.range.start;
    let n = frames.to_string();
    let how = ["-frames:v", &n, "-f", "rawvideo", "-pix_fmt", "rgb24"];
    let b = raw_of(dir, layers, o, &how).await;
    assert_eq!(b.len() as i64, frames * (W * H * 3) as i64);
    Film(b)
}

pub(crate) async fn film(dir: &Dir, state: &State, seq: &str, start: i64, end: i64) -> Film {
    film_of(dir, state, seq, &options(start, end, Only::Video)).await
}

/// The peak of the sound in each 10 ms.
pub(crate) async fn loud_of(dir: &Dir, state: &State, seq: &str, o: &GraphOptions) -> Vec<f64> {
    let how = ["-f", "f32le", "-ac", "1", "-ar", "48000"];
    let b = raw(dir, state, seq, o, &how).await;
    let s: Vec<f32> = b
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    s.chunks(480)
        .map(|c| f64::from(c.iter().fold(0.0, |m: f32, v| m.max(v.abs()))))
        .collect()
}

pub(crate) async fn loud(dir: &Dir, state: &State, seq: &str, start: i64, end: i64) -> Vec<f64> {
    loud_of(dir, state, seq, &options(start, end, Only::Audio)).await
}

pub(crate) fn near(got: [u8; 3], want: [f64; 3], by: f64) -> bool {
    got.iter()
        .zip(want)
        .all(|(g, w)| (f64::from(*g) - w).abs() <= by)
}

pub(crate) fn mix(a: [f64; 3], b: [f64; 3], m: f64) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i] * (1.0 - m) + b[i] * m)
}

pub(crate) const RED: [f64; 3] = [200.0, 40.0, 40.0];
pub(crate) const BLUE: [f64; 3] = [40.0, 60.0, 200.0];

/// What `look` makes of a picture all `from` and one all `to` at pixel (x, y).
pub(crate) fn drawn(
    look: &CutLook,
    (from, to): ([f64; 3], [f64; 3]),
    x: usize,
    y: usize,
) -> [f64; 3] {
    let across = (x as f64 + 0.5) / W as f64;
    let down = (y as f64 + 0.5) / H as f64;
    let along = |direction: &str| match direction {
        "right" => across,
        "left" => 1.0 - across,
        "down" => down,
        "up" => 1.0 - down,
        "down-right" => (across + down) / 2.0,
        "down-left" => (1.0 - across + down) / 2.0,
        "up-right" => (across + 1.0 - down) / 2.0,
        "up-left" => (2.0 - across - down) / 2.0,
        other => panic!("{other}"),
    };
    match look {
        CutLook::Over => panic!("a page draws it"),
        CutLook::Mix { mix: m, wash, .. } => {
            let c = mix(from, to, *m);
            let hex = |c: &str, i: usize| f64::from(u8::from_str_radix(&c[i..i + 2], 16).unwrap());
            match wash {
                Some(w) => {
                    let color = [1, 3, 5].map(|i| hex(&w.color, i));
                    mix(c, color, w.amount)
                }
                None => c,
            }
        }
        // `along` runs the way the pictures move, so what has come in lies at its start.
        CutLook::Strip {
            direction, shift, ..
        } => {
            if along(direction) < *shift {
                to
            } else {
                from
            }
        }
        CutLook::Wipe {
            direction,
            edge,
            soft,
        } => {
            let d = along(direction);
            let m = if *soft > 0.0 {
                ((edge - d) / soft).clamp(0.0, 1.0)
            } else if d < *edge {
                1.0
            } else {
                0.0
            };
            mix(from, to, m)
        }
    }
}

/// Red for 20 frames, then blue for 20, with `kind` 12 frames long on the cut (frames 14..26).
async fn two(dir: &Dir, kind: &str, settings: &Value) -> (State, String) {
    let red = flat(dir, "red.png", "0xc82828").await;
    let blue = flat(dir, "blue.png", "0x283cc8").await;
    let mut a = clip("a", 0, "r", (0, 20));
    a.transition = Some(into("b", kind, 12, settings));
    let b = clip("b", 20, "b", (0, 20));
    project(
        vec![
            asset("r", &red, AssetKind::Image, 300),
            asset("b", &blue, AssetKind::Image, 300),
        ],
        vec![Item::Clip(a), Item::Clip(b)],
        vec![],
    )
}

/// Pictures of 14 frames, red and blue by turns, with one of `cases` (a kind, its settings, its slack) 12 frames long on
/// each cut, in one film: every frame is what `cut_look` says, on a grid of pixels. A pixel within the slack of an edge
/// that moves is left out (4:2:0 colour and a blur run over it).
async fn check(cases: &[(&str, Value, usize)]) -> Film {
    let dir = Dir::new();
    let red = flat(&dir, "red.png", "0xc82828").await;
    let blue = flat(&dir, "blue.png", "0x283cc8").await;
    let items = (0..=cases.len()).map(|k| {
        let mut c = clip(&format!("c{k}"), k as i64 * 14, ["r", "b"][k % 2], (0, 14));
        c.transition = cases
            .get(k)
            .map(|(kind, settings, _)| into(&format!("c{}", k + 1), kind, 12, settings));
        Item::Clip(c)
    });
    let (state, seq) = project(
        vec![
            asset("r", &red, AssetKind::Image, 300),
            asset("b", &blue, AssetKind::Image, 300),
        ],
        items.collect(),
        vec![],
    );
    let film = film(&dir, &state, &seq, 0, 14 * (cases.len() as i64 + 1)).await;
    for (k, (kind, settings, slack)) in cases.iter().enumerate() {
        let sides = [(RED, BLUE), (BLUE, RED)][k % 2];
        let set = set_of(settings);
        let start = 14 * k + 8;
        let mut checked = 0;
        // Its window, and the frame beside it on each side.
        for n in start - 1..start + 13 {
            for (x, y) in [
                (3, 3),
                (60, 20),
                (160, 90),
                (161, 91),
                (250, 40),
                (80, 150),
                (316, 176),
                (200, 170),
            ] {
                let want = if n < start {
                    sides.0
                } else if n >= start + 12 {
                    sides.1
                } else {
                    let at = cut_progress(start as i64, start as i64 + 12, n as f64);
                    let look = cut_look(kind, set.as_ref(), at);
                    let want = drawn(&look, sides, x, y);
                    let steady = |dx: i64, dy: i64| {
                        let at = |v: usize, d: i64, max: usize| {
                            (v as i64 + d * *slack as i64).clamp(0, max as i64 - 1) as usize
                        };
                        let other = drawn(&look, sides, at(x, dx, W), at(y, dy, H));
                        (0..3).all(|i| (other[i] - want[i]).abs() < 24.0)
                    };
                    let mut around = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy)));
                    if *slack > 0 && !around.all(|(dx, dy)| steady(dx, dy)) {
                        continue;
                    }
                    checked += 1;
                    want
                };
                let got = film.at(n, x, y);
                assert!(
                    near(got, want, 7.0),
                    "{kind} {settings}: frame {n} at {x},{y} is {got:?}, not {want:?}"
                );
            }
        }
        assert!(
            checked > 30,
            "{kind} {settings}: {checked} pixels looked at"
        );
    }
    film
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dissolve_mixes_the_two_pictures_and_a_dip_goes_through_its_colour() {
    check(&[
        ("dissolve", json!(null), 0),
        ("dip", json!(null), 0),
        ("dip", json!({ "color": "#ffe080" }), 0),
    ])
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_moves_both_pictures_each_way() {
    let each = ["left", "right", "up", "down"];
    check(&each.map(|d| ("push", json!({ "direction": d }), 4))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wipe_uncovers_the_second_picture_each_way() {
    let hard = ["left", "right", "up", "down"];
    let mut cases = hard
        .map(|d| ("wipe", json!({ "direction": d }), 4))
        .to_vec();
    let soft = ["up-left", "up-right", "down-left", "down-right", "right"];
    cases.extend(soft.map(|d| ("wipe", json!({ "direction": d, "softness": 40 }), 0)));
    check(&cases).await;
}

/// The colours far from the edge of a whip, and that its blur reaches over the edge.
#[tokio::test(flavor = "multi_thread")]
async fn a_whip_blurs_along_the_way_it_moves() {
    let film = check(&[
        ("whip", json!({ "direction": "left", "blur": 0 }), 4),
        ("whip", json!({ "direction": "up", "blur": 40 }), 20),
        ("whip", json!({ "direction": "right", "blur": 40 }), 34),
    ])
    .await;
    // The sixth frame of the last one.
    let row: Vec<u8> = (0..W).map(|x| film.at(2 * 14 + 8 + 5, x, 90)[0]).collect();
    let between = row.iter().filter(|v| **v > 60 && **v < 180).count();
    assert!(between > 20, "a wide edge, not {between} pixels: {row:?}");
}

/// A square in the middle grows with the zoom, about the middle of the frame.
#[tokio::test(flavor = "multi_thread")]
async fn a_zoom_scales_each_picture_about_the_middle() {
    let dir = Dir::new();
    let graph = format!(
        "color=c=black:s={W}x{H},format=rgb24,drawbox=x=140:y=70:w=40:h=40:color=white:t=fill"
    );
    let square = made(&dir, "square.png", &graph, &["-frames:v", "1"]).await;
    let settings = json!({ "amount": 100 });
    let mut a = clip("a", 0, "s", (0, 20));
    a.transition = Some(into("b", "zoom", 12, &settings));
    let b = clip("b", 20, "s", (0, 20));
    let (state, seq) = project(
        vec![asset("s", &square, AssetKind::Image, 300)],
        vec![Item::Clip(a), Item::Clip(b)],
        vec![],
    );
    let film = film(&dir, &state, &seq, 0, 40).await;
    for n in [0usize, 14, 16, 17, 23, 25, 39] {
        let mut k = 1.0;
        if (14..26).contains(&n) {
            let look = cut_look(
                "zoom",
                set_of(&settings).as_ref(),
                cut_progress(14, 26, n as f64),
            );
            let CutLook::Mix { mix, from, to, .. } = look else {
                panic!("{look:?}")
            };
            // Only frames that show one of the two.
            assert!(mix == 0.0 || mix == 1.0, "frame {n}: {mix}");
            k = if mix == 0.0 { from } else { to };
        }
        let bright = |x: &usize| film.at(n, *x, 90)[0] > 128;
        let wide = (0..W).filter(bright).count() as f64;
        assert!(
            (wide - 40.0 * k).abs() <= 3.0,
            "frame {n}: {wide} wide at {k}"
        );
        let middle = (0..W).find(bright).unwrap() as f64 + wide / 2.0;
        assert!((middle - 160.0).abs() <= 1.5, "frame {n}: about {middle}");
    }
}

/// Each side plays on past its edge; where its footage ends its last (its first) frame stands still.
#[tokio::test(flavor = "multi_thread")]
async fn hidden_footage_plays_and_the_edge_frame_is_held_when_there_is_none() {
    let dir = Dir::new();
    let long = counting(&dir, "long.mkv", 40).await;
    // One pair after another, 32 frames each.
    let pairs = [(30, 10), (40, 10), (30, 0), (38, 2), (40, 0)];
    let mut items = vec![];
    for (k, (a_out, b_in)) in (0i64..).zip(pairs) {
        let mut a = clip(&format!("a{k}"), 32 * k, "v", (a_out - 20, a_out));
        a.transition = Some(into(&format!("b{k}"), "dissolve", 10, &json!(null)));
        let b = clip(&format!("b{k}"), 32 * k + 20, "v", (b_in, b_in + 12));
        items.extend([Item::Clip(a), Item::Clip(b)]);
    }
    let long = asset("v", &long, AssetKind::Video, 40);
    let (state, seq) = project(vec![long], items, vec![]);
    let film = film(&dir, &state, &seq, 0, 160).await;
    for (k, (a_out, b_in)) in (0i64..).zip(pairs) {
        for n in 0..32i64 {
            let (fa, fb) = (level(a_out - 20 + n), level(b_in + n - 20));
            let want = if n < 15 {
                fa
            } else if n >= 25 {
                fb
            } else {
                let p = cut_progress(15, 25, n as f64);
                fa * (1.0 - p) + fb * p
            };
            let got = film.grey(32 * k + n);
            assert!(
                (got - want).abs() <= 2.4,
                "out {a_out}, in {b_in}: frame {n} is {got}, not {want}"
            );
        }
    }
}

/// A clip with speed and a reversed one play on past their edges through their own time map.
#[tokio::test(flavor = "multi_thread")]
async fn clips_with_speed_and_reversed_ones_run_on_through_their_map() {
    let dir = Dir::new();
    let long = counting(&dir, "long.mkv", 40).await;
    let mut a = clip("a", 0, "v", (4, 24));
    a.speed = Some(Keyed::Num(2.0));
    (a.speed_from, a.speed_cut) = (Some(4), Some(0));
    a.duration = Some(10);
    a.transition = Some(into("b", "dissolve", 8, &json!(null)));
    let mut b = clip("b", 10, "v", (10, 30));
    b.speed = Some(Keyed::Num(-1.0));
    (b.speed_from, b.speed_cut) = (Some(30), Some(0));
    b.duration = Some(20);
    let (state, seq) = project(
        vec![asset("v", &long, AssetKind::Video, 40)],
        vec![Item::Clip(a), Item::Clip(b.clone())],
        vec![],
    );
    // Backwards, the four frames before it are the four after its out.
    assert_eq!(picture_reach(&state, &b), (10, 34));
    let file =
        ovs_render::speed_media::reversed_file(Path::new(&long), (10, 34), 30.0, false, &dir.0)
            .await
            .unwrap();
    let mut o = options(0, 30, Only::Video);
    let clip = Some(Reversed {
        file: file.to_string_lossy().into_owned(),
        end: 34,
    });
    let files = SpeedFiles {
        clip,
        ..SpeedFiles::default()
    };
    o.speed_files.insert("b".into(), files);
    let film = film_of(&dir, &state, &seq, &o).await;
    for n in 0..30i64 {
        let (fa, fb) = (level(4 + 2 * n), level(29 - (n - 10)));
        let want = if n < 6 {
            fa
        } else if n >= 14 {
            fb
        } else {
            let p = cut_progress(6, 14, n as f64);
            fa * (1.0 - p) + fb * p
        };
        let got = film.grey(n);
        assert!((got - want).abs() <= 4.0, "frame {n} is {got}, not {want}");
    }
}

/// A smooth clip shows its file's pictures one by one, also where it runs on under a transition; until there is one it is
/// refused, and read as any other in a preview.
#[tokio::test(flavor = "multi_thread")]
async fn a_smooth_clip_reads_the_file_made_for_it() {
    let dir = Dir::new();
    let long = counting(&dir, "long.mkv", 40).await;
    let mut a = clip("a", 0, "v", (10, 20));
    a.speed = Some(Keyed::Num(0.5));
    (a.speed_from, a.speed_cut) = (Some(10), Some(0));
    a.duration = Some(20);
    a.smooth = Some(true);
    a.transition = Some(into("b", "dissolve", 8, &json!(null)));
    let b = clip("b", 20, "v", (10, 30));
    let (state, seq) = project(
        vec![asset("v", &long, AssetKind::Video, 40)],
        vec![Item::Clip(a.clone()), Item::Clip(b)],
        vec![],
    );
    assert_eq!(ovs_project::cuts::picture_span(&state, &a), (0, 24));
    let dir_s = dir.0.to_string_lossy().into_owned();
    let req = ovs_render::smooth::SmoothReq::on(&state, &a, &dir_s).unwrap();
    assert_eq!(req.needed, (0, 24));
    let refused = ovs_render::preflight(&state, &seq, &dir_s).errors;
    assert_eq!(
        refused,
        [ovs_render::PreflightError::NotSmooth {
            items: vec!["a".into()]
        }]
    );

    let layers = resolve_timeline(&state, &seq, Range { start: 0, end: 40 }, &dir_s).unwrap();
    let files = || ovs_render::smooth::files_of(&state, &layers, &dir.0);
    assert!(files().is_empty());
    let film = film_of(&dir, &state, &seq, &options(0, 40, Only::Video)).await;
    assert!((film.grey(5) - level(12)).abs() <= 2.4, "{}", film.grey(5));

    let folder = req.folder(&dir.0).unwrap().join("own");
    std::fs::create_dir_all(&folder).unwrap();
    // One that does not reach far enough is not taken.
    std::fs::copy(&long, folder.join("0_23.mkv")).unwrap();
    assert!(files().is_empty());
    // Speed frame -5 is its first picture.
    std::fs::copy(&long, folder.join("-5_35.mkv")).unwrap();
    assert_eq!(ovs_render::preflight(&state, &seq, &dir_s).errors, []);
    let mut o = options(0, 40, Only::Video);
    o.speed_files = files();
    assert_eq!(o.speed_files["a"].smooth.as_ref().unwrap().from, -5);
    let film = film_of(&dir, &state, &seq, &o).await;
    for n in 0..40i64 {
        let (fa, fb) = (level(n + 5), level(10 + n - 20));
        let want = match n {
            ..16 => fa,
            24.. => fb,
            _ => {
                let p = cut_progress(16, 24, n as f64);
                fa * (1.0 - p) + fb * p
            }
        };
        let got = film.grey(n);
        assert!((got - want).abs() <= 4.0, "frame {n} is {got}, not {want}");
    }
    // From the middle, as a chunk reads it, and one frame alone.
    for (from, to) in [(9, 15), (11, 12)] {
        o.range = Range {
            start: from,
            end: to,
        };
        let part = film_of(&dir, &state, &seq, &o).await;
        for n in 0..to - from {
            let (got, want) = (part.grey(n), level(from + n + 5));
            assert!((got - want).abs() <= 4.0, "{from}+{n} is {got}, not {want}");
        }
    }
}

/// A chunk that starts (or ends) inside a transition draws what one render of it all draws: a film with every kind on
/// one of its cuts, drawn whole, and in chunks that end near both edges of each.
#[tokio::test(flavor = "multi_thread")]
async fn a_chunk_border_inside_a_transition_leaves_no_trace() {
    let dir = Dir::new();
    let long = counting(&dir, "long.mkv", 40).await;
    let blue = flat(&dir, "blue.png", "0x283cc8").await;
    let kinds = [
        ("dissolve", json!(null)),
        ("dip", json!({ "color": "#ffffff" })),
        ("push", json!({ "direction": "up" })),
        ("wipe", json!({ "direction": "down-left", "softness": 30 })),
        ("wipe", json!({ "direction": "left" })),
        ("zoom", json!(null)),
        ("whip", json!(null)),
    ];
    // 20 frames each: the film (its hidden footage runs out on the right of its last one) and the picture by turns.
    let last = kinds.len();
    let items = (0..=last).map(|k| {
        let from = if k == last - 1 { 20 } else { 10 };
        let (file, range) = [("v", (from, from + 20)), ("b", (0, 20))][k % 2];
        let mut c = clip(&format!("c{k}"), 20 * k as i64, file, range);
        c.transition = kinds
            .get(k)
            .map(|(kind, settings)| into(&format!("c{}", k + 1), kind, 14, settings));
        c.fade_out = (k == last).then_some(9);
        Item::Clip(c)
    });
    let (state, seq) = project(
        vec![
            asset("v", &long, AssetKind::Video, 40),
            asset("b", &blue, AssetKind::Image, 300),
        ],
        items.collect(),
        vec![],
    );
    let end = 20 * (last as i64 + 1);
    let whole = film(&dir, &state, &seq, 0, end).await.0;
    let cuts = (1..=last as i64).flat_map(|k| [20 * k - 6, 20 * k + 5]);
    let mut parts = vec![];
    let mut from = 0;
    for to in cuts.chain([end - 5, end]) {
        parts.extend(film(&dir, &state, &seq, from, to).await.0);
        from = to;
    }
    let size = W * H * 3;
    let frames = whole.chunks(size).zip(parts.chunks(size));
    let apart = |(n, (a, b)): (usize, (&[u8], &[u8]))| {
        let most = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        (most > 0).then(|| {
            format!(
                "frame {n} ({}): {most}",
                kinds[(n.max(10) - 10) / 20 % last].0
            )
        })
    };
    let found: Vec<String> = frames.enumerate().filter_map(apart).collect();
    assert_eq!(whole.len(), parts.len());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_fades_in_from_what_is_below_and_out_to_it() {
    let dir = Dir::new();
    let red = flat(&dir, "red.png", "0xc82828").await;
    let mut a = clip("a", 0, "r", (0, 30));
    a.fade_in = Some(10);
    a.fade_out = Some(5);
    let (state, seq) = project(
        vec![asset("r", &red, AssetKind::Image, 300)],
        vec![Item::Clip(a)],
        vec![],
    );
    let film = film(&dir, &state, &seq, 0, 30).await;
    for n in 0..30usize {
        let v = (n as f64 / 10.0).min((29 - n) as f64 / 5.0).min(1.0);
        let got = film.at(n, 100, 100);
        assert!(
            near(got, RED.map(|c| c * v), 7.0),
            "frame {n}: {got:?} at {v}"
        );
    }
}

/// Clips that do not fill the frame cross over what is below them, and one drawn above stays above.
#[tokio::test(flavor = "multi_thread")]
async fn a_transition_keeps_what_is_below_and_above_it() {
    let dir = Dir::new();
    let (mut state, seq) = two(&dir, "dissolve", &json!(null)).await;
    let green = flat(&dir, "green.png", "0x20a020").await;
    state
        .project
        .assets
        .insert("g".into(), asset("g", &green, AssetKind::Image, 300));
    let q = state.sequences.get_mut(&seq).unwrap();
    for it in &mut q.tracks[0].items {
        if let Item::Clip(c) = it {
            c.transform.scale = Keyed::Num(0.5);
        }
    }
    let mut below = q.tracks[0].clone();
    below.id = "below".into();
    below.items = vec![Item::Clip(clip("under", 0, "g", (0, 40)))];
    let mut above = below.clone();
    above.id = "above".into();
    let mut top = clip("top", 0, "g", (0, 40));
    top.transform.scale = Keyed::Num(0.1);
    above.items = vec![Item::Clip(top)];
    q.tracks.insert(0, below);
    q.tracks.insert(2, above);
    let film = film(&dir, &state, &seq, 0, 40).await;
    let green = [32.0, 160.0, 32.0];
    for n in 0..40usize {
        assert!(near(film.at(n, 20, 20), green, 7.0), "outside, frame {n}");
        assert!(near(film.at(n, 160, 90), green, 7.0), "on top, frame {n}");
        let m = match n {
            0..14 => 0.0,
            14..26 => cut_progress(14, 26, n as f64),
            _ => 1.0,
        };
        let got = film.at(n, 100, 90);
        assert!(
            near(got, mix(RED, BLUE, m), 7.0),
            "between, frame {n}: {got:?}"
        );
    }
}

pub(crate) async fn tone(dir: &Dir, name: &str, loud: f64) -> String {
    let graph = format!("aevalsrc='{loud}*sin(2*PI*1000*t)':s=48000:d=4");
    made(dir, name, &graph, &["-c:a", "pcm_s16le"]).await
}

pub(crate) fn hears(s: &[f64], points: &[(f64, f64)], by: f64) {
    for (sec, want) in points {
        let got = s[(sec * 100.0).round() as usize];
        assert!((got - want).abs() < by, "at {sec} s: {got}, not {want}");
    }
}

/// A tone that goes to silence under a dissolve: along the crossfade's curve; with no sound past the cut it is gone at
/// the cut; and `sound: false` cuts hard.
#[tokio::test(flavor = "multi_thread")]
async fn sounds_cross_over_a_transition() {
    let dir = Dir::new();
    let a_tone = tone(&dir, "a.wav", 0.5).await;
    let silent = tone(&dir, "z.wav", 0.0).await;
    let run = async |a_out: i64, sound: Option<bool>| {
        let mut a = clip("a", 0, "a", (a_out - 60, a_out));
        let mut t = into("z", "dissolve", 30, &json!(null));
        t.sound = sound;
        a.transition = Some(t);
        let z = clip("z", 60, "z", (30, 60));
        let (state, seq) = project(
            vec![
                asset("a", &a_tone, AssetKind::Audio, 120),
                asset("z", &silent, AssetKind::Audio, 120),
            ],
            vec![],
            vec![Item::Clip(a), Item::Clip(z)],
        );
        loud(&dir, &state, &seq, 0, 90).await
    };
    // The window is 45..75, so 1.5 s to 2.5 s.
    let s = run(90, None).await;
    let curve = [
        (1.0, 0.5),
        (1.45, 0.5),
        (2.0, 0.375),
        (2.25, 0.5 * 0.4375),
        (2.6, 0.0),
    ];
    hears(&s, &curve, 0.02);
    let s = run(120, None).await;
    hears(
        &s,
        &[(1.45, 0.5), (1.75, 0.375), (1.99, 0.02), (2.05, 0.0)],
        0.02,
    );
    let s = run(90, Some(false)).await;
    hears(&s, &[(1.98, 0.5), (2.01, 0.0)], 0.01);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sound_fades_and_a_chunk_border_leaves_no_step() {
    let dir = Dir::new();
    let t = tone(&dir, "a.wav", 0.5).await;
    let mut a = clip("a", 0, "a", (0, 90));
    a.fade_in = Some(30);
    a.fade_out = Some(30);
    a.volume_db = Keyed::Num(-6.0206);
    let (state, seq) = project(
        vec![asset("a", &t, AssetKind::Audio, 120)],
        vec![],
        vec![Item::Clip(a)],
    );
    let whole = loud(&dir, &state, &seq, 0, 90).await;
    let points = [
        (0.0, 0.0),
        (0.5, 0.125),
        (1.5, 0.25),
        (2.5, 0.125),
        (2.98, 0.0),
    ];
    hears(&whole, &points, 0.01);
    let mut parts = loud(&dir, &state, &seq, 0, 15).await;
    parts.extend(loud(&dir, &state, &seq, 15, 90).await);
    for (i, (a, b)) in whole.iter().zip(&parts).enumerate() {
        assert!((a - b).abs() < 0.004, "at {i}: {a} {b}");
    }
}

/// The sound of a clip with speed is made with what plays past its edges, and read from where it starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_sped_up_sound_runs_on_past_the_cut() {
    let dir = Dir::new();
    let t = tone(&dir, "a.wav", 0.5).await;
    let silent = tone(&dir, "z.wav", 0.0).await;
    let mut a = clip("a", 0, "a", (0, 60));
    a.speed = Some(Keyed::Num(2.0));
    (a.speed_from, a.speed_cut) = (Some(0), Some(0));
    a.duration = Some(30);
    a.transition = Some(into("z", "dissolve", 20, &json!(null)));
    let z = clip("z", 30, "z", (30, 60));
    let (state, seq) = project(
        vec![
            asset("a", &t, AssetKind::Audio, 120),
            asset("z", &silent, AssetKind::Audio, 120),
        ],
        vec![],
        vec![Item::Clip(a.clone()), Item::Clip(z)],
    );
    let r = sound_reach(&state, &a);
    let map = r.map.unwrap();
    assert_eq!((r.len, r.range, map.cut), (40, (0, 80), 0));
    let req = ovs_render::speed_sound::SoundReq {
        src: t.into(),
        map: map.clone(),
        len: r.len,
        fps: 30.0,
        sample_rate: 48000,
        range: r.range,
    };
    let file = ovs_render::speed_sound::speed_sound(&req, &dir.0)
        .await
        .unwrap();
    let mut o = options(0, 60, Only::Audio);
    let sound = SpeedSound {
        file: file.to_string_lossy().into_owned(),
        cut: map.cut,
    };
    o.speed_sounds.insert("a".into(), sound);
    let s = loud_of(&dir, &state, &seq, &o).await;
    // The window is 20..40, so 0.67 s to 1.33 s.
    let points = [(0.5, 0.5), (1.0, 0.375), (1.17, 0.5 * 0.4375), (1.4, 0.0)];
    hears(&s, &points, 0.05);
}

/// The whole render: chunks far from a transition are kept when it changes, the ones it is in are made again, and an
/// unchanged render makes none.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_a_transition_makes_only_its_chunks_again() {
    let dir = Dir::new();
    let (mut state, seq) = two(&dir, "dissolve", &json!(null)).await;
    let mut c = clip("c", 40, "r", (0, 40));
    c.fade_out = Some(5);
    let q = state.sequences.get_mut(&seq).unwrap();
    q.tracks[0].items.push(Item::Clip(c));
    let out = dir.0.join("out.mp4");
    let go = async |state: &State| {
        let (progress, _) = tokio::sync::mpsc::channel(4096);
        let r = ovs_render::render_timeline(TimelineRenderReq {
            project_dir: dir.0.clone(),
            state: Arc::new(state.clone()),
            seq_id: seq.clone(),
            preset: crate::render_timeline::small(),
            out_file: out.clone(),
            // 20 frames: the transition (14..26) lies over the first border.
            chunk_sec: Some(20.0 / 30.0),
            cancel: CancellationToken::new(),
            progress,
            runtime_js: ovs_render::scene::scene_runtime_path(),
            range: None,
        })
        .await
        .unwrap();
        (r.chunks, r.resumed)
    };
    let set = |state: &mut State, t: Option<Transition>| {
        let q = state.sequences.get_mut(&seq).unwrap();
        let Item::Clip(a) = &mut q.tracks[0].items[0] else {
            panic!()
        };
        a.transition = t;
    };
    assert_eq!(go(&state).await, (4, 0));
    assert_eq!(go(&state).await, (4, 4), "nothing changed");
    let wipe = into("b", "wipe", 12, &json!(null));
    set(&mut state, Some(wipe.clone()));
    assert_eq!(go(&state).await, (4, 2), "the two it lies in");
    set(&mut state, None);
    assert_eq!(go(&state).await, (4, 2));
    // After the cut only: the first chunk is what it was without one.
    set(
        &mut state,
        Some(Transition {
            align: Some(CutAlign::Start),
            ..wipe
        }),
    );
    assert_eq!(go(&state).await, (4, 3), "only the chunk after the cut");
}

/// A transition page: the second picture comes in from the left behind a bar of the page's colour, and the first one
/// darkens to it. OVS tells it how far the transition is and which picture it has.
const CURTAIN: &str = r##"<!-- ovs-effect: {"title": "Curtain", "about": "A bar uncovers the next picture.", "alpha": true, "settings": [{"name": "progress", "kind": "number", "min": 0, "max": 1, "default": 0.5}, {"name": "side", "kind": "choice", "options": ["from", "to"], "default": "to"}, {"name": "tint", "kind": "color", "default": "#00ff00"}]} -->
<!doctype html>
<html><head><meta charset="utf-8"></head><body>
<script>
ovs.shader({glsl: `
void main() {
  vec4 c = texture(ovs_input, ovs_uv);
  if (side == 0) ovs_color = vec4(c.rgb * (1.0 - progress), c.a);
  else if (ovs_uv.x < progress - 0.1) ovs_color = c;
  else ovs_color = vec4(tint, ovs_uv.x < progress ? 1.0 : 0.0);
}
`})
</script>
</body></html>
"##;

/// A page's transition in the real render, over a chunk border: what each frame shows is what the page was told for it,
/// the clips outside the window are untouched, and a changed setting makes only the chunks it is in again.
#[tokio::test(flavor = "multi_thread")]
async fn a_transition_page_draws_both_pictures() {
    let dir = Dir::new();
    std::fs::create_dir_all(dir.0.join("effects")).unwrap();
    std::fs::write(dir.0.join("effects/커튼 curtain.html"), CURTAIN).unwrap();
    let kind = "effects/커튼 curtain.html";
    let (mut state, seq) = two(&dir, kind, &json!(null)).await;
    let out = dir.0.join("out.mp4");
    let go = async |state: &State| {
        let (progress, _) = tokio::sync::mpsc::channel(4096);
        let r = ovs_render::render_timeline(TimelineRenderReq {
            project_dir: dir.0.clone(),
            state: Arc::new(state.clone()),
            seq_id: seq.clone(),
            preset: crate::render_timeline::small(),
            out_file: out.clone(),
            chunk_sec: Some(10.0 / 30.0),
            cancel: CancellationToken::new(),
            progress,
            runtime_js: ovs_render::scene::scene_runtime_path(),
            range: None,
        })
        .await
        .unwrap();
        let raw = dir.0.join("out.raw");
        // In the colours the file says it has.
        let size = format!("scale={W}x{H}:flags=area,format=rgb24");
        let args = [
            "-y".into(),
            "-hide_banner".into(),
            "-i".into(),
            r.out_file.clone().into_os_string(),
            "-vf".into(),
            size.into(),
            "-f".into(),
            "rawvideo".into(),
            raw.clone().into_os_string(),
        ];
        ffmpeg(args.to_vec(), "read back").await;
        (Film(std::fs::read(raw).unwrap()), r.chunks, r.resumed)
    };
    let seen = |f: &Film, tint: [f64; 3]| {
        for n in 0..40usize {
            for x in [8usize, 60, 130, 200, 260, 312] {
                let at = (x as f64 + 0.5) / W as f64;
                let p = cut_progress(14, 26, n as f64);
                let want = match n {
                    0..14 => RED,
                    26.. => BLUE,
                    _ if at < p - 0.1 => BLUE,
                    _ if at < p => tint,
                    _ => RED.map(|c| c * (1.0 - p)),
                };
                // Not right on an edge: the encoder softens it.
                if (14..26).contains(&n) && [p, p - 0.1].iter().any(|e| (at - e).abs() < 0.03) {
                    continue;
                }
                let got = f.at(n, x, 90);
                assert!(
                    near(got, want, 14.0),
                    "frame {n} x {x}: {got:?}, not {want:?}"
                );
            }
        }
    };
    let (f, chunks, _) = go(&state).await;
    assert_eq!(chunks, 4);
    seen(&f, [0.0, 255.0, 0.0]);
    assert_eq!(go(&state).await.2, 4, "nothing changed");
    let q = state.sequences.get_mut(&seq).unwrap();
    let Item::Clip(a) = &mut q.tracks[0].items[0] else {
        panic!()
    };
    a.transition = Some(into("b", kind, 12, &json!({"tint": "#ffffff"})));
    let (f, _, resumed) = go(&state).await;
    assert_eq!(resumed, 2, "the two it lies in");
    seen(&f, [255.0; 3]);
    // Its page gone: said by name before anything is made.
    std::fs::remove_file(dir.0.join(kind)).unwrap();
    let errors = ovs_render::preflight(&state, &seq, &dir.0.to_string_lossy()).errors;
    assert_eq!(
        serde_json::to_value(errors).unwrap(),
        json!([{"code": "MissingEffect", "path": kind}])
    );
}

/// A scene in a transition past its end reads its own frames, then its last one.
#[test]
fn a_scene_past_its_end_holds_its_last_frame() {
    let scene = |id: &str, start: i64, transition| {
        Item::Scene(SceneItem {
            id: id.into(),
            start,
            version: 1,
            duration: 30,
            src: "scenes/a.html".into(),
            r#in: 0,
            props: Map::new(),
            transform: DEFAULT_TRANSFORM,
            shapes: None,
            transition,
            fade_in: None,
            fade_out: None,
        })
    };
    let to_b = into("b", "dissolve", 10, &json!(null));
    let (state, seq) = project(
        vec![],
        vec![scene("a", 0, Some(to_b)), scene("b", 30, None)],
        vec![],
    );
    let mut o = options(0, 60, Only::Video);
    let layers = resolve_timeline(&state, &seq, o.range, "").unwrap();
    for id in ["a", "b"] {
        o.scene_files.insert(id.into(), format!("{id}.mov"));
    }
    let g = build_graph(&layers, &o).unwrap();
    let of_a = g.inputs.iter().filter(|i| i.contains(&"a.mov".into()));
    assert_eq!(of_a.count(), 2, "{:?}", g.inputs);
    // Output frames 25..35: its frames 25..30, the last of them held by the time map.
    assert!(g.filter.contains("setpts@p1"), "{}", g.filter);
}
