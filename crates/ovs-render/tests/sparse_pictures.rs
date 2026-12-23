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

/// Slides: dark for a second, then grey and still for twenty (frames 30 to 630), then bright, 30 pictures a second.
async fn slides(to: &std::path::Path) {
    let vf = "drawbox=enable='between(t,0.99,20.99)':color=0x787878:t=fill,drawbox=enable='gte(t,20.99)':color=0xE0E0E0:t=fill,select='lte(n,30)+gte(n,630)'";
    let input = "color=0x202020:s=64x36:r=30:d=23";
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

/// How bright each frame of `file` is: `d`ark, `g`rey or `b`right, as `<count><letter>` for each run.
fn runs(file: &std::path::Path) -> String {
    let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args([
            "-vf",
            "scale=1:1:flags=area,format=gray",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    let mut out: Vec<(char, usize)> = vec![];
    for v in r.stdout {
        let c = match v {
            0..=75 => 'd',
            76..=170 => 'g',
            _ => 'b',
        };
        match out.last_mut() {
            Some((l, n)) if *l == c => *n += 1,
            _ => out.push((c, 1)),
        }
    }
    out.iter().map(|(c, n)| format!("{n}{c}")).collect()
}

/// Cuts in the middle of a slide that stands for twenty seconds.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_inside_a_long_still_stretch_shows_what_stands_there() {
    prerequisites().await;
    for name in ["슬라이드 slides.mkv", "slides.mp4"] {
        let tmp = TempDir::new();
        let (src, back, fwd) = (
            tmp.0.join(name),
            tmp.0.join("back.mkv"),
            tmp.0.join("proxy.mp4"),
        );
        slides(&src).await;
        // The preview of the reversed clip, and of the file.
        let mut o = ovs_media::ReverseOpts::new(30.0);
        o.height = Some(18);
        ovs_media::reverse_range(&src, 330, 330, &back, o)
            .await
            .unwrap();
        let mut got = vec![runs(&back)];
        let mut o = ovs_media::ProxyOpts::new(30.0);
        o.height = Some(36);
        ovs_media::make_proxy(&src, &fwd, o).await.unwrap();
        got.push(runs(&fwd));

        let mut a = sound_asset("v", &src.to_string_lossy().replace('\\', "/"), 23);
        a.kind = ovs_project::AssetKind::Video;
        a.has_audio = false;
        (a.width, a.height, a.src_fps) = (Some(64.0), Some(36.0), Some(30.0));
        let mut b = sound_built(tmp, vec![a], vec![]);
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
            Item::Clip(c)
        };
        // First all of it inside the stretch, then over its end.
        let (inside, over) = ((330, 390), (600, 660));
        b.seq_mut().tracks[0].items = vec![
            part("plain", 0, inside, 1.0),
            part("plain-over", 60, over, 1.0),
            part("fast", 120, inside, 2.0),
            part("fast-over", 150, over, 2.0),
            part("back", 180, inside, -1.0),
            part("back-over", 240, over, -1.0),
        ];
        let out = b.project_dir.join("결과 out.mp4");
        render(&b, &out, 0.5).await.unwrap();
        got.push(runs(&out));
        let want = ["30b300g", "30d600g60b", "90g30b45g15b60g30b30g"];
        assert_eq!(
            got, want,
            "{name}: reversed for the preview, its preview copy, the render"
        );
    }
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
