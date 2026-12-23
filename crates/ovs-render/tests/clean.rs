//! Remove noise in a clip's made sound: what a model gave back (here: a quarter of the source's level) mixed in, and what
//! happens while it is not there. Needs ffmpeg (OVS_FFMPEG or PATH).
use std::path::{Path, PathBuf};

use ovs_project::sound::{ClipSound, Tone};
use ovs_project::{Item, Keyed, SpeedMap, State};
use ovs_render::clean;
use ovs_render::tone::{ClipSoundReq, clip_sound_path, clip_sound_run};
use ovs_render::{PreflightError, preflight};
use serde_json::json;

use crate::render_timeline::{
    TempDir, ffmpeg_make, prerequisites, render_joined_sound, sound_asset, sound_built, speed_clip,
};
use crate::sound::both_sides;

const SECS: u32 = 12;

async fn source(dir: &Path) -> PathBuf {
    let f = dir.join("말 noisy.wav");
    let a = format!(
        "aevalsrc='0.3*sin(2*PI*220*t)*(1+sin(2*PI*1.7*t))+0.05*(random(0)-0.5)|0.2*sin(2*PI*330*t)':s=48000:d={SECS}"
    );
    ffmpeg_make(&["-f", "lavfi", "-i", &a, "-c:a", "pcm_f32le"], &f).await;
    f
}

/// Keeps what "a model" made of cells 0 and 1 of `src`.
async fn cleaned(src: &Path, project: &Path, one: bool, level: f32) {
    let work = project.join("work.raw");
    let cells = 0..2;
    let (from, to) = clean::span(&cells, i64::from(SECS) * 48_000);
    clean::decode(src, from, to - from, &work).await.unwrap();
    let made: Vec<f32> = clean::raw(&work)
        .unwrap()
        .iter()
        .map(|v| v * level)
        .collect();
    let dir = clean::folder(project, src, one).unwrap().join("quiet-1");
    clean::keep(&dir, cells, from, &made).unwrap();
}

fn req(src: &Path, clean: Option<f64>, speed: Option<f64>) -> ClipSoundReq {
    // Nine to eleven seconds of the source: over the border of two cells.
    let (range, len) = ((270, 330), (60.0 / speed.unwrap_or(1.0f64).abs()) as i64);
    ClipSoundReq {
        src: src.into(),
        map: speed.map(|s| SpeedMap {
            speed: Keyed::Num(s),
            from: if s < 0.0 { 329 } else { 270 },
            cut: 0,
        }),
        tone: Some(Tone {
            clean,
            ..Default::default()
        }),
        len,
        fps: 30.0,
        sample_rate: 48_000,
        range,
    }
}

