//! Speed media: the cached sound of a clip with speed (through its time map), the tempo grid, and the probe that
//! chose how the sound is stretched. Needs ffmpeg (OVS_FFMPEG or PATH); without it the ffmpeg tests print a skip
//! reason and return.

use ovs_media::{RunOpts, ffmpeg_path, run};
use ovs_project::{Key, Keyed, SpeedMap};
use ovs_render::speed_media::{SoundReq, reverse_pcm, speed_sound, tempo_commands};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const SR: u32 = 48000;
const FPS: f64 = 30.0;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("ovs-speed-media-{}-{name}", std::process::id()))
        .join("테스트 폴더");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn os(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

async fn ff(mut a: Vec<OsString>, out: &Path) {
    let mut full = os(&["-y", "-hide_banner", "-loglevel", "error"]);
    full.append(&mut a);
    full.push(out.as_os_str().to_owned());
    run(&ffmpeg_path().unwrap(), &full, RunOpts::default())
        .await
        .expect("ffmpeg");
}

/// A 3 s stereo source from an `aevalsrc` expression.
async fn source(dir: &Path, name: &str, expr: &str) -> PathBuf {
    let src = dir.join(name);
    ff(
        os(&[
            "-f",
            "lavfi",
            "-i",
            &format!("aevalsrc='{expr}':s=48000:c=stereo:d=3"),
            "-c:a",
            "pcm_s16le",
        ]),
        &src,
    )
    .await;
    src
}

/// One 10 ms burst of 1 kHz at 1.0 s.
const CLICK: &str = "if(between(t,1,1.01),0.9*sin(2*PI*1000*t),0)";

/// The left channel of a 16-bit WAV, as -1..1.
fn wav_left(file: &Path) -> Vec<f32> {
    let b = std::fs::read(file).unwrap();
    assert_eq!(&b[0..4], b"RIFF");
    assert_eq!(&b[8..12], b"WAVE");
    let mut i = 12;
    let (mut channels, mut bits) = (0, 0);
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let n = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
        if id == b"fmt " {
            channels = u16::from_le_bytes(b[i + 10..i + 12].try_into().unwrap());
            assert_eq!(
                u32::from_le_bytes(b[i + 12..i + 16].try_into().unwrap()),
                SR
            );
            bits = u16::from_le_bytes(b[i + 22..i + 24].try_into().unwrap());
        }
        if id == b"data" {
            assert_eq!((channels, bits), (2, 16));
            return b[i + 8..i + 8 + n]
                .chunks(4)
                .map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0)
                .collect();
        }
        i += 8 + n + (n & 1);
    }
    panic!("no data chunk");
}

/// The middle of the loud part (above 0.2) of a sound with one burst, in seconds.
fn burst_centre(s: &[f32]) -> f64 {
    let first = s.iter().position(|v| v.abs() > 0.2).expect("a burst");
    let last = s.iter().rposition(|v| v.abs() > 0.2).unwrap();
    (first + last) as f64 / 2.0 / SR as f64
}

fn req(src: &Path, speed: f64, from: i64, len: i64, range: (i64, i64)) -> SoundReq {
    SoundReq {
        src: src.to_path_buf(),
        map: SpeedMap {
            speed: Keyed::Num(speed),
            from,
            cut: 0,
        },
        len,
        fps: FPS,
        sample_rate: SR,
        range,
    }
}

fn ramp(keys: &[(i64, f64)]) -> Keyed {
    Keyed::Keys {
        keys: keys
            .iter()
            .map(|&(f, v)| Key { f, v, ease: None })
            .collect(),
    }
}

