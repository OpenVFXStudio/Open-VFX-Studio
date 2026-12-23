//! Speed sound: the cached sound of a clip with speed (through its time map). Needs ffmpeg (OVS_FFMPEG or
//! PATH); without it the ffmpeg tests print a skip reason and return.

use ovs_media::{RunOpts, ffmpeg_path, run};
use ovs_project::{Key, Keyed, SpeedMap, TimeMap};
use ovs_render::speed_sound::{SoundReq, reverse_pcm, speed_sound, speed_sound_run};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const SR: u32 = 48000;
const FPS: f64 = 30.0;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("ovs-speed-sound-{}-{name}", std::process::id()))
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

/// A stereo source of `secs` seconds from an `aevalsrc` expression.
async fn source(dir: &Path, name: &str, expr: &str, secs: u32) -> PathBuf {
    let src = dir.join(name);
    ff(
        os(&[
            "-f",
            "lavfi",
            "-i",
            &format!("aevalsrc='{expr}':s=48000:c=stereo:d={secs}"),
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

/// Where the energy of a sound's loud part lies, in seconds.
fn energy_centre(s: &[f32]) -> f64 {
    let (mut all, mut at) = (0.0, 0.0);
    for (i, v) in s.iter().enumerate().filter(|(_, v)| v.abs() > 0.1) {
        let e = f64::from(*v).powi(2);
        all += e;
        at += e * i as f64;
    }
    assert!(all > 0.0, "nothing to hear");
    at / all / SR as f64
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
            .map(|&(f, v)| Key {
                f,
                v,
                ease: None,
                ..Default::default()
            })
            .collect(),
    }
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

#[tokio::test]
async fn speed_sound_has_the_clip_length() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("length");
    let src = source(&dir, "딸깍 소리.wav", CLICK, 3).await;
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
    // A hit counts as a use: its time moves up, never back.
    assert!(std::fs::metadata(&wav).unwrap().modified().unwrap() >= before);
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
    // A burst that swells: 20 ms of 1 kHz rising from silence to 0.9 at 1.0..1.02 s, then cut off.
    let src = source(
        &dir,
        "부푸는 소리.wav",
        "if(between(t,1,1.02),45*(t-1)*sin(2*PI*1000*t),0)",
        3,
    )
    .await;
    let project = dir.join("프로젝트");
    // Source 0.5..2.0 s at 0.5x: 90 frames (3 s). Forward the burst plays at 1.0..1.04 s; backwards at 3.0 minus that.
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
    assert!(
        (cf + cr - 3.0).abs() < 1.0 / FPS,
        "mirrored: {cf} s and {cr} s"
    );
    assert!(
        (cr - (3.0 - 1.03)).abs() < 1.0 / FPS,
        "reversed burst at {cr} s"
    );
    // The samples run the other way: forward the burst is loudest at its end (it swells, then stops); reversed it
    // is loudest at its start (it starts at once, then fades).
    let loudest = |s: &[f32]| {
        s.iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap()
            .0 as f64
            / SR as f64
    };
    let (pf, pr) = (loudest(&fwd), loudest(&rev));
    assert!(
        pf > cf + 0.005,
        "forward: loudest at {pf} s, after the middle {cf} s"
    );
    assert!(
        pr < cr - 0.005,
        "reversed: loudest at {pr} s, before the middle {cr} s"
    );
}

/// Where (timeline seconds) the map plays source second `x`: the sound's place at timeline frame t is the key time
/// (forward) or the key time + 1 (reversed: frame f's sound runs from f + 1 down to f).
fn timeline_sec(map: &TimeMap, len: i64, x: f64) -> f64 {
    let at = |t: f64| map.key_time(t) + if map.reverse() { 1.0 } else { 0.0 };
    let (a0, want) = (at(0.0), x * FPS);
    let (mut lo, mut hi) = (0.0, len as f64);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if (at(mid) - a0).abs() >= (want - a0).abs() {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi / FPS
}

/// Clicks every 0.25 s of source land within a frame of where the map plays them, and a steady tone keeps its level
/// all through (no 5 ms stretch loses much of it).
async fn ramp_holds(name: &str, map: SpeedMap, len: i64, secs: u32) {
    let dir = tmp(name);
    let project = dir.join("프로젝트");
    let tm = map.prepare();
    let r = |src: &Path| SoundReq {
        src: src.to_path_buf(),
        map: map.clone(),
        len,
        fps: FPS,
        sample_rate: SR,
        range: tm.shown_range(len),
    };
    let edge = |t: f64| tm.key_time(t) / FPS + if tm.reverse() { 1.0 / FPS } else { 0.0 };
    let (p0, p1) = (edge(0.0), edge(len as f64));
    let (lo, hi) = (p0.min(p1), p0.max(p1));

    // Each kind of sound, every quarter of a second: its length, and what it is. One level of a click over silence says
    // little: the stretch may move it with the last digit of its level.
    let click =
        |level: f64| format!("if(lt(mod(t,0.25),0.01)*gt(t,0.1),{level}*sin(2*PI*1000*t),0)");
    let kinds = [
        ("click", 0.01, click(0.9)),
        ("click a hair softer", 0.01, click(0.8999)),
        ("soft click", 0.01, click(0.5)),
        ("click over noise", 0.01, format!("{}+0.01*(2*random(0)-1)", click(0.9))),
        (
            "syllable",
            0.08,
            "if(lt(mod(t,0.25),0.08)*gt(t,0.1),sin(PI*mod(t,0.25)/0.08)*(0.4*sin(2*PI*140*t)+0.25*sin(2*PI*420*t)+0.2*sin(2*PI*1260*t)),0)".to_string(),
        ),
    ];
    for (n, (kind, long, expr)) in kinds.iter().enumerate() {
        let src = source(&dir, &format!("소리 {n}.wav"), expr, secs).await;
        let s = wav_left(&speed_sound(&r(&src), &project).await.unwrap());
        assert_eq!(s.len(), (len as f64 / FPS * SR as f64) as usize);
        let mut checked = 0;
        for k in 1.. {
            let at = 0.25 * k as f64;
            if at > hi {
                break;
            }
            if at < lo + 0.02 || at + long + 0.02 > hi {
                continue;
            }
            let (t0, t1) = (
                timeline_sec(&tm, len, at),
                timeline_sec(&tm, len, at + long),
            );
            let want = (t0 + t1) / 2.0;
            let half = 0.15f64.max((t1 - t0).abs() * 0.8);
            let a = ((want - half).max(0.0) * SR as f64) as usize;
            let b = (((want + half) * SR as f64) as usize).min(s.len());
            let got = a as f64 / SR as f64 + energy_centre(&s[a..b]);
            assert!(
                (got - want).abs() < 0.02,
                "{name}, {kind}: at source {at} s plays at {got} s, the map says {want} s"
            );
            checked += 1;
        }
        assert!(checked > 4, "{name}, {kind}: {checked} checked");
    }

    let tone = source(&dir, "삐 소리.wav", "0.5*sin(2*PI*440*t)", secs).await;
    let s = wav_left(&speed_sound(&r(&tone), &project).await.unwrap());
    let w = (SR / 200) as usize;
    let full = 0.5 / std::f64::consts::SQRT_2;
    let mut worst = f64::MAX;
    for i in (4 * w..s.len() - 4 * w).step_by(w) {
        let rms = (s[i..i + w].iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / w as f64).sqrt();
        worst = worst.min(rms / full);
    }
    assert!(worst > 0.7, "{name}: the tone dips to {worst} of its level");
}

/// A file whose sound ends before its picture, played backwards from the picture's end: the silence comes first.
#[tokio::test]
async fn a_reversed_clip_waits_out_the_silence_after_its_sound() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("short sound");
    let src = source(&dir, "짧은 소리.wav", CLICK, 2).await;
    for speed in [-1.0, -0.5] {
        // Backwards from source 3.0 s: the click at 1.0 s is two seconds of source away.
        let len = (90.0 / f64::abs(speed)) as i64;
        let r = req(&src, speed, 90, len, (0, 90));
        let s = wav_left(&speed_sound(&r, &dir.join("프로젝트")).await.unwrap());
        let (got, want) = (burst_centre(&s), (3.0 - 1.005) / f64::abs(speed));
        assert!(
            (got - want).abs() < 1.0 / FPS,
            "{speed}: click at {got} s, not {want} s"
        );
    }
}

/// A chord (three tones that share no short period) keeps its level when it is slowed.
#[tokio::test]
async fn a_slowed_chord_does_not_waver() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("chord");
    let src = source(
        &dir,
        "화음.wav",
        "0.2*sin(2*PI*220*t)+0.2*sin(2*PI*277.2*t)+0.2*sin(2*PI*329.6*t)",
        4,
    )
    .await;
    let level =
        |s: &[f32]| (s.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / s.len() as f64).sqrt();
    for speed in [0.75, 0.5, 0.25, -0.5] {
        let from = if speed < 0.0 { 90 } else { 0 };
        let s = wav_left(
            &speed_sound(&req(&src, speed, from, 90, (0, 120)), &dir.join("프로젝트"))
                .await
                .unwrap(),
        );
        // Whole periods of the chord's beat (55 Hz, near enough), past the ends.
        let w = (SR / 55) as usize;
        let l: Vec<f64> = s[8192..s.len() - 8192].chunks_exact(w).map(level).collect();
        let whole = level(&s[8192..s.len() - 8192]);
        let (lo, hi) = (
            l.iter().copied().fold(f64::MAX, f64::min),
            l.iter().copied().fold(0.0, f64::max),
        );
        assert!(
            lo > 0.9 * whole && hi < 1.1 * whole,
            "{speed}: {} to {}",
            lo / whole,
            hi / whole
        );
    }
}

/// Where a ramp plays at normal speed the sound is the source's own, to the last bit.
#[tokio::test]
async fn sound_at_normal_speed_is_left_alone() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("same");
    let src = source(
        &dir,
        "소음.wav",
        "0.3*(2*random(0)-1)+0.3*sin(2*PI*333*t)",
        5,
    )
    .await;
    let r = SoundReq {
        map: SpeedMap {
            speed: ramp(&[(0, 1.0), (60, 1.0), (90, 0.5)]),
            from: 0,
            cut: 0,
        },
        ..req(&src, 1.0, 0, 120, (0, 150))
    };
    let s = wav_left(&speed_sound(&r, &dir.join("프로젝트")).await.unwrap());
    let whole = wav_left(&src);
    for i in 0..2 * SR as usize - 4096 {
        assert!(
            (s[i] - whole[i]).abs() < 2.0 / 32767.0,
            "sample {i}: {} for {}",
            s[i],
            whole[i]
        );
    }
}

#[tokio::test]
async fn a_ramp_keeps_its_clicks_on_their_frames_and_its_tone_whole() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    // From 100 % to 25 % over the first second of the timeline, then 25 %.
    let map = SpeedMap {
        speed: ramp(&[(0, 1.0), (30, 0.25)]),
        from: 0,
        cut: 0,
    };
    ramp_holds("ramp", map, 150, 3).await;
}

