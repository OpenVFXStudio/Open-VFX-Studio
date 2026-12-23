//! A recording of a screen that stands still has a second or more between two pictures: what is shown there is the last one,
//! also when a clip or a chunk of the render starts in between. Needs ffmpeg (OVS_FFMPEG or PATH).
use ovs_project::{Item, Keyed};

use crate::render_timeline::{
    TempDir, clip, ffmpeg_make, prerequisites, render, sound_asset, sound_built,
};

/// Pictures at 0, 0.5 and 2.5 s and then 30 a second until 4 s: dark ones, bright from 2.5 s.
async fn sparse(to: &std::path::Path) {
    let vf =
        "drawbox=enable='gte(t,2.49)':color=0xE0E0E0:t=fill,select='eq(n,0)+eq(n,15)+gte(n,75)'";
    let input = "color=0x404040:s=64x36:r=30:d=4";
    let args = [
        "-f",
        "lavfi",
        "-i",
        input,
        "-vf",
        vf,
        "-fps_mode",
        "vfr",
        "-c:v",
        "mpeg4",
        "-g",
        "15",
    ];
    ffmpeg_make(&args, to).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_stands_still_is_shown_until_the_next_picture() {
    prerequisites().await;
    // Ours are .mkv, whose header does not say that the pictures come unevenly.
    for name in ["화면 screen.mkv", "screen.mp4"] {
        let tmp = TempDir::new();
        let src = tmp.0.join(name);
        sparse(&src).await;
        let mut a = sound_asset("v", &src.to_string_lossy().replace('\\', "/"), 4);
        a.kind = ovs_project::AssetKind::Video;
        a.has_audio = false;
        (a.width, a.height, a.src_fps) = (Some(64.0), Some(36.0), Some(30.0));
        let mut b = sound_built(tmp, vec![a], vec![]);
        // Source frames 45 to 105, the picture of 2.5 s being number 75; whole, twice as fast, and backwards.
        let part = |id: &str, start: i64, speed: f64| {
            let Item::Clip(mut c) = clip(id, start, "v", 105) else {
                unreachable!()
            };
            c.r#in = 45;
            if speed != 1.0 {
                c.speed = Some(Keyed::Num(speed));
                c.speed_from = Some(if speed < 0.0 { 105 } else { 45 });
                c.duration = Some((60.0 / speed.abs()) as i64);
            }
            Item::Clip(c)
        };
        b.seq_mut().tracks[0].items = vec![
            part("plain", 0, 1.0),
            part("fast", 60, 2.0),
            part("back", 90, -1.0),
        ];
        let out = b.project_dir.join("결과 out.mp4");
        render(&b, &out, 0.5).await.unwrap();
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
        let bright: Vec<usize> = (0..r.stdout.len()).filter(|&i| r.stdout[i] > 140).collect();
        let want: Vec<usize> = (30..60).chain(75..90).chain(90..120).collect();
        assert_eq!(r.stdout.len(), 150, "{name}");
        assert_eq!(bright, want, "{name}: {:?}", r.stdout);
    }
}
