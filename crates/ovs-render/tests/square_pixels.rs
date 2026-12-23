//! A video whose pixels are wider or higher than they are long (HDV, DV) is composed in the shape it is shown in. Needs
//! ffmpeg (OVS_FFMPEG or PATH).
use ovs_project::{Item, Keyed};

use crate::render_timeline::{
    TempDir, clip, ffmpeg_make, prerequisites, render, sound_asset, sound_built,
};

/// The columns and rows of the first frame that are not black: from, and how many.
fn lit(px: &[u8], w: usize) -> [(usize, usize); 2] {
    let h = px.len() / w;
    let on = |n: usize, light: &dyn Fn(usize) -> u8| {
        let all: Vec<usize> = (0..n).filter(|&i| light(i) > 100).collect();
        (all.first().copied().unwrap_or(0), all.len())
    };
    [
        on(w, &|x| px[(h / 2) * w + x]),
        on(h, &|y| px[y * w + w / 2]),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_of_oblong_pixels_has_the_shape_it_is_shown_in() {
    prerequisites().await;
    let near =
        |a: (usize, usize), b: (usize, usize)| a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2;
    // Stored size, shape of a pixel, a turn, and where it is in the 320x180 frame.
    let cases = [
        ("240x180", "4/3", "0", [(0, 320), (0, 180)]),
        ("360x240", "8/9", "0", [(40, 240), (0, 180)]),
        ("240x180", "4/3", "90", [(109, 101), (0, 180)]),
        ("320x180", "1/1", "0", [(0, 320), (0, 180)]),
    ];
    for (size, sar, turn, want) in cases {
        for speed in [1.0, 2.0, -1.0] {
            let tmp = TempDir::new();
            let (stored, src) = (tmp.0.join("stored.mp4"), tmp.0.join("영상 dv.mp4"));
            let picture = format!("color=white:s={size}:r=30:d=1,setsar={sar}");
            let coder = ["-c:v", "mpeg4", "-g", "15"];
            ffmpeg_make(
                &[&["-f", "lavfi", "-i", &picture], &coder[..]].concat(),
                &stored,
            )
            .await;
            let from = stored.to_string_lossy().into_owned();
            ffmpeg_make(
                &["-display_rotation", turn, "-i", &from, "-c", "copy"],
                &src,
            )
            .await;
            let mut a = sound_asset("v", &src.to_string_lossy().replace('\\', "/"), 1);
            a.kind = ovs_project::AssetKind::Video;
            a.has_audio = false;
            let (w, h) = size.split_once('x').unwrap();
            (a.width, a.height) = (w.parse().ok(), h.parse().ok());
            a.src_fps = Some(30.0);
            let mut b = sound_built(tmp, vec![a], vec![]);
            let Item::Clip(mut c) = clip("c", 0, "v", 20) else {
                unreachable!()
            };
            if speed != 1.0 {
                c.speed = Some(Keyed::Num(speed));
                c.speed_from = Some(if speed < 0.0 { 20 } else { 0 });
                c.duration = Some((20.0 / f64::abs(speed)) as i64);
            }
            b.seq_mut().tracks[0].items = vec![Item::Clip(c)];
            let out = b.project_dir.join("결과 out.mp4");
            render(&b, &out, 60.0).await.unwrap();
            let made = ovs_media::probe(&out).await.unwrap();
            let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
                .args(["-v", "error", "-i"])
                .arg(&out)
                .args(["-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"])
                .output()
                .unwrap();
            let got = lit(&r.stdout, made.width.unwrap() as usize);
            assert!(
                near(got[0], want[0]) && near(got[1], want[1]),
                "{size} {sar}, turned {turn}, speed {speed}: {got:?}, want {want:?}"
            );
        }
    }
}
