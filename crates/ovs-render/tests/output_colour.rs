//! The render's one colour space (pro editor, stage 4): every chunk comes out in BT.709, tagged, whatever it shows, so
//! no colour shifts where two chunks meet. Before this a chunk of scenes alone was BT.601 without a tag beside BT.709
//! ones, an SD clip's chunk was tagged BT.601, and a blend made a chunk BT.601 again.
//!
//! Prerequisites as in `render_timeline.rs`; pixels are read as a player of HD video reads them (BT.709, limited).
#[path = "../../ovs-media/tests/common/hdr_patches.rs"]
mod hdr_patches;

use ovs_project::{
    Asset, AssetKind, Blend, ClipItem, CreateProjectOpts, DEFAULT_TRANSFORM, Item, Keyed,
    SceneItem, State, Track, TrackKind, create_project,
};
use ovs_render::scene::CancellationToken;
use ovs_render::{Preset, TimelineRenderReq, preset, render_timeline};
use serde_json::{Map, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;

/// The one colour every source of these tests shows.
const COLOUR: [u8; 3] = [208, 40, 40];
const SCENE: &str = r#"<!doctype html><html><body style="margin:0;background:#d02828"><script>
window.__ovs = { ready: Promise.resolve(), durationInFrames: 4, seek: async () => {}, setProps: async () => {} }
</script></body></html>"#;

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ovs-colour {}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(p.join("scenes")).unwrap();
        TempDir(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn ffmpeg(args: &[&str], out: &Path) {
    let mut a: Vec<OsString> = ["-y", "-v", "error"].map(OsString::from).into();
    a.extend(args.iter().map(OsString::from));
    a.push(out.as_os_str().to_owned());
    ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &a, Default::default())
        .await
        .unwrap();
}

/// The frames of each kind of chunk.
const LEN: i64 = 4;

/// [`LEN`] frames of [`COLOUR`] at `size`, stored in `matrix`'s values and tagged so, or not tagged at all.
async fn video(dir: &Path, name: &str, size: &str, matrix: &str, tagged: bool) -> String {
    let out = dir.join(name);
    let tag = match (matrix, tagged) {
        ("bt709", true) => {
            ",setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv"
        }
        (_, true) => {
            ",setparams=colorspace=smpte170m:color_primaries=smpte170m:color_trc=smpte170m:range=tv"
        }
        _ => {
            ",setparams=colorspace=unknown:color_primaries=unknown:color_trc=unknown:range=unknown"
        }
    };
    let graph = format!(
        "color=c=0xd02828:s={size}:r=30,format=rgb24,scale=out_color_matrix={matrix}:out_range=tv,format=yuv420p{tag}"
    );
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            &graph,
            "-frames:v",
            "4",
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

fn asset(id: &str, path: &str, kind: AssetKind) -> Asset {
    let mut v = serde_json::json!({
        "id": id, "path": path, "kind": if kind == AssetKind::Image { "image" } else { "video" },
        "durationFrames": LEN, "srcFps": 30, "width": 640, "height": 360, "hasAudio": false, "vfr": false, "proxy": null, "meta": {},
    });
    if kind == AssetKind::Image {
        v["srcFps"] = Value::Null;
    }
    serde_json::from_value(v).unwrap()
}

fn clip(start: i64, asset: &str) -> Item {
    let c: ClipItem = serde_json::from_value(serde_json::json!({
        "type": "clip", "id": format!("{asset}{start}"), "start": start, "version": 1, "asset": asset, "in": 0, "out": LEN,
        "volumeDb": 0, "transform": serde_json::to_value(DEFAULT_TRANSFORM).unwrap(),
    }))
    .unwrap();
    Item::Clip(c)
}

fn scene(start: i64, scale: f64, blend: Option<Blend>) -> Item {
    let mut t = DEFAULT_TRANSFORM;
    t.scale = Keyed::Num(scale);
    // A blended one stands beside the middle: what is read there is the clip, in a chunk that blends.
    if blend.is_some() {
        t.x = Keyed::Num(400.0);
    }
    t.blend = blend;
    Item::Scene(SceneItem {
        id: format!("s{start}"),
        start,
        version: 1,
        src: "scenes/red.html".into(),
        r#in: 0,
        duration: LEN,
        props: Map::new(),
        transform: t,
        shapes: None,
        transition: None,
        fade_in: None,
        fade_out: None,
        sound_fade_in: None,
        sound_fade_out: None,
    })
}

fn track(id: &str, items: Vec<Item>) -> Track {
    Track {
        id: id.into(),
        kind: TrackKind::Video,
        name: id.into(),
        muted: false,
        locked: false,
        solo: false,
        ripple: true,
        height: None,
        color: None,
        group: None,
        volume_db: None,
        pan: None,
        duck: None,
        look: None,
        items,
    }
}

/// The middle of every frame of `file` as three values: YUV as stored, whatever the file's tag says.
fn stored(file: &Path) -> Vec<[u8; 3]> {
    let out = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error"])
        // A tag that changes part-way would start the filters over.
        .args(ovs_media::KEEP_FILTERS)
        .arg("-i")
        .arg(file)
        .args(["-vf", "format=yuv420p,crop=2:2", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    let frames = out.stdout.as_chunks::<6>().0;
    frames.iter().map(|f| [f[0], f[4], f[5]]).collect()
}

/// What a player shows for `yuv` in an HD video: BT.709, limited range.
fn shown([y, u, v]: [u8; 3]) -> [i32; 3] {
    let y = (f64::from(y) - 16.0) * 255.0 / 219.0;
    let (cb, cr) = (
        (f64::from(u) - 128.0) * 255.0 / 224.0,
        (f64::from(v) - 128.0) * 255.0 / 224.0,
    );
    [
        y + 1.5748 * cr,
        y - 0.1873 * cb - 0.4681 * cr,
        y + 1.8556 * cb,
    ]
    .map(|c| c.round().clamp(0.0, 255.0) as i32)
}

fn tags(file: &Path) -> Vec<String> {
    let out = std::process::Command::new(ovs_media::ffprobe_path().unwrap())
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .arg("stream=color_range,color_space,color_transfer,color_primaries")
        .args(["-of", "default=nk=1:nw=1"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Every distinct tag set the frames of `file` carry: more than one means a tag that changes part-way.
fn frame_tags(file: &Path) -> std::collections::BTreeSet<String> {
    let out = std::process::Command::new(ovs_media::ffprobe_path().unwrap())
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .arg("frame=color_range,color_space,color_transfer,color_primaries")
        .args(["-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().trim_end_matches(',').to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

/// A few frames of each kind of chunk, a chunk each: every one the same colour, one tag from first frame to last.
#[tokio::test(flavor = "multi_thread")]
async fn one_colour_stays_the_same_across_every_kind_of_chunk() {
    let tmp = TempDir::new();
    let d = &tmp.0;
    std::fs::write(d.join("scenes/red.html"), SCENE).unwrap();
    let hd = video(d, "hd.mp4", "1280x720", "bt709", true).await;
    let hd_plain = video(d, "hd plain.mp4", "1280x720", "bt709", false).await;
    let sd = video(d, "sd.mp4", "640x360", "smpte170m", true).await;
    let sd_plain = video(d, "sd plain.mp4", "640x360", "smpte170m", false).await;
    let still = d.join("still.png");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=0xd02828:s=640x360,format=rgb24",
            "-frames:v",
            "1",
        ],
        &still,
    )
    .await;

    let (mut project, mut seq) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            width: Some(1280),
            height: Some(720),
        },
    );
    for (id, path, kind) in [
        ("hd", hd.as_str(), AssetKind::Video),
        ("hdp", &hd_plain, AssetKind::Video),
        ("sd", &sd, AssetKind::Video),
        ("sdp", &sd_plain, AssetKind::Video),
        ("still", still.to_str().unwrap(), AssetKind::Image),
    ] {
        project.assets.insert(id.into(), asset(id, path, kind));
    }
    let what = [
        "a scene alone",
        "an HD clip",
        "an SD clip",
        "an HD clip without a tag",
        "an SD clip without a tag",
        "a picture",
        "a scene over an HD clip",
        "a scene over an SD clip",
        "an HD clip beside a blended scene",
        "a scene over an HD clip without a tag",
    ];
    seq.tracks = vec![
        track(
            "v1",
            vec![
                clip(LEN, "hd"),
                clip(2 * LEN, "sd"),
                clip(3 * LEN, "hdp"),
                clip(4 * LEN, "sdp"),
                clip(5 * LEN, "still"),
                clip(6 * LEN, "hd"),
                clip(7 * LEN, "sd"),
                clip(8 * LEN, "hd"),
                clip(9 * LEN, "hdp"),
            ],
        ),
        track(
            "v2",
            vec![
                scene(0, 1.0, None),
                scene(6 * LEN, 0.5, None),
                scene(7 * LEN, 0.5, None),
                scene(8 * LEN, 0.2, Some(Blend::Screen)),
                scene(9 * LEN, 0.5, None),
            ],
        ),
    ];
    let seq_id = seq.id.clone();
    let out = d.join("out 출력.mp4");
    let (tx, rx) = mpsc::channel(4096);
    drop(rx);
    let p = Preset {
        width: 1280,
        height: 720,
        ..*preset("preview").unwrap()
    };
    render_timeline(TimelineRenderReq {
        project_dir: d.clone(),
        state: Arc::new(State::new(project, vec![seq])),
        seq_id,
        preset: p,
        out_file: out.clone(),
        chunk_sec: Some(LEN as f64 / 30.0),
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();

    // What 8 bits of 4:2:0 cost: 2. Windows' own encoder gives a flat colour back one level of chroma nearer to grey, at
    // any bit rate (libopenh264 does not): one more.
    let mf = ovs_media::detect_encoders().await.unwrap().h264 == "h264_mf";
    let most = if mf { 3 } else { 2 };
    let stored = stored(&out);
    assert_eq!(stored.len(), what.len() * LEN as usize);
    let mut wrong = vec![];
    for (i, w) in what.iter().enumerate() {
        // Its first and last frames: the two sides of each border.
        for n in [i * LEN as usize, (i + 1) * LEN as usize - 1] {
            let (yuv, rgb) = (stored[n], shown(stored[n]));
            let off = (0..3)
                .map(|c| (rgb[c] - i32::from(COLOUR[c])).abs())
                .max()
                .unwrap();
            // More is arithmetic: a clip, a still and a scene would not match.
            if off > most {
                wrong.push(format!("{w} (frame {n}): shown {rgb:?}, stored {yuv:?}"));
            }
        }
    }
    let (file, frames) = (tags(&out), frame_tags(&out));
    assert!(
        wrong.is_empty(),
        "not {COLOUR:?}:\n{}\ntags {file:?}, by frame {frames:?}",
        wrong.join("\n")
    );
    assert_eq!(file, ["tv", "bt709", "bt709", "bt709"]);
    assert_eq!(frames.len(), 1, "{frames:?}");
}

/// HLG and PQ recordings come out as natural BT.709, played forwards and backwards, and an HDR one that does not say so
/// comes out as it is, all in one file.
#[tokio::test(flavor = "multi_thread")]
async fn hdr_clips_come_out_as_natural_bt709() {
    let tmp = TempDir::new();
    let d = &tmp.0;
    let (mut project, mut seq) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            width: Some(160),
            height: Some(90),
        },
    );
    let mut items = vec![];
    for (i, (id, transfer, speed)) in [
        ("hlg", "arib-std-b67", 1.0),
        ("pq", "smpte2084", 1.0),
        ("hlgback", "arib-std-b67", -1.0),
        ("pqback", "smpte2084", -1.0),
    ]
    .into_iter()
    .enumerate()
    {
        let file = hdr_patches::recording(d, id, transfer, true).await;
        let mut a = asset(id, file.to_str().unwrap(), AssetKind::Video);
        (a.width, a.height, a.duration_frames) = (Some(160.0), Some(90.0), 15);
        project.assets.insert(id.into(), a);
        let mut c = serde_json::json!({
            "type": "clip", "id": id, "start": i * 15, "version": 1, "asset": id, "in": 0, "out": 15,
            "volumeDb": 0, "transform": serde_json::to_value(DEFAULT_TRANSFORM).unwrap(),
        });
        if speed < 0.0 {
            (c["speed"], c["speedFrom"]) = (speed.into(), 15.into());
        }
        items.push(Item::Clip(serde_json::from_value(c).unwrap()));
    }
    seq.tracks = vec![track("v1", items)];
    let seq_id = seq.id.clone();
    let out = d.join("out.mp4");
    let (tx, rx) = mpsc::channel(4096);
    drop(rx);
    render_timeline(TimelineRenderReq {
        project_dir: d.clone(),
        state: Arc::new(State::new(project, vec![seq])),
        seq_id,
        preset: Preset {
            width: 160,
            height: 90,
            ..*preset("preview").unwrap()
        },
        out_file: out.clone(),
        chunk_sec: Some(1.0),
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();
    assert_eq!(tags(&out), ["tv", "bt709", "bt709", "bt709"]);
    for (i, what) in ["HLG", "PQ", "HLG backwards", "PQ backwards"]
        .iter()
        .enumerate()
    {
        let raw = d.join("frame.rgb");
        let n = i * 15 + 7;
        let vf = format!("select=eq(n\\,{n}),{},format=rgb24", ovs_media::READ_AS_709);
        ffmpeg(
            &[
                "-i",
                out.to_str().unwrap(),
                "-vf",
                &vf,
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
            ],
            &raw,
        )
        .await;
        hdr_patches::right(what, &std::fs::read(&raw).unwrap(), 6);
    }
}
