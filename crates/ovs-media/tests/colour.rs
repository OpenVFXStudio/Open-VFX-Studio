//! What the preview plays is BT.709 with every tag set, whatever the source was: Chrome takes a picture that does not say
//! so whole for BT.601 when it is small, and then shows its colours through BT.601's primaries, which the render does not
//! (up to 50 levels apart on a strong colour).
use ovs_media::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[path = "common/png.rs"]
mod png;

const COLOUR: [u8; 3] = [208, 40, 40];
const HD: &str = "1280x720";
const SD: &str = "640x360";

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("ovs-media-colour {}", std::process::id()))
        .join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn ff(args: &[&str], out: &Path) {
    let mut a: Vec<OsString> = ["-y", "-v", "error"].map(OsString::from).into();
    a.extend(args.iter().map(OsString::from));
    a.push(out.as_os_str().to_owned());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .unwrap();
}

/// A second of [`COLOUR`] at `size` in `matrix`'s values; `tag` is what the file says of them.
async fn source(dir: &Path, size: &str, matrix: &str, tag: &str) -> PathBuf {
    let alpha = tag == "alpha";
    let (fmt, tag) = match tag {
        "alpha" => ("yuva420p", "unknown"),
        "full" => ("yuvj420p", "bt709"),
        t => ("yuv420p", t),
    };
    let range = if fmt == "yuvj420p" { "pc" } else { "tv" };
    let said = if tag == "unknown" { "unknown" } else { range };
    let out = dir.join(if alpha { "원본.webm" } else { "원본.mp4" });
    let graph = format!(
        "color=c=0xd02828:s={size}:r=30,format=rgb24,scale=out_color_matrix={matrix}:out_range={range},format={fmt},\
         setparams=range={said}:colorspace={tag}:color_primaries={tag}:color_trc={tag}"
    );
    let codec: &[&str] = if alpha {
        &[
            "-c:v",
            "libvpx-vp9",
            "-crf",
            "15",
            "-b:v",
            "0",
            "-auto-alt-ref",
            "0",
            "-cpu-used",
            "8",
            "-deadline",
            "realtime",
        ]
    } else {
        &["-c:v", "mpeg4", "-q:v", "2"]
    };
    let mut args = vec!["-f", "lavfi", "-i", graph.as_str(), "-frames:v", "30"];
    args.extend(codec);
    ff(&args, &out).await;
    out
}

/// What the file says of its colours: range, matrix, transfer, primaries.
async fn said(file: &Path) -> String {
    let mut a: Vec<OsString> = [
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=color_range,color_space,color_transfer,color_primaries",
        "-of",
        "csv=p=0",
    ]
    .map(OsString::from)
    .into();
    a.push(file.as_os_str().to_owned());
    let o = run(&ffprobe_path().unwrap(), &a, RunOpts::default())
        .await
        .unwrap();
    o.stdout.trim().to_string()
}

/// The middle pixel, read as BT.709.
async fn pixel(file: &Path) -> [u8; 3] {
    let raw = file.with_extension("rgb");
    let mut a: Vec<OsString> = ["-y", "-v", "error"].map(OsString::from).into();
    a.extend(alpha_decoder_args(file));
    a.extend(["-i".into(), file.as_os_str().to_owned()]);
    a.extend(
        [
            "-vf",
            &format!(
                "{}:in_range=tv,format=rgb24,crop=1:1",
                ovs_media::READ_AS_709
            ),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
        ]
        .map(OsString::from),
    );
    a.push(raw.clone().into());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .unwrap();
    let b = std::fs::read(raw).unwrap();
    [b[0], b[1], b[2]]
}

async fn plays_right(what: &str, file: &Path) {
    assert_eq!(said(file).await, "tv,bt709,bt709,bt709", "{what}");
    let got = pixel(file).await;
    let off = (0..3).map(|i| got[i].abs_diff(COLOUR[i])).max().unwrap();
    assert!(off <= 3, "{what}: {got:?} for {COLOUR:?}");
}

/// Every kind of source: its size, the matrix its values are in, what it says.
const SOURCES: [(&str, &str, &str, &str); 7] = [
    ("SD without a tag", SD, "bt601", "unknown"),
    ("SD tagged BT.601", SD, "bt601", "smpte170m"),
    ("HD without a tag", HD, "bt709", "unknown"),
    ("HD tagged BT.709", HD, "bt709", "bt709"),
    ("HD tagged BT.601", HD, "bt601", "smpte170m"),
    ("HD BT.709, full range", HD, "bt709", "full"),
    ("transparent", SD, "bt601", "alpha"),
];