async fn made(r: &ClipSoundReq, dir: &Path) -> [Vec<f32>; 2] {
    both_sides(&clip_sound_run(r, dir, None).await.unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cleaned_sound_is_mixed_in_sample_for_sample() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = source(&tmp.0).await;
    // At another speed the pieces that are put together depend on how loud the sound is, if by a hair: there a model that
    // leaves everything as it is shows that the mixed file lies where the recording does.
    let same = tmp.0.join("same");
    std::fs::create_dir(&same).unwrap();
    cleaned(&src, &tmp.0, false, 0.25).await;
    cleaned(&src, &same, false, 1.0).await;
    for (dir, level, speed) in [
        (&tmp.0, 0.25, None),
        (&tmp.0, 0.25, Some(-1.0)),
        (&same, 1.0, Some(1.5)),
        (&same, 1.0, Some(0.5)),
    ] {
        let own = made(&req(&src, None, speed), dir).await;
        for amount in [1.0, 0.4] {
            let x = made(&req(&src, Some(amount), speed), dir).await;
            let g = 1.0 - (1.0 - level) * amount as f32;
            for side in 0..2 {
                assert_eq!(x[side].len(), own[side].len());
                let off = (x[side].iter().zip(&own[side])).map(|(a, b)| (a - b * g).abs());
                let most = off.fold(0f32, f32::max);
                // (A clip with speed goes through 16 bits.)
                assert!(
                    most < if speed.is_some() { 2e-4 } else { 1e-6 },
                    "{speed:?} at {amount}: {most}"
                );
            }
        }
    }
    let left: Vec<_> = std::fs::read_dir(tmp.0.join("cache").join("speed"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    assert!(left.is_empty(), "work folders go: {left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sound_that_is_not_cleaned_is_said_to_be_and_never_made_another_way() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = source(&tmp.0).await;
    let r = req(&src, Some(1.0), None);
    let e = clip_sound_run(&r, &tmp.0, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("not removed yet"), "{e}");
    // The preview plays it as it was recorded.
    let own = r.clone().played(&tmp.0);
    assert_eq!(own.tone, Some(Tone::default()));

    let (mut project, mut seq) = ovs_project::create_project("clean", Default::default());
    project.fps = 30.0;
    let asset = json!({"id": "a", "path": src.file_name().unwrap().to_string_lossy(), "kind": "audio", "durationFrames": 360,
        "srcFps": null, "width": null, "height": null, "hasAudio": true, "vfr": false, "proxy": null, "meta": {}});
    project
        .assets
        .insert("a".into(), serde_json::from_value(asset).unwrap());
    let mut c = crate::common::clip("c", 0, 60, "a");
    let Item::Clip(clip) = &mut c else {
        unreachable!()
    };
    (clip.r#in, clip.out) = (270, 330);
    let tone = Tone {
        clean: Some(1.0),
        one_voice: Some(true),
        ..Default::default()
    };
    clip.sound = Some(ClipSound { pan: None, tone });
    let audio = (seq.tracks.iter_mut())
        .find(|t| t.kind == ovs_project::TrackKind::Audio)
        .unwrap();
    audio.items = vec![c];
    let id = seq.id.clone();
    let mut state = State::new(project, vec![seq]);
    let dir = tmp.0.to_string_lossy().into_owned();
    let refused = vec![PreflightError::NotCleaned {
        items: vec!["c".into()],
    }];
    assert_eq!(preflight(&state, &id, &dir).errors, refused);
    // Everyone's voices are not the main one's.
    cleaned(&src, &tmp.0, false, 0.25).await;
    assert_eq!(preflight(&state, &id, &dir).errors, refused);
    cleaned(&src, &tmp.0, true, 0.25).await;
    assert_eq!(preflight(&state, &id, &dir).errors, vec![]);
    // A muted track needs nothing.
    std::fs::remove_dir_all(tmp.0.join("media")).unwrap();
    assert_eq!(preflight(&state, &id, &dir).errors, refused);
    let q = state.sequences.get_mut(&id).unwrap();
    q.tracks.iter_mut().for_each(|t| t.muted = true);
    assert_ne!(preflight(&state, &id, &dir).errors, refused);
}

/// A new file with the same sound from its third second on, encoded again, has what was cleaned of it; one whose sound
/// lies five milliseconds later has not, nor one that goes on where nothing was cleaned.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_file_with_the_same_sound_takes_what_was_cleaned_along() {
    prerequisites().await;
    let tmp = TempDir::new();
    let (src, dir) = (source(&tmp.0).await, &tmp.0);
    cleaned(&src, dir, false, 0.25).await;
    let from = src.to_string_lossy();
    let r = req(&src, Some(1.0), None);
    let late = "adelay=5:all=1";
    for (name, start, secs, filter, has) in [
        ("same.mp4", 3.0, 9.0, "anull", vec![0]),
        ("late.mp4", 3.0, 9.0, late, vec![]),
        ("both.mp4", 3.0, 15.0, "anull", vec![0, 1]),
        ("on.mp4", 10.5, 10.5, "anull", vec![]),
    ] {
        let new = dir.join(name);
        let (at, t) = (start.to_string(), secs.to_string());
        let make = [
            "-ss", &at, "-t", &t, "-i", &from, "-af", filter, "-c:a", "aac", "-b:a", "192k",
        ];
        ffmpeg_make(&make, &new).await;
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        clean::carry(&r, dir, &new, (start, secs), &work)
            .await
            .unwrap();
        let to = clean::folder(dir, &new, false).unwrap().join("quiet-1");
        let missing = clean::missing(&to, 0..2);
        let there: Vec<i64> = (0..2).filter(|n| !missing.contains(n)).collect();
        assert_eq!(there, has, "{name}");
        for n in has {
            // As it was played before, sample for sample.
            let first = (n * clean::CELL - clean::EDGE).max(0);
            let cell = std::fs::read(to.join(format!("{n}.wav"))).unwrap();
            let len = (cell.len() as i64 - 44) / 8;
            let own = work.join("compare.raw");
            clean::decode(&src, first + 3 * 48_000, len, &own)
                .await
                .unwrap();
            let own = clean::raw(&own).unwrap();
            let cell = cell[44..]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b));
            let worst = (cell.zip(&own))
                .map(|(c, o)| (c - o * 0.25).abs())
                .fold(0.0, f32::max);
            assert!(worst < 1e-5, "{name} {n}: {worst}");
        }
        // Files with the same in them share it.
        let _ = std::fs::remove_dir_all(&to);
    }
}

/// Of two models' sounds the one made last is heard, and another one has another file.
#[tokio::test(flavor = "multi_thread")]
async fn the_file_is_named_by_what_it_is_made_of() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = source(&tmp.0).await;
    let path = |clean: Option<f64>| clip_sound_path(&req(&src, clean, None), &tmp.0).unwrap();
    let own = path(None);
    cleaned(&src, &tmp.0, false, 0.25).await;
    let first = path(Some(1.0));
    assert!(first != own && first != path(Some(0.5)));
    let folder = clean::folder(&tmp.0, &src, false).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::create_dir(folder.join("other-2")).unwrap();
    assert_eq!(
        path(Some(1.0)),
        first,
        "a folder without all of it does not count"
    );
    for n in 0..2 {
        let f = format!("{n}.wav");
        std::fs::write(
            folder.join("other-2").join(&f),
            std::fs::read(folder.join("quiet-1").join(&f)).unwrap(),
        )
        .unwrap();
    }
    assert_ne!(path(Some(1.0)), first);
    assert_eq!(path(None), own);
}

/// The whole export of a cleaned recording cut in two, run backwards and sped up is the export of the recording as it was,
/// a quarter as loud from end to end: every piece plays the cleaned sound where it played its own. (The preview plays the
/// same made files.)
#[tokio::test(flavor = "multi_thread")]
async fn a_split_a_reversed_and_a_faster_clip_play_the_cleaned_sound_in_an_export() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = source(&tmp.0).await;
    let asset = sound_asset("a", &src.to_string_lossy(), i64::from(SECS));
    let pieces = vec![
        speed_clip("first", 0, "a", (270, 300), Keyed::Num(1.0)),
        speed_clip("rest", 30, "a", (300, 330), Keyed::Num(1.0)),
        speed_clip("back", 60, "a", (270, 330), Keyed::Num(-1.0)),
        speed_clip("fast", 120, "a", (270, 330), Keyed::Num(1.5)),
    ];
    let mut b = sound_built(tmp, vec![asset], pieces);
    let own = render_joined_sound(&b, 2.0).await;
    cleaned(&src, &b.project_dir, false, 0.25).await;
    for t in &mut b.seq_mut().tracks {
        for i in &mut t.items {
            let Item::Clip(c) = i else { unreachable!() };
            let tone = Tone {
                clean: Some(1.0),
                ..Default::default()
            };
            c.sound = Some(ClipSound { pan: None, tone });
        }
    }
    let x = render_joined_sound(&b, 2.0).await;
    assert_eq!(x.len(), own.len());
    let level = |s: &[f32]| (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
    // The faster clip (from 4 s): which pieces its new pace is put together of depends on the loudness too, so it is
    // compared a third of a second at a time and by less.
    let (even, fast) = (4 * 48_000, 16_000);
    let mut parts: Vec<(usize, usize, f32)> =
        (0..even).step_by(4800).map(|a| (a, 4800, 0.01)).collect();
    parts.extend((0..4).map(|i| (even + i * fast, fast, 0.03)));
    let of: Vec<_> = (parts.iter())
        .map(|&(a, n, off)| (level(&x[a..a + n]), level(&own[a..a + n]), off))
        .collect();
    let heard: Vec<_> = of.iter().filter(|(_, own, _)| *own > 0.01).collect();
    assert!(heard.len() > 38, "{of:?}");
    for (x, own, off) in &heard {
        assert!((x / own - 0.25).abs() < *off, "{x} of {own}: {of:?}");
    }
}
