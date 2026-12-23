//! Following an area, on made clips where a patterned card moves by known amounts over a patterned wall. Needs ffmpeg
//! (OVS_FFMPEG or PATH); without it the tests print a skip reason and return.
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use ovs_media::track::{FollowReq, Followed, follow_area};
use ovs_media::{CancellationToken, MediaError, RunOpts, ffmpeg_path, run};

const W: usize = 320;
const H: usize = 180;

/// A smooth pattern of its own for each `seed`, about 40 to 215.
fn pattern(seed: u32, x: f64, y: f64) -> f64 {
    let at = |i: i64, j: i64| {
        let mut h =
            seed ^ (i as u32).wrapping_mul(0x9e37_79b1) ^ (j as u32).wrapping_mul(0x85eb_ca77);
        h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
        h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
        f64::from((h ^ (h >> 15)) & 0xff) / 255.0
    };
    let (x, y) = (x / 6.0, y / 6.0);
    let (i, j) = (x.floor(), y.floor());
    let ease = |t: f64| t * t * (3.0 - 2.0 * t);
    let (a, b) = (ease(x - i), ease(y - j));
    let (i, j) = (i as i64, j as i64);
    let top = at(i, j) * (1.0 - a) + at(i + 1, j) * a;
    let low = at(i, j + 1) * (1.0 - a) + at(i + 1, j + 1) * a;
    40.0 + 175.0 * (top * (1.0 - b) + low * b)
}

/// Where the card's middle is on frame `n`, and how large it is.
fn card(n: i64) -> (f64, f64, f64) {
    let t = n as f64;
    (
        80.0 + 3.2 * t,
        90.0 + 12.0 * (t / 6.0).sin(),
        1.0 + 0.012 * t,
    )
}

/// `frames` frames of the card (52 by 44 at size 1) over the wall; on `hidden` ones a plain board stands before it.
async fn clip(dir: &Path, frames: i64, hidden: impl Fn(i64) -> bool) -> PathBuf {
    let mut raw = Vec::with_capacity(W * H * frames as usize);
    for n in 0..frames {
        let (cx, cy, size) = card(n);
        for y in 0..H {
            for x in 0..W {
                let (u, v) = ((x as f64 - cx) / size, (y as f64 - cy) / size);
                let on = u.abs() < 26.0 && v.abs() < 22.0;
                raw.push(match (on, hidden(n)) {
                    (true, true) => 128,
                    (true, false) => pattern(7, u + 100.0, v + 100.0) as u8,
                    _ => pattern(3, x as f64, y as f64) as u8,
                });
            }
        }
    }
    let file = dir.join("장면.gray");
    std::fs::write(&file, raw).unwrap();
    let out = dir.join("움직이는 카드.mkv");
    let mut a: Vec<OsString> = ["-y", "-hide_banner", "-v", "error", "-f", "rawvideo"]
        .map(OsString::from)
        .into();
    a.extend(["-pix_fmt", "gray", "-s", "320x180", "-r", "30", "-i"].map(OsString::from));
    a.push(file.into_os_string());
    // With a sound: ffmpeg writes a file's frames another way when it has more than a picture.
    a.extend(
        [
            "-f",
            "lavfi",
            "-i",
            "sine=f=440:r=48000:d=0.5",
            "-c:a",
            "pcm_s16le",
        ]
        .map(OsString::from),
    );
    a.extend(["-c:v", "ffv1", "-pix_fmt", "gray"].map(OsString::from));
    a.push(out.clone().into_os_string());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .expect("make the clip");
    out
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("ovs-follow-{}-{name}", std::process::id()))
        .join("테스트 폴더");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The card's box on frame `n`, 0..1 of the picture, a little inside its edges.
fn area(n: i64) -> [f64; 4] {
    let (x, y, s) = card(n);
    let (w, h) = (W as f64, H as f64);
    [
        (x - 22.0 * s) / w,
        (y - 18.0 * s) / h,
        (x + 22.0 * s) / w,
        (y + 18.0 * s) / h,
    ]
}