#[tokio::test]
async fn a_proxy_plays_in_the_sources_colours_whatever_the_source_says() {
    for (i, (what, size, matrix, tag)) in SOURCES.into_iter().enumerate() {
        let d = dir(&format!("proxy {i}"));
        let src = source(&d, size, matrix, tag).await;
        let dest = d.join(if tag == "alpha" { "p.webm" } else { "p.mp4" });
        let mut o = ProxyOpts::new(30.0);
        o.height = Some(360);
        o.encoder = Some(crate::system_encoder::SYSTEM_H264.into());
        make_proxy(&src, &dest, o).await.unwrap();
        plays_right(what, &dest).await;
        assert!(probe(&dest).await.unwrap().says_709, "{what}");
    }
}

#[tokio::test]
async fn a_reversed_preview_plays_in_the_sources_colours() {
    for (i, (what, size, matrix, tag)) in SOURCES.into_iter().enumerate() {
        if tag == "alpha" {
            continue; // has no reversed preview
        }
        let d = dir(&format!("reversed {i}"));
        let src = source(&d, size, matrix, tag).await;
        let dest = d.join("r.mp4");
        let mut o = ReverseOpts::new(30.0);
        o.height = Some(360);
        o.encoder = Some(crate::system_encoder::SYSTEM_H264.into());
        o.to_play = true;
        reverse_range(&src, 0, 30, &dest, o).await.unwrap();
        plays_right(what, &dest).await;
    }
}

/// Frames a model made (RGB) go to a file that says what it holds.
#[tokio::test]
async fn frames_become_a_file_that_plays_in_their_colours() {
    let d = dir("frames");
    ff(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=0xd02828:s=1280x720:r=30,format=rgb24",
            "-frames:v",
            "10",
        ],
        &d.join("%05d.png"),
    )
    .await;
    for (codec, name, fmt) in [
        (crate::system_encoder::SYSTEM_H264, "h.mp4", "yuv420p"),
        ("mpeg4", "m.mp4", "yuv420p"),
        ("libvpx-vp9", "v.webm", "yuva420p"),
    ] {
        let mut a: Vec<OsString> = ["-y", "-v", "error", "-framerate", "30", "-i"]
            .map(OsString::from)
            .into();
        a.push(frame_pattern(&d, "%05d.png"));
        a.extend(
            ["-c:v", codec, "-b:v", "8M", "-auto-alt-ref", "0"]
                .map(OsString::from)
                .into_iter()
                .take(if codec == "libvpx-vp9" { 6 } else { 4 }),
        );
        a.extend(rgb_to_709(codec, fmt).into_iter().map(OsString::from));
        let out = d.join(name);
        a.push(out.clone().into());
        run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
            .await
            .unwrap();
        plays_right(codec, &out).await;
    }
}

/// A picture made of a video says nothing of its colours: "BT.709's curve", which ffmpeg writes by itself, makes a browser
/// show it up to 13 levels darker than the video.
#[tokio::test]
async fn a_picture_of_a_video_says_nothing_of_its_colours() {
    for (name, size, matrix, tag) in [
        ("그림 709", HD, "bt709", "bt709"),
        ("그림 601", SD, "bt601", "smpte170m"),
        ("그림 말없음", HD, "bt709", "unknown"),
    ] {
        let d = dir(name);
        let src = source(&d, size, matrix, tag).await;
        let read = probe(&src).await.unwrap().colours().read_picture().unwrap();
        let out = d.join("한 장.png");
        let from = src.to_string_lossy();
        ff(&["-i", &from, "-vf", &read, "-frames:v", "1"], &out).await;
        assert_eq!(
            png::colour_words(&std::fs::read(&out).unwrap()),
            [""; 0],
            "{name}"
        );
        let raw = d.join("raw.rgb");
        let png = out.to_string_lossy();
        ff(
            &[
                "-i", &png, "-vf", "crop=1:1", "-pix_fmt", "rgb24", "-f", "rawvideo",
            ],
            &raw,
        )
        .await;
        for (got, want) in std::fs::read(&raw).unwrap().iter().zip(COLOUR) {
            assert!(got.abs_diff(want) <= 2, "{name}: {got} for {want}");
        }
    }
}