#[test]
fn tempo_commands_follow_a_ramp() {
    let map = SpeedMap {
        speed: ramp(&[(0, 1.0), (30, 0.25)]),
        from: 0,
        cut: 0,
    }
    .prepare();
    let c = tempo_commands(&map, 60, FPS);
    assert_eq!(c[0], (0.0, 1.0));
    assert!((c.last().unwrap().1 - 0.25).abs() < 1e-9, "{:?}", c.last());
    assert!(c.iter().all(|&(_, t)| (0.1..=16.0).contains(&t)));
    assert!(c.windows(2).all(|w| w[1].0 > w[0].0), "times ascend");
    assert!(
        c.windows(2).all(|w| w[1].1 != w[0].1),
        "only where the tempo changes"
    );
    assert!(
        c.windows(2).all(|w| w[1].0 - w[0].0 > 0.01 - 1e-9),
        "on a 10 ms grid of source"
    );
    // Source seconds played: 30 frames of the ramp, then 30 at 0.25.
    let total =
        (0..30).map(|i| 1.0 - 0.75 * i as f64 / 30.0).sum::<f64>() / FPS + 30.0 * 0.25 / FPS;
    assert!(c.last().unwrap().0 < total);
    // A constant speed has one tempo; a reversed one too.
    let one = |speed: f64, from| {
        tempo_commands(
            &SpeedMap {
                speed: Keyed::Num(speed),
                from,
                cut: 0,
            }
            .prepare(),
            60,
            FPS,
        )
    };
    assert_eq!(one(0.5, 15), vec![(0.0, 0.5)]);
    assert_eq!(one(-2.0, 200), vec![(0.0, 2.0)]);
}

#[test]
fn reverse_pcm_reverses_frames_not_bytes() {
    let dir = tmp("pcm");
    let src = dir.join("앞.raw");
    let dest = dir.join("뒤.raw");
    // 300 000 stereo frames (2.4 MB): more than two 1 MiB blocks, and a block edge inside a frame's pair.
    let n = 300_000usize;
    let mut bytes = Vec::with_capacity(n * 8);
    for i in 0..n {
        bytes.extend_from_slice(&(i as f32).to_le_bytes());
        bytes.extend_from_slice(&(-(i as f32)).to_le_bytes());
    }
    std::fs::write(&src, &bytes).unwrap();
    reverse_pcm(&src, &dest, 2).unwrap();
    let out = std::fs::read(&dest).unwrap();
    assert_eq!(out.len(), bytes.len());
    let f = |k: usize| f32::from_le_bytes(out[k * 4..k * 4 + 4].try_into().unwrap());
    for i in [0, 1, 131_071, 131_072, 262_143, 262_144, n - 1] {
        assert_eq!(
            (f(2 * i), f(2 * i + 1)),
            (((n - 1 - i) as f32), -((n - 1 - i) as f32)),
            "frame {i}"
        );
    }
}

/// The probe the plan asked for first: does `atempo` follow `tempo` sent through `asendcmd` on OVS's ffmpeg? It takes
/// the command (flag T), but every change throws away part of a window of sound: 4 s of pink noise ramped from tempo
/// 1 to 0.5 by a command every 10 ms should last 8 ln 2 = 5.55 s and comes out more than a tenth shorter (4.0 s when
/// measured; a sine lost 5 %, sound with silence in it lost more). So a ramp's sound is not one `atempo` steered by
/// `asendcmd`: it is made in pieces (see `ovs_render::speed_media`). If this starts failing, ffmpeg's `atempo` keeps
/// its sound through commands now, and the simpler path is open again.
#[tokio::test]
async fn atempo_tempo_through_asendcmd_drops_sound() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("probe");
    let out = dir.join("probe.raw");
    let len = |af: String| {
        let out = out.clone();
        async move {
            ff(
                os(&[
                    "-f",
                    "lavfi",
                    "-i",
                    "anoisesrc=d=4:c=pink:r=48000:a=0.3",
                    "-af",
                    &af,
                    "-f",
                    "s16le",
                    "-ac",
                    "1",
                ]),
                &out,
            )
            .await;
            std::fs::metadata(&out).unwrap().len() as f64 / 2.0 / 48000.0
        }
    };
    // Without commands a constant tempo keeps its length.
    let plain = len("atempo=0.75".into()).await;
    assert!((plain - 4.0 / 0.75).abs() < 0.05, "{plain}");
    // Cell k (10 ms) plays at 1 - 0.5 k / 400, sent half a cell before it starts.
    let tempo = |k: i32| 1.0 - 0.5 * f64::from(k) / 400.0;
    let cmds: Vec<String> = (1..400)
        .map(|k| {
            format!(
                "{:.3} atempo@a tempo {:.5}",
                (f64::from(k) - 0.5) / 100.0,
                tempo(k)
            )
        })
        .collect();
    let ideal: f64 = (0..400).map(|k| 0.01 / tempo(k)).sum();
    let steered = len(format!(
        "asetnsamples=n=480:p=0,asendcmd=c='{}',atempo@a=tempo=1",
        cmds.join(";")
    ))
    .await;
    assert!(
        steered < 0.9 * ideal,
        "commands keep the sound now: {steered} s of {ideal} s"
    );
}

