//! A clip's tone (three bands, even out, clarity, noise removal) and the file it is made in, measured; and the render
//! that mixes exactly that file, which the preview plays. Needs ffmpeg (OVS_FFMPEG or PATH).
use std::path::{Path, PathBuf};

use ovs_project::sound::{ClipSound, Tone};
use ovs_project::{Item, Keyed, SpeedMap, State};
use ovs_render::tone::{ClipSoundReq, clip_sound_cached, clip_sound_path, clip_sound_run};
use serde_json::json;

use crate::render_timeline::{Built, TempDir, amplitude, ffmpeg_make, prerequisites, render};
use crate::sound::both_sides;

const SR: usize = 48000;

/// `secs` seconds of `expr` (both sides) under a Korean name with a space.
async fn source(dir: &Path, name: &str, expr: &str, secs: u32) -> PathBuf {
    let f = dir.join(format!("소리 {name}.wav"));
    let a = format!("aevalsrc='{expr}|{expr}':s=48000:d={secs}");
    ffmpeg_make(&["-f", "lavfi", "-i", &a, "-c:a", "pcm_f32le"], &f).await;
    f
}

fn req(src: &Path, tone: Tone, range: (i64, i64)) -> ClipSoundReq {
    ClipSoundReq {
        src: src.into(),
        map: None,
        tone: Some(tone),
        len: range.1 - range.0,
        fps: 30.0,
        sample_rate: SR as u32,
        range,
    }
}

async fn left(r: &ClipSoundReq, dir: &Path) -> Vec<f32> {
    let f = clip_sound_run(r, dir, None).await.unwrap();
    assert_eq!(f, clip_sound_path(r, dir).unwrap());
    both_sides(&f)[0].clone()
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-9).log10()
}

fn at(x: &[f32], from: f64, to: f64) -> &[f32] {
    &x[(from * SR as f64) as usize..(to * SR as f64) as usize]
}

#[tokio::test(flavor = "multi_thread")]
async fn the_bands_turn_up_what_is_in_them_and_keep_the_length() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = source(
        &tmp.0,
        "bands",
        "0.1*sin(2*PI*50*t)+0.1*sin(2*PI*1000*t)+0.1*sin(2*PI*12000*t)",
        4,
    )
    .await;
    let tone = Tone {
        low: Some(6.0),
        mid: Some(-9.0),
        high: Some(3.0),
        ..Default::default()
    };
    // 29.97-like lengths do not fall on whole samples: the file is as long as the clip to the nearest one.
    let mut r = req(&src, tone, (31, 74));
    r.fps = 29.97;
    let x = left(&r, &tmp.0).await;
    assert_eq!(x.len(), (43.0 / 29.97 * SR as f64).round() as usize);
    for (hz, want) in [(50.0, 6.0), (1000.0, -9.0), (12000.0, 3.0)] {
        let got = db(amplitude(&x[4800..52800], hz) / 0.1);
        assert!(
            (got - want).abs() < 1.0,
            "{hz} Hz: {got:.2} dB, want {want}"
        );
    }
    assert!(clip_sound_cached(&r, &tmp.0).await.unwrap());
}

/// A click stays on its sample through every filter, at the start of a source and in its middle.
#[tokio::test(flavor = "multi_thread")]
async fn a_tone_moves_nothing() {
    prerequisites().await;
    let tmp = TempDir::new();
    let click = |s: f64| format!("if(between(t,{s},{s}+0.0101),0.8*sin(2*PI*1000*(t-{s})),0)");
    let src = source(
        &tmp.0,
        "clicks",
        &format!("{}+{}", click(0.2), click(3.5)),
        6,
    )
    .await;
    let tones = [
        Tone {
            denoise: Some(1.0),
            ..Default::default()
        },
        Tone {
            low: Some(-3.0),
            high: Some(4.0),
            even: Some(1.0),
            clarity: Some(1.0),
            denoise: Some(0.5),
            ..Default::default()
        },
    ];
    for tone in tones {
        for (range, clicked) in [
            ((0, 60), 0.2),
            ((75, 135), 1.0),
            ((100, 120), 3.5 - 100.0 / 30.0),
        ] {
            let x = left(&req(&src, tone, range), &tmp.0).await;
            let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
            let first = x.iter().position(|v| v.abs() > peak * 0.3).unwrap() as f64 / SR as f64;
            assert!(
                (first - clicked).abs() < 0.0006,
                "{tone:?} {range:?}: {first:.4}, want {clicked:.4}"
            );
        }
    }
}