async fn follow(src: &Path, area: [f64; 4], at: i64, range: (i64, i64)) -> Option<Followed> {
    follow_area(FollowReq {
        src,
        area,
        at,
        range,
        fps: 30.0,
        cancel: &CancellationToken::new(),
        progress: None,
    })
    .await
    .unwrap()
}

/// How far the followed middle of the card is from its true place on frame `n`, in pixels.
fn off(f: &Followed, n: i64) -> f64 {
    let share = |x: f64, y: f64| {
        (
            (x + 0.5) / W as f64 - 0.5,
            (y + 0.5 - H as f64 / 2.0) / W as f64,
        )
    };
    let (ax, ay, _) = card(f.at);
    let (bx, by, _) = card(n);
    let p = f.step(n).unwrap().motion.apply(share(ax, ay));
    let q = share(bx, by);
    (p.0 - q.0).hypot(p.1 - q.1) * W as f64
}

#[tokio::test]
async fn an_area_is_followed_both_ways_as_it_moves_and_grows() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("both");
    // Something passes before it for five frames.
    let src = clip(&dir, 44, |n| (28..33).contains(&n)).await;
    let f = follow(&src, area(16), 16, (0, 44))
        .await
        .expect("something to follow");
    assert_eq!((f.first, f.end(), f.lost), (0, 44, (None, None)));
    for n in 0..44 {
        let near = if (28..33).contains(&n) { 2.0 } else { 0.4 };
        assert!(off(&f, n) < near, "frame {n}: {:.2} px off", off(&f, n));
    }
    let grown = f.step(43).unwrap().motion.size / (card(43).2 / card(16).2);
    assert!((grown - 1.0).abs() < 0.02, "{grown}");
    assert_eq!(f.step(30).unwrap().sure, 0.0, "hidden there");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A file's sound often goes on for a frame or two after its pictures, and a clip is as long as its file.
#[tokio::test]
async fn after_the_last_picture_it_stands_still_and_is_not_lost() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("held");
    // 12 pictures, and a sound of 15 frames.
    let src = clip(&dir, 12, |_| false).await;
    let f = follow(&src, area(4), 4, (0, 15))
        .await
        .expect("something to follow");
    assert_eq!((f.first, f.end(), f.lost), (0, 15, (None, None)));
    assert!(off(&f, 11) < 0.4);
    assert_eq!(f.step(14), f.step(11));
    // Pointed at there.
    let f = follow(&src, area(11), 14, (0, 15))
        .await
        .expect("something to follow");
    assert_eq!((f.at, f.first, f.end(), f.lost), (11, 0, 15, (None, None)));
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[tokio::test]
async fn it_stops_where_the_thing_is_lost_and_keeps_what_it_had() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("lost");
    let src = clip(&dir, 40, |n| n >= 20).await;
    let f = follow(&src, area(6), 6, (2, 40))
        .await
        .expect("something to follow");
    assert_eq!((f.first, f.end(), f.lost), (2, 20, (None, Some(20))));
    assert!(off(&f, 19) < 0.4);

    // Cancelled: an error.
    let stop = CancellationToken::new();
    stop.cancel();
    let r = follow_area(FollowReq {
        src: &src,
        area: area(6),
        at: 6,
        range: (2, 40),
        fps: 30.0,
        cancel: &stop,
        progress: None,
    })
    .await;
    assert!(matches!(r, Err(MediaError::Cancelled)), "{r:?}");
    // The plain board has nothing to hold on to.
    let (x, y, _) = card(30);
    let (w, h) = (W as f64, H as f64);
    let plain = [
        (x - 12.0) / w,
        (y - 10.0) / h,
        (x + 12.0) / w,
        (y + 10.0) / h,
    ];
    assert_eq!(follow(&src, plain, 30, (30, 36)).await, None);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}
