//! A phone's HDR recording (HLG or PQ in BT.2020) comes out as natural BT.709: paper near white, skin as skin, highlights
//! rolled off, greys grey, whatever OVS makes of it. Expected values: `common/hdr_patches.rs`.
#[path = "common/hdr_patches.rs"]
mod patches;

use ovs_media::*;
use patches::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const KINDS: [(&str, &str); 2] = [("hlg", "arib-std-b67"), ("pq", "smpte2084")];

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("ovs-media-hdr {}", std::process::id()))
        .join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The first picture of a file at 160x90, read through `filter`.
async fn rgb(file: &Path, filter: &str) -> Vec<u8> {
    let raw = file.with_extension("rgb");
    let mut a: Vec<OsString> = ["-y", "-v", "error", "-i"].map(OsString::from).into();
    a.push(file.as_os_str().to_owned());
    let vf = format!("{filter},format=rgb24,crop=160:90:0:0");
    a.extend(["-vf", &vf, "-frames:v", "1", "-f", "rawvideo"].map(OsString::from));
    a.push(raw.clone().into());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .unwrap();
    std::fs::read(raw).unwrap()
}

#[tokio::test]
async fn what_the_preview_plays_of_an_hdr_clip_is_natural_bt709() {
    for (name, transfer) in KINDS {
        let d = dir(name);
        let src = recording(&d, "원본", transfer, true).await;

        let read = probe(&src).await.unwrap().colours().read(None).unwrap();
        // The recording's own ten bits move the dark channels of a strong colour by up to 3 levels.
        right(&format!("{name}, read"), &rgb(&src, &read).await, 4);

        // Made smaller or larger on the way, as the masked preview does.
        let read = probe(&src).await.unwrap().colours();
        let read = read.read(Some("w=-2:h=180")).unwrap();
        let half = format!("{read},scale=160:90:flags=neighbor");
        right(
            &format!("{name}, read at a size"),
            &rgb(&src, &half).await,
            4,
        );

        let proxy = d.join("p.mp4");
        let mut o = ProxyOpts::new(30.0);
        o.height = Some(90);
        o.encoder = Some(crate::system_encoder::SYSTEM_H264.into());
        make_proxy(&src, &proxy, o).await.unwrap();
        assert!(probe(&proxy).await.unwrap().says_709, "{name}");
        right(
            &format!("{name}, proxy"),
            &rgb(&proxy, READ_AS_709).await,
            5,
        );

        // The preview's reversed file and the render's own (which its graph reads as BT.709).
        for (what, to_play, encoder) in [
            ("played", true, crate::system_encoder::SYSTEM_H264),
            ("own", false, "utvideo"),
        ] {
            let back = d.join(format!("{what}.mkv"));
            let mut o = ReverseOpts::new(30.0);
            o.encoder = Some(encoder.into());
            o.to_play = to_play;
            reverse_range(&src, 0, 15, &back, o).await.unwrap();
            right(
                &format!("{name}, reversed, {what}"),
                &rgb(&back, READ_AS_709).await,
                5,
            );
        }

        let thumbs = d.join("t.jpg");
        let o = ThumbOpts {
            every_sec: Some(0.5),
            width: Some(160),
        };
        make_thumbs(&src, &thumbs, o).await.unwrap();
        right(&format!("{name}, thumbnail"), &rgb(&thumbs, READ).await, 8);
    }
}

/// Without a tag there is no telling, and nothing changes.
#[tokio::test]
async fn an_hdr_clip_that_does_not_say_so_stays_as_it_is() {
    let src = recording(&dir("untagged"), "원본", "arib-std-b67", false).await;
    let p = probe(&src).await.unwrap();
    assert_eq!(p.colours(), Colours::Said);
    assert_eq!(p.colours().read(None).unwrap(), READ);
}

/// Along the greys the picture only gets brighter, without a colour of its own; past the brightest it stays white.
#[tokio::test]
async fn greys_stay_grey_and_only_get_brighter() {
    let d = dir("greys");
    for (hdr, name) in [(Hdr::Hlg, "hlg"), (Hdr::Pq, "pq")] {
        let raw = d.join(format!("{name}.gray"));
        let mut a: Vec<OsString> = ["-y", "-v", "error"].map(OsString::from).into();
        // 0..=1023 as a signal over the whole limited range and past it (up to 109 %).
        let graph = "nullsrc=s=1024x2,format=yuv420p10le,geq=lum='X':cb=512:cr=512,\
                     setparams=range=tv:colorspace=bt2020nc";
        let vf = format!("{},format=rgb24", Colours::Hdr(hdr).read(None).unwrap());
        a.extend(
            [
                "-f",
                "lavfi",
                "-i",
                graph,
                "-vf",
                &vf,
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
        let line = std::fs::read(raw).unwrap()[..1024 * 3].to_vec();
        let mut before = 0;
        for (x, p) in line.chunks(3).enumerate() {
            // One apart where a value lies between two levels.
            let apart = p.iter().max().unwrap() - p.iter().min().unwrap();
            assert!(apart <= 1, "{name} at {x}: {p:?}");
            assert!(
                p[0] >= before && p[0] - before <= 3,
                "{name} at {x}: {before} then {}",
                p[0]
            );
            before = p[0];
        }
        assert_eq!((line[64 * 3], line[1023 * 3]), (0, 255), "{name}");
    }
}

/// A cut-out in HDR (ProRes 4444) keeps its transparency.
#[tokio::test]
async fn transparency_stays() {
    let raw = dir("alpha").join("a.rgba");
    let graph = "color=c=gray:s=16x16,format=yuva420p10le,geq=lum='600':cb=512:cr=512:a='if(lt(X,8),0,1023)',\
                 setparams=range=tv:colorspace=bt2020nc";
    let vf = format!("{},format=rgba", Colours::Hdr(Hdr::Hlg).read(None).unwrap());
    let mut a: Vec<OsString> = ["-y", "-v", "error"].map(OsString::from).into();
    a.extend(
        [
            "-f",
            "lavfi",
            "-i",
            graph,
            "-vf",
            &vf,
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
    assert_eq!((b[3], b[15 * 4 + 3]), (0, 255));
}