#[tokio::test]
async fn a_reversed_ramp_keeps_its_clicks_and_its_tone() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    // Backwards from source 2.5 s, from -100 % to -25 %.
    let map = SpeedMap {
        speed: ramp(&[(0, -1.0), (30, -0.25)]),
        from: 75,
        cut: 0,
    };
    ramp_holds("reversed ramp", map, 150, 3).await;
}

#[tokio::test]
async fn a_long_ramp_stays_on_the_map() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    // Ten seconds of timeline easing from 100 % to 50 %.
    let map = SpeedMap {
        speed: ramp(&[(0, 1.0), (300, 0.5)]),
        from: 0,
        cut: 0,
    };
    ramp_holds("long ramp", map, 300, 8).await;
}

#[tokio::test]
async fn two_callers_missing_the_same_sound_both_get_it() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("race");
    let src = source(&dir, "딸깍 소리.wav", CLICK, 3).await;
    let project = dir.join("프로젝트");
    let r = req(&src, -0.5, 45, 60, (15, 45));
    let (a, b) = tokio::join!(speed_sound(&r, &project), speed_sound(&r, &project));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a, b);
    assert_eq!(wav_left(&a).len(), 96_000);
}

/// Dropped mid-run (a closed preview, a cancelled render): the work folder and the half-made WAV go.
#[tokio::test]
async fn a_dropped_sound_leaves_nothing_behind() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("dropped");
    let src = source(&dir, "삐 소리.wav", "0.5*sin(2*PI*440*t)", 30).await;
    let project = dir.join("프로젝트");
    let map = SpeedMap {
        speed: ramp(&[(0, 1.0), (900, 0.5)]),
        from: 0,
        cut: 0,
    };
    let r = SoundReq {
        src,
        map: map.clone(),
        len: 900,
        fps: FPS,
        sample_rate: SR,
        range: map.prepare().shown_range(900),
    };
    let p = project.clone();
    let job = tokio::spawn(async move { speed_sound(&r, &p).await });
    let cache = project.join("cache").join("speed");
    // Wait until the work has started, then drop it.
    for _ in 0..200 {
        if std::fs::read_dir(&cache).is_ok_and(|mut d| d.next().is_some()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert!(
        !job.is_finished(),
        "the sound was made before it could be dropped"
    );
    job.abort();
    let _ = job.await;
    let mut left = vec![];
    for _ in 0..120 {
        left = std::fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        if left.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(left.is_empty(), "left behind: {left:?}");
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

/// Making a sound reports how far it is: rising, inside 0..1 on the way, done at the end; for a constant speed and for a
/// ramp.
#[tokio::test]
async fn speed_sound_reports_its_progress() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("progress");
    let src = source(&dir, "긴 소리.wav", "0.2*sin(2*PI*440*t)", 12).await;
    let project = dir.join("프로젝트");
    let ramped = SoundReq {
        map: SpeedMap {
            speed: ramp(&[(0, 1.0), (300, 0.5)]),
            from: 0,
            cut: 0,
        },
        ..req(&src, 1.0, 0, 300, (0, 360))
    };
    for r in [req(&src, 0.5, 0, 300, (0, 150)), ramped] {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let s = seen.clone();
        speed_sound_run(
            &r,
            &project,
            Some(Box::new(move |f| s.lock().unwrap().push(f))),
        )
        .await
        .unwrap();
        let seen = seen.lock().unwrap().clone();
        assert!(seen.windows(2).all(|w| w[1] >= w[0]), "{seen:?}");
        assert!(
            seen.iter().filter(|f| **f > 0.0 && **f < 0.9).count() >= 2,
            "{seen:?}"
        );
        assert!(*seen.last().unwrap() > 0.95, "{seen:?}");
    }
}
