//! Sound that starts later than the picture in its file keeps its place: in the export wherever a clip or a chunk of it
//! starts, with speed, backwards, with a tone and with its noise removed; in the waveform; in the beats. Needs ffmpeg
//! (OVS_FFMPEG or PATH).
use std::path::Path;

use ovs_project::sound::{ClipSound, Tone};
use ovs_project::{Item, Keyed, State};
use ovs_render::clean;
use serde_json::json;

use crate::render_timeline::{Built, TempDir, ffmpeg_make, prerequisites, render_wav};
use crate::sound::both_sides;

/// Where the sound of [`late_file`] starts, and its two clicks of 20 ms, in seconds of the file.
const STARTS: f64 = 0.9;
const CLICKS: [f64; 2] = [0.95, 1.05];

async fn late_file(to: &Path) {
    let on: Vec<String> = CLICKS
        .iter()
        .map(|c| format!("between(t,{0:.3},{0:.3}+0.02)", c - STARTS))
        .collect();
    let sound = format!(
        "aevalsrc='0.8*sin(2*PI*2000*t)*({})':s=48000:d=1.6",
        on.join("+")
    );
    let picture = "color=gray:s=32x32:r=30:d=2.5";
    let late = STARTS.to_string();
    let args = [
        "-f",
        "lavfi",
        "-i",
        picture,
        "-itsoffset",
        &late,
        "-f",
        "lavfi",
        "-i",
        &sound,
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-c:v",
        "ffv1",
        "-c:a",
        "pcm_s16le",
    ];
    ffmpeg_make(&args, to).await;
}

/// The seconds at which something is heard after 20 ms of quiet.
fn clicks(x: &[f32]) -> Vec<f64> {
    let (mut out, mut last) = (vec![], -48_000i64);
    for (i, _) in x.iter().enumerate().filter(|(_, v)| v.abs() > 0.25) {
        if i as i64 - last > 960 {
            out.push(i as f64 / 48_000.0);
        }
        last = i as i64;
    }
    out
}

