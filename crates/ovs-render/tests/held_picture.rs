//! A clip is as long as its file, and a file's sound may go on after its last picture: that picture stands still there, in
//! the render as in a player, never black. Needs ffmpeg (OVS_FFMPEG or PATH).
use ovs_project::{ClipItem, Item, Keyed};

use crate::render_timeline::{
    Built, TempDir, clip, ffmpeg_make, prerequisites, render, sound_asset, sound_built,
};

/// `pictures` pictures at 30 a second, dark but for the last three, and `sound` seconds of a tone.
async fn file(to: &std::path::Path, pictures: usize, sound: &str) {
    let before = (pictures - 3) as f64 / 30.0;
    let graph = format!(
        "color=0x404040:s=64x36:r=30:d={before},format=yuv420p[a];color=0xE0E0E0:s=64x36:r=30:d=0.1,format=yuv420p[b];[a][b]concat[v]"
    );
    let tone = format!("sine=f=440:r=48000:d={sound}");
    let args = [
        "-f",
        "lavfi",
        "-i",
        &tone,
        "-filter_complex",
        &graph,
        "-map",
        "[v]",
        "-map",
        "0:a",
        "-c:v",
        "mpeg4",
        "-g",
        "15",
        "-c:a",
        "aac",
    ];
    ffmpeg_make(&args, to).await;
}

fn built(tmp: TempDir, file: &std::path::Path, secs: i64, clips: Vec<Item>) -> Built {
    let mut a = sound_asset("v", &file.to_string_lossy().replace('\\', "/"), secs);
    a.kind = ovs_project::AssetKind::Video;
    a.has_audio = true;
    (a.width, a.height, a.src_fps) = (Some(64.0), Some(36.0), Some(30.0));
    let mut b = sound_built(tmp, vec![a], vec![]);
    b.seq_mut().tracks[0].items = clips;
    b
}

/// How bright every frame of the render is, 0 to 255.
async fn frames(b: &Built, chunk_sec: f64) -> Vec<u8> {
    let out = b.project_dir.join("결과 out.mp4");
    render(b, &out, chunk_sec).await.unwrap();
    let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&out)
        .args([
            "-vf",
            "scale=1:1:flags=area,format=gray",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    r.stdout
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clip_that_is_a_little_longer_than_its_pictures_ends_with_the_last_one() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = tmp.0.join("영상 1.mp4");
    file(&src, 60, "2.06").await;
    // As the import has it: 2.06 s are 62 frames.
    let b = built(
        tmp,
        &src,
        3,
        vec![clip("a", 0, "v", 62), clip("b", 62, "v", 62)],
    );
    let f = frames(&b, 60.0).await;
    assert_eq!(f.len(), 124);
    let bright: Vec<usize> = (0..f.len()).filter(|&i| f[i] > 180).collect();
    let want: Vec<usize> = (57..62).chain(119..124).collect();
    assert_eq!(bright, want, "{f:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_picture_stands_still_while_the_sound_goes_on() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = tmp.0.join("영상 2.mp4");
    file(&src, 60, "4").await;
    let part = |id: &str, start: i64, (from, to): (i64, i64), speed: f64| {
        let Item::Clip(mut c) = clip(id, start, "v", to) else {
            unreachable!()
        };
        c.r#in = from;
        if speed != 1.0 {
            c.speed = Some(Keyed::Num(speed));
            c.speed_from = Some(if speed < 0.0 { to } else { from });
            c.duration = Some(((to - from) as f64 / speed.abs()) as i64);
        }
        c
    };
    let clips: Vec<ClipItem> = vec![
        // Chunks of half a second: the later ones start long after the last picture.
        part("over", 0, (50, 110), 1.0),
        part("after", 60, (90, 110), 1.0),
        part("fast", 80, (50, 110), 2.0),
        part("back", 110, (50, 110), -1.0),
        part("back after", 170, (90, 110), -1.0),
    ];
    let b = built(tmp, &src, 4, clips.into_iter().map(Item::Clip).collect());
    let f = frames(&b, 0.5).await;
    assert_eq!(f.len(), 190);
    // Dark up to source frame 57, bright from it.
    let dark: Vec<usize> = (0..f.len()).filter(|&i| f[i] < 180).collect();
    let want: Vec<usize> = (0..7).chain(80..84).chain(163..170).collect();
    assert_eq!(dark, want, "{f:?}");
    assert!(f.iter().all(|&v| v > 40), "black: {f:?}");
}