/// Words (1 s) and pauses (1 s) over a hiss that falls towards the high notes, as a room's does.
const HISS: &str = "(random(0)-0.5)*0.04";

#[tokio::test(flavor = "multi_thread")]
async fn noise_goes_and_the_words_stay() {
    prerequisites().await;
    let tmp = TempDir::new();
    let word = "0.2*sin(2*PI*440*t)*lt(mod(t,2),1)";
    let src = source(&tmp.0, "noisy", &format!("{HISS}+{word}"), 10).await;
    let tone = |d: f64| Tone {
        denoise: Some(d),
        ..Default::default()
    };
    let was = left(
        &req(
            &src,
            Tone {
                low: Some(0.01),
                ..Default::default()
            },
            (0, 240),
        ),
        &tmp.0,
    )
    .await;
    let mut least = 0.0;
    for (d, min) in [(0.25, 6.0), (1.0, 14.0)] {
        let x = left(&req(&src, tone(d), (0, 240)), &tmp.0).await;
        let gone = db(rms(at(&was, 5.3, 5.8))) - db(rms(at(&x, 5.3, 5.8)));
        assert!(
            gone > min && gone > least,
            "{d}: {gone:.1} dB of noise gone"
        );
        least = gone;
        let word = db(amplitude(at(&x, 4.3, 4.8), 440.0) / 0.2);
        assert!(word.abs() < 0.7, "{d}: the word changed by {word:.2} dB");
    }
    // Both halves of a split clip are what the whole was: the noise is the recording's, not the piece's.
    let whole = left(&req(&src, tone(1.0), (0, 240)), &tmp.0).await;
    let half = left(&req(&src, tone(1.0), (150, 240)), &tmp.0).await;
    let cut = 5 * SR;
    let off: Vec<f32> = half.iter().zip(&whole[cut..]).map(|(a, b)| a - b).collect();
    assert!(
        rms(&off) < rms(&whole[cut..]) * 0.02,
        "{}",
        rms(&off) / rms(&whole[cut..])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn evened_out_words_are_closer_and_as_loud_as_before_together() {
    prerequisites().await;
    let tmp = TempDir::new();
    // A loud and a quiet word, 14 dB apart.
    let src = source(
        &tmp.0,
        "words",
        "0.25*sin(2*PI*440*t)*(lt(mod(t,2),0.8)+0.2*between(mod(t,2),1,1.8))",
        10,
    )
    .await;
    let mut last = 14.0;
    for (even, most) in [(0.5, 9.0), (1.0, 6.5)] {
        let x = left(
            &req(
                &src,
                Tone {
                    even: Some(even),
                    ..Default::default()
                },
                (0, 240),
            ),
            &tmp.0,
        )
        .await;
        let (loud, quiet) = (rms(at(&x, 4.3, 4.7)), rms(at(&x, 5.3, 5.7)));
        let apart = db(loud) - db(quiet);
        assert!(apart < most && apart < last, "{even}: {apart:.1} dB apart");
        last = apart;
        let all = db(rms(&x)) - db(rms(&[0.25f32 * (0.4f32 * 1.04).sqrt() / 2f32.sqrt(); 9]));
        assert!(all.abs() < 3.0, "{even}: {all:.1} dB louder in all");
    }
}

/// The preview plays a clip's made file through its volume and strips; the render's mix, cut into chunks, is that to
/// the sample, for a plain clip, a sped up and a reversed one.
#[tokio::test(flavor = "multi_thread")]
async fn a_render_mixes_the_very_file_the_preview_plays() {
    prerequisites().await;
    let tone = Tone {
        low: Some(4.0),
        even: Some(0.8),
        clarity: Some(0.6),
        denoise: Some(0.4),
        ..Default::default()
    };
    for (what, speed) in [("plain", None), ("fast", Some(1.5)), ("back", Some(-1.0))] {
        let tmp = TempDir::new();
        let project_dir = tmp.0.join("소리 tone");
        std::fs::create_dir_all(&project_dir).unwrap();
        let src = source(
            &project_dir,
            "speech",
            &format!("{HISS}+0.2*sin(2*PI*330*t)*sin(2*PI*1.3*t)"),
            8,
        )
        .await;
        let (mut project, mut seq) = ovs_project::create_project("tone", Default::default());
        (project.fps, project.width, project.height) = (30.0, 320.0 as _, 180.0 as _);
        let asset = json!({"id": "a", "path": src.file_name().unwrap().to_string_lossy(), "kind": "audio", "durationFrames": 240,
            "srcFps": null, "width": null, "height": null, "hasAudio": true, "vfr": false, "proxy": null, "meta": {}});
        project
            .assets
            .insert("a".into(), serde_json::from_value(asset).unwrap());
        let mut c = crate::common::clip("c", 7, 100, "a");
        let Item::Clip(clip) = &mut c else {
            unreachable!()
        };
        (clip.r#in, clip.out) = (40, 140);
        clip.sound = Some(ClipSound { pan: None, tone });
        clip.volume_db = Keyed::Num(-6.0);
        if let Some(s) = speed {
            clip.speed = Some(Keyed::Num(s));
            clip.speed_from = Some(if s < 0.0 { 190 } else { 40 });
            clip.duration = Some(100);
            (clip.r#in, clip.out) = if s < 0.0 { (91, 191) } else { (40, 190) };
        }
        let clip = clip.clone();
        // Named as the core and the render name it: the path is part of the file's key.
        let name = src.file_name().unwrap().to_string_lossy();
        let src: PathBuf = ovs_render::join_path(&project_dir.to_string_lossy(), &name).into();
        let audio = seq
            .tracks
            .iter_mut()
            .find(|t| t.kind == ovs_project::TrackKind::Audio)
            .unwrap();
        audio.items = vec![c];
        let b = Built {
            tmp,
            project_dir: project_dir.clone(),
            seq_id: seq.id.clone(),
            state: State::new(project, vec![seq]),
        };
        let r = ClipSoundReq::of(&b.state, &clip, src.clone()).unwrap();
        let map: Option<SpeedMap> = clip.speed_map();
        assert_eq!(
            (r.map.clone(), r.cut()),
            (map, if speed.is_some() { 0 } else { 40 })
        );
        render(&b, &project_dir.join("out.mp4"), 1.0).await.unwrap();
        let made = both_sides(&clip_sound_path(&r, &project_dir).unwrap());
        let mix = both_sides(&b.render_dir().join("audio-joined.wav"));
        let (start, g) = (7 * 1600, 10f32.powf(-6.0 / 20.0));
        assert_eq!(made[0].len(), 100 * 1600, "{what}");
        for side in 0..2 {
            for (n, v) in made[side].iter().enumerate() {
                let m = mix[side][start + n];
                assert!((m - v * g).abs() < 2e-5, "{what}, sample {n}: {m} and {v}");
            }
        }
        let used = ovs_render::speed_media_in_use(&b.state, &project_dir)
            .await
            .unwrap();
        assert!(used.contains(&clip_sound_path(&r, &project_dir).unwrap()));
    }
}
