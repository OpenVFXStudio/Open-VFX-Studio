//! Sound out of a compressed file is the same wherever the reading starts: at a cut, a chunk border, with a speed, backwards,
//! faded, with a tone. A decoder needs some of the sound before the first sample it is asked for (AAC, Opus and MP3 build
//! each block on the one before), so a read that starts right at a cut begins with a hole of 10 to 40 ms.
//! Needs ffmpeg (OVS_FFMPEG or PATH).
use std::path::{Path, PathBuf};

use ovs_project::sound::{ClipSound, Tone};
use ovs_project::{ClipItem, Item, Keyed};

use crate::render_timeline::{
    TempDir, audio_track, ffmpeg_make, prerequisites, render_wav, sound_asset, sound_built,
};
use crate::sound::both_sides;

/// Three seconds, never the same twice: two tones that rise and fall over one that stands.
const SOUND: &str = "aevalsrc='0.3*sin(2*PI*(200*t+80*t*t))+0.2*sin(2*PI*330*t)|0.3*sin(2*PI*(900*t-60*t*t))+0.2*sin(2*PI*330*t)':s=48000:d=3";

/// The same sound in every kind of file there is an encoder for, and in an MP3 (ours has none for that: the file was made
/// once, of [`SOUND`] at 44.1 kHz, by Windows' own).
async fn files(dir: &Path) -> Vec<PathBuf> {
    let mp3 = dir.join("노래 mp3.mp3");
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/two tones.mp3");
    std::fs::copy(made, &mp3).unwrap();
    let mut out = vec![mp3];
    let sound = ["-f", "lavfi", "-i", SOUND];
    let picture = ["-f", "lavfi", "-i", "testsrc=s=64x64:r=30:d=3"];
    let kinds: [(&str, &[&str]); 3] = [
        ("노래 aac.m4a", &["-c:a", "aac", "-b:a", "192k"]),
        (
            "영상 aac.mp4",
            &["-c:v", "mpeg4", "-g", "12", "-c:a", "aac", "-b:a", "192k"],
        ),
        (
            "노래 opus.ogg",
            &["-c:a", "opus", "-strict", "experimental", "-b:a", "160k"],
        ),
    ];
    for (name, how) in kinds {
        let mut args = vec![];
        if name.ends_with("mp4") {
            args.extend(picture);
        }
        args.extend(sound);
        args.extend(how);
        let to = dir.join(name);
        ffmpeg_make(&args, &to).await;
        out.push(to);
    }
    out
}

struct Case {
    what: &'static str,
    /// Source frames.
    from: i64,
    to: i64,
    change: fn(&mut ClipItem),
    len: i64,
}

fn sped(c: &mut ClipItem, by: f64) {
    c.speed = Some(Keyed::Num(by));
    c.speed_from = Some(if by < 0.0 { c.out } else { c.r#in });
    c.duration = Some(((c.out - c.r#in) as f64 / by.abs()) as i64);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_from_the_middle_of_a_file_starts_with_its_sound() {
    prerequisites().await;
    let plain = |what, from, to| Case {
        what,
        from,
        to,
        change: |_| {},
        len: to - from,
    };
    let cases = [
        plain("the first part of a cut", 0, 31),
        plain("the second", 31, 47),
        plain("from its middle, over chunk borders", 50, 88),
        Case {
            change: |c| c.fade_out = Some(10),
            ..plain("cut in the middle of a fade out", 40, 60)
        },
        Case {
            change: |c| sped(c, 2.0),
            len: 20,
            ..plain("twice as fast", 25, 65)
        },
        Case {
            change: |c| sped(c, 0.5),
            len: 40,
            ..plain("half as fast", 33, 53)
        },
        Case {
            change: |c| sped(c, -1.0),
            ..plain("backwards", 25, 65)
        },
        Case {
            change: |c| {
                let tone = Tone {
                    mid: Some(1.0),
                    ..Default::default()
                };
                c.sound = Some(ClipSound { pan: None, tone });
            },
            ..plain("with a tone", 45, 75)
        },
    ];
    let mut wrong = vec![];
    let tmp = TempDir::new();
    for file in files(&tmp.0).await {
        // What it should be: the file decoded once from its start, and that sound edited the same way.
        let whole = file.with_extension("wav");
        let args = [
            "-i",
            &file.to_string_lossy(),
            "-map",
            "0:a",
            "-af",
            ovs_media::KEEP_PLACE,
            "-c:a",
            "pcm_f32le",
        ];
        ffmpeg_make(&args, &whole).await;
        let mut sides = vec![];
        for src in [&file, &whole] {
            let mut b = sound_built(
                TempDir::new(),
                vec![sound_asset(
                    "a",
                    &src.to_string_lossy().replace('\\', "/"),
                    3,
                )],
                vec![],
            );
            let mut start = 0;
            let mut items = vec![];
            for (i, c) in cases.iter().enumerate() {
                let Item::Clip(mut clip) = crate::common::clip(&format!("c{i}"), start, c.to, "a")
                else {
                    unreachable!()
                };
                clip.r#in = c.from;
                (c.change)(&mut clip);
                items.push(Item::Clip(clip));
                start += c.len;
            }
            b.seq_mut().tracks.push(audio_track("s", items));
            render_wav(&b, &b.project_dir.join("out.wav"), 0.5).await;
            sides.push(both_sides(&b.render_dir().join("audio-joined.wav")));
        }
        let name = file.file_name().unwrap().to_string_lossy();
        let mut start = 0usize;
        for c in &cases {
            let end = start + c.len as usize * 1600;
            // Milliseconds of the clip whose samples are others.
            let off: Vec<usize> = (0..c.len as usize * 100 / 3)
                .filter(|ms| {
                    (0..2).any(|s| {
                        let at = start + ms * 48..(start + (ms + 1) * 48).min(end);
                        let (got, want) = (&sides[0][s][at.clone()], &sides[1][s][at]);
                        got.iter().zip(want).any(|(a, b)| (a - b).abs() > 0.002)
                    })
                })
                .collect();
            if !off.is_empty() {
                wrong.push(format!(
                    "{name}, {}: {} ms are others, from {} ms",
                    c.what,
                    off.len(),
                    off[0]
                ));
            }
            start = end;
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