struct Case {
    what: &'static str,
    start: i64,
    source: (i64, i64),
    speed: Option<f64>,
    tone: bool,
    /// Seconds into the clip, and how near.
    heard: Vec<f64>,
    near: f64,
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_is_heard_where_the_file_has_it() {
    prerequisites().await;
    let tmp = TempDir::new();
    let project_dir = tmp.0.join("소리 late");
    std::fs::create_dir_all(&project_dir).unwrap();
    late_file(&project_dir.join("녹화 1.mkv")).await;
    let plain = |what, start, source: (i64, i64), tone| {
        let from = source.0 as f64 / 30.0;
        Case {
            what,
            start,
            source,
            speed: None,
            tone,
            heard: CLICKS.map(|c| c - from).to_vec(),
            near: 0.0015,
        }
    };
    // Chunks of a second: a border lies between the two clicks of the first clip.
    let cases = [
        plain("from the file's start", 0, (0, 45), false),
        plain("from inside the gap", 65, (12, 45), false),
        plain("from after it", 105, (28, 45), false),
        plain("with a tone, from the start", 135, (0, 45), true),
        plain("with a tone, from inside", 185, (12, 45), true),
        Case {
            speed: Some(2.0),
            heard: CLICKS.map(|c| c / 2.0).to_vec(),
            near: 0.012,
            ..plain("twice as fast", 225, (0, 60), false)
        },
        Case {
            speed: Some(-1.0),
            heard: vec![2.0 - CLICKS[1] - 0.02, 2.0 - CLICKS[0] - 0.02],
            near: 0.003,
            ..plain("backwards", 260, (0, 60), false)
        },
        Case {
            heard: vec![CLICKS[0]],
            ..plain("cut in two, the first part", 325, (0, 30), false)
        },
        Case {
            heard: vec![CLICKS[1] - 1.0],
            ..plain("cut in two, the rest", 355, (30, 45), false)
        },
    ];
    let (mut project, mut seq) = ovs_project::create_project("late", Default::default());
    (project.fps, project.width, project.height) = (30.0, 320.0 as _, 180.0 as _);
    let asset = json!({"id": "a", "path": "녹화 1.mkv", "kind": "video", "durationFrames": 75, "srcFps": 30, "width": 32,
        "height": 32, "hasAudio": true, "vfr": false, "proxy": null, "meta": {}});
    project
        .assets
        .insert("a".into(), serde_json::from_value(asset).unwrap());
    let len = |c: &Case| ((c.source.1 - c.source.0) as f64 / c.speed.unwrap_or(1.0).abs()) as i64;
    let items = cases.iter().enumerate().map(|(i, c)| {
        let mut item = crate::common::clip(&format!("c{i}"), c.start, len(c), "a");
        let Item::Clip(clip) = &mut item else {
            unreachable!()
        };
        (clip.r#in, clip.out) = c.source;
        if let Some(s) = c.speed {
            clip.speed = Some(Keyed::Num(s));
            clip.speed_from = Some(if s < 0.0 { c.source.1 } else { c.source.0 });
            clip.duration = Some(len(c));
        }
        if c.tone {
            let tone = Tone {
                mid: Some(1.0),
                ..Default::default()
            };
            clip.sound = Some(ClipSound { pan: None, tone });
        }
        item
    });
    let audio = seq
        .tracks
        .iter_mut()
        .find(|t| t.kind == ovs_project::TrackKind::Audio)
        .unwrap();
    audio.items = items.collect();
    let mut b = Built {
        tmp,
        project_dir: project_dir.clone(),
        seq_id: seq.id.clone(),
        state: State::new(project, vec![seq]),
    };
    let mut wrong = vec![];
    for cleaned in [false, true] {
        if cleaned {
            // By a model that finds no noise: the same sound again, from where OVS read it.
            let src = project_dir.join("녹화 1.mkv");
            let (work, all) = (project_dir.join("work.raw"), 5 * 24_000);
            clean::decode(&src, 0, all, &work).await.unwrap();
            let folder = clean::folder(&project_dir, &src, false).unwrap();
            clean::keep(&folder.join("same-1"), 0..1, 0, &clean::raw(&work).unwrap()).unwrap();
            for t in &mut b.seq_mut().tracks {
                for i in &mut t.items {
                    let Item::Clip(c) = i else { unreachable!() };
                    let had = c.sound.take().map(|s| s.tone).unwrap_or_default();
                    let tone = Tone {
                        clean: Some(1.0),
                        ..had
                    };
                    c.sound = Some(ClipSound { pan: None, tone });
                }
            }
        }
        render_wav(&b, &project_dir.join("out.wav"), 1.0).await;
        let [mix, _] = both_sides(&b.render_dir().join("audio-joined.wav"));
        for c in &cases {
            let at = c.start as usize * 1600;
            let heard = clicks(&mix[at..at + len(c) as usize * 1600]);
            let right = heard.len() == c.heard.len()
                && (heard.iter().zip(&c.heard)).all(|(h, want)| (h - want).abs() <= c.near);
            if !right {
                let what = c.what;
                wrong.push(format!(
                    "{what}, cleaned {cleaned}: {heard:?}, not {:?}",
                    c.heard
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_waveform_and_the_beats_have_it_there_too() {
    prerequisites().await;
    let tmp = TempDir::new();
    let file = tmp.0.join("녹화 1.mkv");
    late_file(&file).await;
    assert!(ovs_media::sound_starts_late(&file).await.unwrap());
    let wave = tmp.0.join("파형.json");
    ovs_media::make_waveform(&file, &wave).await.unwrap();
    let w: serde_json::Value = serde_json::from_slice(&std::fs::read(&wave).unwrap()).unwrap();
    let peaks = w["peaks"].as_array().unwrap();
    let first = peaks.iter().position(|p| p.as_f64().unwrap() > 0.25);
    assert_eq!(first, Some(95));

    // The same beat of 120 a minute, on time and 1.3 s late.
    let beat = "aevalsrc='0.8*exp(-30*mod(t,0.5))*sin(2*PI*90*t)+0.3*exp(-60*mod(t,0.5))*(random(0)-0.5)':s=48000:d=12";
    let picture = "color=gray:s=32x32:r=30:d=13";
    let (on_time, late) = (tmp.0.join("노래.mkv"), tmp.0.join("늦은 노래.mkv"));
    for (file, by) in [(&on_time, "0"), (&late, "1.3")] {
        let args = [
            "-f",
            "lavfi",
            "-i",
            picture,
            "-itsoffset",
            by,
            "-f",
            "lavfi",
            "-i",
            beat,
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:v",
            "ffv1",
            "-c:a",
            "pcm_s16le",
        ];
        ffmpeg_make(&args, file).await;
    }
    assert!(!ovs_media::sound_starts_late(&on_time).await.unwrap());
    let a = ovs_media::find_beats(&on_time, &tmp.0).await.unwrap().beats;
    let b = ovs_media::find_beats(&late, &tmp.0).await.unwrap().beats;
    assert!(a.len() > 15, "{a:?}");
    // Each beat is a multiple of half a second into the sound.
    for (beats, from) in [(&a, 0.0), (&b, 1.3)] {
        for t in beats.iter() {
            let off = (t - from + 0.25).rem_euclid(0.5) - 0.25;
            assert!(off.abs() < 0.04, "{t} (sound from {from}): {beats:?}");
        }
    }
}
