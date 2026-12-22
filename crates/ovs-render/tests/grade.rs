//! The wheels, curves and LUT of a clip in a render (pro editor, stage 4): their filters' text, and a whole render
//! whose every frame shows the grade of that frame, with a LUT that fades in (the split and its commands) under a clip
//! that also fades and moves. How a picture's colours compare with the preview's: color_parity.rs.
use super::common::{asset, clip, empty_seq};
use ovs_project::grade::{Cube, GradeValues, grade_at};
use ovs_project::{
    Asset, AssetKind, ClipItem, Color, CreateProjectOpts, Item, Keyed, State, create_project,
};
use ovs_render::compose::chain;
use ovs_render::compose::grade::{GradeUse, grade_filters, lut_files, luts_of};
use ovs_render::compose::graph::{GraphError, GraphOptions, build_graph};
use ovs_render::compose::resolve::{Layer, Range, resolve_timeline};
use ovs_render::scene::CancellationToken;
use ovs_render::{Preset, TimelineRenderReq, preset, render_timeline};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ovs-grade 룩 {}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(p.join("luts")).unwrap();
        TempDir(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Swaps red and blue and lifts green: far from the picture's own colours.
fn cube_text() -> String {
    let mut s = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                s += &format!("{b} {} {r}\n", 0.3 + 0.7 * g as f64);
            }
        }
    }
    s
}

fn color(v: serde_json::Value) -> Color {
    serde_json::from_value(v).unwrap()
}

/// A 320x180 project of 30 frames a second that shows `a` through one clip of `len` frames.
fn project(a: Asset, len: i64, change: impl FnOnce(&mut ClipItem)) -> State {
    let (mut project, _) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            width: Some(320),
            height: Some(180),
        },
    );
    project.assets.insert(a.id.clone(), a);
    let Item::Clip(mut k) = clip("k", 0, len, "a") else {
        unreachable!()
    };
    change(&mut k);
    let seq = empty_seq("s", vec![Item::Clip(k)]);
    project.main_sequence = seq.id.clone();
    State::new(project, vec![seq])
}

fn video() -> Asset {
    asset("a", "C:/v.mp4", AssetKind::Video, false, None)
}

const RANGE: Range = Range { start: 0, end: 30 };

fn layers(color: Option<Color>, dir: &Path) -> Vec<Layer> {
    let s = project(video(), 30, |k| k.color = color);
    resolve_timeline(&s, "s", RANGE, &dir.to_string_lossy()).unwrap()
}

#[test]
fn the_text_of_a_grade() {
    let filters = |g: &GradeValues| {
        let g = Some(g);
        grade_filters(g, 3, &GradeUse::of([g], Some("C:/p q/a.cube")), &|_| None).join(",")
    };
    assert_eq!(filters(&GradeValues::NEUTRAL), "");
    let wheels = GradeValues {
        lift: [0.5, 0.0, 0.0],
        gamma: [0.0, 1.0, 0.0],
        gain: [0.0, 0.0, 0.25],
        ..GradeValues::NEUTRAL
    };
    assert_eq!(
        filters(&wheels),
        "lutrgb@l3=r='floor(clip(clip((val/255+0.25*(1-val/255)),0,1),0,1)*255+0.5)'\
         :g='floor(clip(pow(val/255,0.5),0,1)*255+0.5)'\
         :b='floor(clip(clip(val/255*1.25,0,1),0,1)*255+0.5)'"
    );
    let lut = |s: f64| GradeValues {
        lut: Some("luts/a.cube".into()),
        lut_strength: s,
        ..GradeValues::NEUTRAL
    };
    let whole = filters(&lut(1.0));
    assert!(
        whole.starts_with("lut3d=file=") && !whole.contains("split"),
        "{whole}"
    );
    assert_eq!(filters(&lut(0.0)), "");
    let part = filters(&lut(0.25));
    assert!(part.starts_with("split[gp3][gq3];"), "{part}");
    assert!(part.contains("floor(val*0.75+0.5)") && part.contains("floor(val*0.25+0.5)"));
}

#[test]
fn a_clip_without_a_grade_keeps_its_text_and_a_lut_without_a_file_is_an_error() {
    let tmp = TempDir::new();
    let graph = |c: Option<serde_json::Value>| {
        let layers = layers(c.map(color), &tmp.0);
        let o: GraphOptions = serde_json::from_value(json!({
            "width": 320, "height": 180, "fps": 30, "range": RANGE, "useProxies": false, "only": "video",
        }))
        .unwrap();
        (chain::is_legacy(&layers[0]), build_graph(&layers, &o))
    };
    let (legacy, plain) = graph(None);
    assert!(legacy);
    let (legacy, graded) = graph(Some(json!({"gainR": 0.2})));
    assert!(!legacy);
    assert!(graded.unwrap().filter.contains("lutrgb@l"));
    assert!(!plain.unwrap().filter.contains("lutrgb"));
    let (_, missing) = graph(Some(json!({"lut": "luts/film.cube"})));
    assert!(
        matches!(missing, Err(GraphError::MissingLut { item, lut }) if item == "k" && lut == "luts/film.cube")
    );
}