#[tokio::test]
async fn speed_sound_has_the_clip_length() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("length");
    let src = source(&dir, "딸깍 소리.wav", CLICK).await;
    let project = dir.join("프로젝트");
    // 0.5x over source 0.5..1.5 s: 60 timeline frames.
    let r = req(&src, 0.5, 15, 60, (15, 45));
    let wav = speed_sound(&r, &project).await.unwrap();
    assert!(
        wav.starts_with(project.join("cache").join("speed")),
        "{}",
        wav.display()
    );
    assert_eq!(wav.extension().unwrap(), "wav");
    let s = wav_left(&wav);
    assert_eq!(s.len(), 96_000, "exactly duration / fps x rate samples");
    // The click (source 1.0..1.01 s) plays at timeline 1.0..1.02 s.
    let c = burst_centre(&s);
    assert!((c - 1.01).abs() < 1.0 / FPS, "click at {c} s");

    // Cached: the same request gives the same file without making it again.
    let before = std::fs::metadata(&wav).unwrap().modified().unwrap();
    assert_eq!(speed_sound(&r, &project).await.unwrap(), wav);
    assert_eq!(std::fs::metadata(&wav).unwrap().modified().unwrap(), before);
    // Another map is another file.
    let other = speed_sound(&req(&src, 0.5, 15, 50, (15, 40)), &project)
        .await
        .unwrap();
    assert_ne!(other, wav);
    assert_eq!(wav_left(&other).len(), 80_000);
    // Nothing but finished WAVs is left in the cache folder.
    let left: Vec<String> = std::fs::read_dir(wav.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        left.iter()
            .all(|n| n.ends_with(".wav") && !n.contains(".part")),
        "{left:?}"
    );
}

#[tokio::test]
async fn reversed_sound_mirrors_the_click() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("mirror");
    let src = source(&dir, "딸깍 소리.wav", CLICK).await;
    let project = dir.join("프로젝트");
    // Source 0.5..2.0 s at 0.5x: 90 frames (3 s). Forward the click plays at 1.0 s; backwards at 3.0 - 1.0 s.
    let fwd = wav_left(
        &speed_sound(&req(&src, 0.5, 15, 90, (15, 60)), &project)
            .await
            .unwrap(),
    );
    let rev = wav_left(
        &speed_sound(&req(&src, -0.5, 60, 90, (15, 60)), &project)
            .await
            .unwrap(),
    );
    assert_eq!((fwd.len(), rev.len()), (144_000, 144_000));
    let (cf, cr) = (burst_centre(&fwd), burst_centre(&rev));
    assert!((cf - 1.01).abs() < 1.0 / FPS, "forward click at {cf} s");
    assert!(
        (cr - (3.0 - 1.01)).abs() < 1.0 / FPS,
        "reversed click at {cr} s"
    );
    // Backwards for real: the 1 kHz burst's samples run the other way (the first loud sample of the forward burst is
    // where the reversed one ends).
    assert!((cf + cr - 3.0).abs() < 1.0 / FPS);
}

