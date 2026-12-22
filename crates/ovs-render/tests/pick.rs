//! One colour only in a render (compose/pick.rs): the filters' text where nothing is picked, and a whole render whose
//! every frame shows the grade of that frame on the picked colour alone, with keys on the pick's own numbers, on what
//! runs inside it and on what stands behind it. How a picture's colours compare with the preview's: color_parity.rs.
use super::common::{asset, clip, empty_seq};
use ovs_project::grade::{Cube, grade_at};
use ovs_project::pick::{pick_at, pick_axes, pick_level, pick_scale};
use ovs_project::{
    AssetKind, ClipItem, Color, CreateProjectOpts, Item, Keyed, State, create_project,
};
use ovs_render::compose::chain;
use ovs_render::compose::grade::{lut_files, luts_of};
use ovs_render::compose::graph::{GraphError, GraphOptions, build_graph};
use ovs_render::compose::resolve::{Layer, Range, resolve_timeline};
use ovs_render::scene::CancellationToken;
use ovs_render::{Preset, TimelineRenderReq, preset, render_timeline};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ovs-pick 색 {}-{:08x}",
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

/// Swaps red and blue and lifts green.
fn cube_text() -> String {
    let mut s = String::from("LUT_3D_SIZE 2\n");
    for i in 0..8 {
        let [r, g, b] = [i & 1, i >> 1 & 1, i >> 2 & 1];
        s += &format!("{b} {} {r}\n", 0.3 + 0.7 * g as f64);
    }
    s
}

fn color(v: Value) -> Color {
    serde_json::from_value(v).unwrap()
}

fn keys(k: &[(i64, f64)]) -> Value {
    json!({"keys": k.iter().map(|(f, v)| json!({"f": f, "v": v})).collect::<Vec<_>>()})
}

/// A 320x180 project of 30 frames a second that shows the picture `file` through one clip of `len` frames.
fn project(file: &Path, len: i64, change: impl FnOnce(&mut ClipItem)) -> State {
    let (mut project, _) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            width: Some(320),
            height: Some(180),
        },
    );
    let mut a = asset("a", &file.to_string_lossy(), AssetKind::Image, false, None);
    (a.src_fps, a.width, a.height) = (None, Some(320.0), Some(180.0));
    project.assets.insert(a.id.clone(), a);
    let Item::Clip(mut k) = clip("k", 0, len, "a") else {
        unreachable!()
    };
    change(&mut k);
    let seq = empty_seq("s", vec![Item::Clip(k)]);
    project.main_sequence = seq.id.clone();
    State::new(project, vec![seq])
}

const RANGE: Range = Range { start: 0, end: 30 };

fn layers(c: Value, dir: &Path) -> Vec<Layer> {
    let s = project(Path::new("C:/a.png"), 30, |k| k.color = Some(color(c)));
    resolve_timeline(&s, "s", RANGE, &dir.to_string_lossy()).unwrap()
}

#[tokio::test]
async fn a_pick_changes_nothing_by_itself_and_its_table_is_a_lut_of_the_render() {
    let tmp = TempDir::new();
    let graph = |layers: &[Layer], files: &std::collections::HashMap<String, String>| {
        let mut o: GraphOptions = serde_json::from_value(json!({
            "width": 320, "height": 180, "fps": 30, "range": RANGE, "useProxies": false, "only": "video",
        }))
        .unwrap();
        o.lut_files = files.clone().into_iter().collect();
        build_graph(layers, &o)
    };
    let none = Default::default();
    let bare = layers(json!({"pick": "#C81E1E", "pickRange": 0.4}), &tmp.0);
    assert!(chain::is_legacy(&bare[0]));
    let picked = layers(json!({"pick": "#C81E1E", "saturation": -1}), &tmp.0);
    assert!(
        matches!(graph(&picked, &none), Err(GraphError::MissingLut { lut, .. }) if lut == "pick:#c81e1e")
    );
    let files = lut_files(luts_of(&picked), &tmp.0).await.unwrap();
    assert!(Path::new(&files["pick:#c81e1e"]).is_file());
    let files = files.into_iter().collect();
    assert!(!graph(&bare, &files).unwrap().filter.contains("maskedmerge"));
    let text = graph(&picked, &files).unwrap().filter;
    assert!(
        text.contains("lutrgb@n0") && text.contains("maskedmerge=planes=7"),
        "{text}"
    );
    // Without the pick it is the text it has always been.
    let plain = layers(json!({"saturation": -1}), &tmp.0);
    let text = graph(&plain, &none).unwrap().filter;
    assert!(
        !text.contains("maskedmerge") && !text.contains("lutrgb"),
        "{text}"
    );
}