#[tokio::test]
async fn a_lut_is_prepared_once_and_a_bad_one_names_itself() {
    let tmp = TempDir::new();
    let layers = layers(Some(color(json!({"lut": "luts/필름.cube"}))), &tmp.0);
    let e = lut_files(luts_of(&layers), &tmp.0)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("luts/필름.cube") && e.contains("clip k"), "{e}");
    std::fs::write(
        tmp.0.join("luts/필름.cube"),
        "LUT_1D_SIZE 2\n0 0 0\n1 1 1\n",
    )
    .unwrap();
    let e = lut_files(luts_of(&layers), &tmp.0)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("1D LUT"), "{e}");
    std::fs::write(tmp.0.join("luts/필름.cube"), cube_text()).unwrap();
    let one = lut_files(luts_of(&layers), &tmp.0).await.unwrap();
    assert_eq!(one, lut_files(luts_of(&layers), &tmp.0).await.unwrap());
    assert!(Path::new(&one["luts/필름.cube"]).is_file());
    assert_eq!(
        std::fs::read_dir(tmp.0.join("cache/luts")).unwrap().count(),
        1
    );
}

/// 40 frames of one colour whose wheels, LUT strength, opacity and place are all keyed: every frame is the grade the
/// model gives for it, over black.
#[tokio::test(flavor = "multi_thread")]
async fn every_frame_shows_its_own_grade() {
    const RGB: [u8; 3] = [150, 100, 60];
    const N: usize = 40;
    let tmp = TempDir::new();
    let png = tmp.0.join("색.png");
    let mut c = std::process::Command::new(ovs_media::ffmpeg_path().expect("set OVS_FFMPEG"));
    c.args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("color=c=0x96643c:s=320x180,format=rgb24")
        .args(["-frames:v", "1"])
        .arg(&png);
    assert!(c.status().unwrap().success());
    std::fs::write(tmp.0.join("luts/바꿈.cube"), cube_text()).unwrap();
    let cube = Cube::parse(&cube_text()).unwrap();

    let keys = |k: &[(i64, f64)]| json!({"keys": k.iter().map(|(f, v)| json!({"f": f, "v": v})).collect::<Vec<_>>()});
    let col = color(json!({
        "gainR": keys(&[(0, -0.5), (39, 0.5)]),
        "liftG": keys(&[(0, 0.0), (20, 0.4)]),
        "curveB": [[0, 0.1], [0.5, 0.6], [1, 1]],
        "lut": "luts/바꿈.cube",
        "lutStrength": keys(&[(5, 0.0), (30, 1.0)]),
    }));
    let opacity: Keyed = serde_json::from_value(keys(&[(0, 1.0), (39, 0.5)])).unwrap();
    let mut a = asset("a", &png.to_string_lossy(), AssetKind::Image, false, None);
    (a.src_fps, a.width, a.height) = (None, Some(320.0), Some(180.0));
    let state = project(a, N as i64, |k| {
        k.color = Some(col.clone());
        k.transform.opacity = opacity.clone();
        k.transform.scale = serde_json::from_value(keys(&[(0, 1.2), (39, 1.0)])).unwrap();
    });
    let out = tmp.0.join("out.mp4");
    let (tx, rx) = mpsc::channel(4096);
    drop(rx);
    render_timeline(TimelineRenderReq {
        project_dir: tmp.0.clone(),
        state: Arc::new(state),
        seq_id: "s".into(),
        preset: Preset {
            width: 320,
            height: 180,
            ..*preset("preview").unwrap()
        },
        out_file: out.clone(),
        chunk_sec: None,
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();
    let raw = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&out)
        .args(["-vf", "crop=80:80,scale=1:1:flags=area,format=rgb24"])
        .args(["-f", "rawvideo", "-"])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(raw.len(), N * 3);
    let mut wrong = vec![];
    for (n, got) in raw.chunks(3).enumerate() {
        let g = grade_at(Some(&col), n as f64).unwrap();
        let t = g.table();
        let tabled = [0, 1, 2].map(|c| t[c][RGB[c] as usize]);
        let through = cube.apply(tabled);
        let o = opacity.at(n as f64);
        let want = [0, 1, 2].map(|c| {
            let v = f64::from(tabled[c]) * (1.0 - g.lut_strength)
                + f64::from(through[c]) * g.lut_strength;
            v * o
        });
        if (0..3).any(|c| (want[c] - f64::from(got[c])).abs() > 5.0) {
            wrong.push(format!("frame {n}: {got:?}, not {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