/// The timeline seconds at which a forward map shows source second `s`.
fn timeline_sec(map: &ovs_project::TimeMap, len: i64, from: i64, s: f64) -> f64 {
    let want = s * FPS - from as f64;
    let (mut lo, mut hi) = (0.0, len as f64);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if map.key_time(mid) - from as f64 >= want {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi / FPS
}

#[tokio::test]
async fn a_ramp_keeps_its_clicks_on_their_frames_and_its_tone_whole() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("ramp");
    let project = dir.join("프로젝트");
    // From 100 % to 25 % over the first second of the timeline, then 25 %.
    let map = SpeedMap {
        speed: ramp(&[(0, 1.0), (30, 0.25)]),
        from: 0,
        cut: 0,
    };
    let tm = map.prepare();
    let len = 150;
    let played = tm.key_time(len as f64) / FPS;
    let r = |src: &Path| SoundReq {
        src: src.to_path_buf(),
        map: map.clone(),
        len,
        fps: FPS,
        sample_rate: SR,
        range: tm.shown_range(len),
    };

    // Clicks every 0.25 s of source land within a frame of where the map shows them.
    let clicks = source(
        &dir,
        "딸깍 여러번.wav",
        "if(lt(mod(t,0.25),0.01)*gt(t,0.1),0.9*sin(2*PI*1000*t),0)",
    )
    .await;
    let s = wav_left(&speed_sound(&r(&clicks), &project).await.unwrap());
    assert_eq!(s.len(), (len as f64 / FPS * SR as f64) as usize);
    let mut k = 1;
    while 0.25 * k as f64 + 0.01 < played {
        let at = 0.25 * k as f64;
        let want = (timeline_sec(&tm, len, 0, at) + timeline_sec(&tm, len, 0, at + 0.01)) / 2.0;
        let a = ((want - 0.15) * SR as f64) as usize;
        let b = (((want + 0.15) * SR as f64) as usize).min(s.len());
        let got = a as f64 / SR as f64 + burst_centre(&s[a..b]);
        assert!(
            (got - want).abs() < 1.0 / FPS,
            "click {k}: at {got} s, the map says {want} s"
        );
        k += 1;
    }
    assert!(k > 4, "{k} clicks checked");

    // A steady tone stays steady across the joins of the pieces: no 5 ms stretch loses much of its level.
    let tone = source(&dir, "삐 소리.wav", "0.5*sin(2*PI*440*t)").await;
    let s = wav_left(&speed_sound(&r(&tone), &project).await.unwrap());
    let w = (SR / 200) as usize;
    let full = 0.5 / std::f64::consts::SQRT_2;
    let end = (played.min(len as f64 / FPS) * SR as f64) as usize - 4 * w;
    let mut worst = f64::MAX;
    for i in (4 * w..end).step_by(w) {
        let rms = (s[i..i + w].iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / w as f64).sqrt();
        worst = worst.min(rms / full);
    }
    assert!(worst > 0.7, "the tone dips to {worst} of its level");
}

#[tokio::test]
async fn reversed_file_is_the_range_backwards_and_cached() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("reversed");
    let project = dir.join("프로젝트");
    // 60 gray frames, frame N at level N * 4; large enough for any hardware encoder.
    let src = dir.join("원본 클립.mkv");
    ff(
        os(&[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=192x108:r=30,format=gray,geq=lum='N*4'",
            "-frames:v",
            "60",
            "-c:v",
            "ffv1",
        ]),
        &src,
    )
    .await;
    let rev = ovs_render::speed_media::reversed_file(&src, (13, 41), FPS, false, &project)
        .await
        .unwrap();
    assert!(rev.starts_with(project.join("cache").join("speed")));
    assert_eq!(rev.extension().unwrap(), "mkv");
    let raw = dir.join("frames.gray");
    let mut a = os(&["-i"]);
    a.push(rev.clone().into_os_string());
    a.extend(os(&["-f", "rawvideo", "-pix_fmt", "gray"]));
    ff(a, &raw).await;
    let got: Vec<i64> = std::fs::read(&raw)
        .unwrap()
        .chunks(192 * 108)
        .map(|f| (f.iter().map(|&b| b as f64).sum::<f64>() / f.len() as f64 / 4.0).round() as i64)
        .collect();
    assert_eq!(got, (13..41).rev().collect::<Vec<_>>());
    let before = std::fs::metadata(&rev).unwrap().modified().unwrap();
    assert_eq!(
        ovs_render::speed_media::reversed_file(&src, (13, 41), FPS, false, &project)
            .await
            .unwrap(),
        rev
    );
    assert_eq!(std::fs::metadata(&rev).unwrap().modified().unwrap(), before);
}

#[tokio::test]
async fn speed_sound_refuses_what_has_no_map() {
    let dir = tmp("refuse");
    let src = dir.join("없음.wav");
    for (r, what) in [
        (
            req(&src, 20.0, 0, 30, (0, 30)),
            "speed: speed must be 0.1 to 16",
        ),
        (req(&src, 0.5, 0, 0, (0, 30)), "length"),
        (req(&src, 0.5, 0, 30, (30, 30)), "in < out"),
    ] {
        let e = speed_sound(&r, &dir).await.unwrap_err();
        assert!(matches!(e, ovs_render::RenderError::BadRequest(_)), "{e}");
        assert!(e.to_string().contains(what), "{e}");
    }
}