/// 40 frames, the left half red and the right half blue, the grade kept to a red. Its range is keyed from none of it to
/// all, over a wheel, a LUT's strength, an opacity and a size that are keyed too.
#[tokio::test(flavor = "multi_thread")]
async fn every_frame_shows_its_own_grade_on_the_picked_colour_alone() {
    const RED: [u8; 3] = [190, 40, 50];
    const BLUE: [u8; 3] = [40, 70, 180];
    const N: usize = 40;
    let tmp = TempDir::new();
    let png = tmp.0.join("색.png");
    let mut c = std::process::Command::new(ovs_media::ffmpeg_path().expect("set OVS_FFMPEG"));
    c.args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("color=c=0xbe2832:s=320x180,format=rgb24,drawbox=x=160:y=0:w=160:h=180:color=0x2846b4:t=fill")
        .args(["-frames:v", "1"])
        .arg(&png);
    assert!(c.status().unwrap().success());
    std::fs::write(tmp.0.join("luts/바꿈.cube"), cube_text()).unwrap();
    let cube = Cube::parse(&cube_text()).unwrap();
    let col = color(json!({
        "gainR": keys(&[(0, -0.5), (39, 0.3)]),
        "lut": "luts/바꿈.cube",
        "lutStrength": keys(&[(5, 0.0), (30, 1.0)]),
        "pick": "#c81e1e",
        "pickRange": keys(&[(0, 0.0), (39, 0.4)]),
        "pickEdge": keys(&[(0, 0.05), (39, 0.4)]),
    }));
    let opacity: Keyed = serde_json::from_value(keys(&[(0, 1.0), (39, 0.5)])).unwrap();
    let state = project(&png, N as i64, |k| {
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
        .args(["-vf", "split[a][b];[a]crop=60:60:50:60,scale=1:1:flags=area,format=rgb24[c];[b]crop=60:60:210:60,scale=1:1:flags=area,format=rgb24[d];[c][d]hstack"])
        .args(["-f", "rawvideo", "-"])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(raw.len(), N * 6);
    let mut wrong = vec![];
    let mut shares = vec![];
    for (n, got) in raw.chunks(6).enumerate() {
        let f = n as f64;
        let (g, p) = (
            grade_at(Some(&col), f).unwrap(),
            pick_at(Some(&col), f).unwrap(),
        );
        let axes = pick_axes(&p.color);
        for (rgb, got) in [(RED, &got[..3]), (BLUE, &got[3..])] {
            let s = rgb.map(|c| pick_scale(f64::from(c) / 255.0));
            let far = (0..3)
                .map(|i| (0..3).map(|k| axes.rows[i][k] * s[k]).sum::<f64>() - axes.at[i])
                .map(|d| d * d)
                .sum::<f64>()
                .sqrt();
            let share = f64::from(pick_level(far.min(1.0) * 255.0, &p)) / 255.0;
            if rgb == RED {
                shares.push(share);
            }
            let t = g.table();
            let tabled = [0, 1, 2].map(|c| t[c][rgb[c] as usize]);
            let through = cube.apply(tabled);
            let want = [0, 1, 2].map(|c| {
                let v = f64::from(tabled[c]) * (1.0 - g.lut_strength)
                    + f64::from(through[c]) * g.lut_strength;
                (v * share + f64::from(rgb[c]) * (1.0 - share)) * opacity.at(f)
            });
            if (0..3).any(|c| (want[c] - f64::from(got[c])).abs() > 7.0) {
                wrong.push(format!(
                    "frame {n}, share {share:.2}: {got:?}, not {want:?}"
                ));
            }
        }
    }
    assert!(shares[0] < 0.1 && shares[N - 1] == 1.0, "{shares:?}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
