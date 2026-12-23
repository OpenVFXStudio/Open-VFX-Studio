//! A cut by the words, on made speech whose words are known to the hundredth while its captions are out: no edge bites.
//! Needs ffmpeg (OVS_FFMPEG or PATH).
use std::path::Path;

use ovs_project::State;
use ovs_render::cut_edges::word_edges;
use serde_json::{Value, json};

use crate::render_timeline::{TempDir, ffmpeg_make, prerequisites};

/// Where each word is really heard, in seconds, and where the captions have it.
const HEARD: [(f64, f64); 5] = [
    (0.30, 0.78),
    (0.90, 1.36),
    (1.50, 1.86),
    (1.97, 2.40),
    (2.52, 2.90),
];
const SAID: [(f64, f64); 5] = [
    (0.30, 0.72),
    (0.84, 1.30),
    (1.30, 1.90),
    (1.92, 2.44),
    (2.52, 2.90),
];

/// Words of two tones that swell and fade, over the hiss of a room 50 dB under them.
async fn speech(to: &Path) {
    let word = |&(s, e): &(f64, f64)| {
        let swell = format!("max(0,sin(PI*(t-{s})/({e}-{s})))");
        format!("between(t,{s},{e})*pow({swell},0.3)*(0.4*sin(2*PI*180*t)+0.2*sin(2*PI*900*t))")
    };
    let words: Vec<String> = HEARD.iter().map(word).collect();
    let sound = format!(
        "aevalsrc='{}+0.002*(random(0)-0.5)':s=48000:d=3.5",
        words.join("+")
    );
    ffmpeg_make(&["-f", "lavfi", "-i", &sound, "-c:a", "pcm_s16le"], to).await;
}

fn frame(sec: f64, fps: f64) -> i64 {
    (sec * fps).round() as i64
}

pub(crate) fn state(fps: f64, with_words: bool) -> State {
    let line = |id: &str, words: &[(f64, f64)]| {
        let (s, e) = (frame(words[0].0, fps), frame(words[words.len() - 1].1, fps));
        let mut c = json!({"id": id, "type": "caption", "start": s, "version": 1, "duration": e - s, "text": vec!["x"; words.len()].join(" "), "style": "default"});
        if with_words {
            let w = words.iter().enumerate().map(|(i, w)| {
                let text = if i == 0 { "x" } else { " x" };
                json!({"text": text, "start": frame(w.0, fps) - s, "end": frame(w.1, fps) - s})
            });
            c["words"] = json!(w.collect::<Vec<Value>>());
        }
        c
    };
    let end = frame(3.5, fps);
    let clip = json!({"id": "c", "type": "clip", "start": 0, "version": 1, "asset": "a", "in": 0, "out": end, "volumeDb": 0,
        "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}});
    let track = |id: &str, kind: &str, items: Value| json!({"id": id, "kind": kind, "name": id, "muted": false, "items": items});
    let project = json!({"schema": 3, "id": "p1", "name": "T", "fps": fps, "width": 64, "height": 36, "sampleRate": 48000,
        "mainSequence": "s1", "sequenceIds": ["s1"], "settings": {"loudnessLufs": -14},
        "assets": {"a": {"id": "a", "path": "media/a.wav", "kind": "audio", "durationFrames": end, "srcFps": null,
            "width": null, "height": null, "hasAudio": true, "vfr": false, "proxy": null, "meta": {}}}});
    let seq = json!({"id": "s1", "name": "S", "tracks": [
        track("A1", "audio", json!([clip])),
        track("C1", "caption", json!([line("one", &SAID[..2]), line("two", &SAID[2..4]), line("three", &SAID[4..])]))],
        "markers": [], "comments": []});
    State::new(
        ovs_project::parse_json(project).expect("project"),
        vec![ovs_project::parse_json(seq).expect("sequence")],
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn no_edge_bites_a_word() {
    prerequisites().await;
    let tmp = TempDir::new();
    let dir = tmp.0.join("말 speech");
    std::fs::create_dir_all(dir.join("media")).unwrap();
    speech(&dir.join("media").join("a.wav")).await;
    for fps in [24.0, 30.0, 60.0] {
        // The second line whole; its first word alone; and the first word of all.
        for (words, first, last) in [(true, 2, 3), (false, 2, 3), (true, 2, 2), (true, 0, 0)] {
            let st = state(fps, words);
            let asked = (frame(SAID[first].0, fps), frame(SAID[last].1, fps));
            let got = word_edges(&st, "s1", &[asked], None, None, &dir)
                .await
                .unwrap();
            let (a, b) = (got[0].0 as f64 / fps, got[0].1 as f64 / fps);
            // Half a frame is as near as a frame can come.
            let half = 0.5 / fps;
            let what = format!("{fps} fps, words {first}-{last}: {a:.3} {b:.3}");
            let before = first.checked_sub(1).map_or(0.0, |w| HEARD[w].1);
            assert!(a > before - half, "{what}");
            assert!(a < HEARD[first].0 + half, "{what}");
            assert!(b > HEARD[last].1 - half, "{what}");
            assert!(b < HEARD[last + 1].0 + half, "{what}");
        }
    }
    // The pause of 0.12 s after the third word, and the word after it, taken with a breath: that much stays.
    let st = state(60.0, true);
    let asked = [(frame(HEARD[2].1, 60.0), frame(HEARD[4].0, 60.0))];
    let got = word_edges(&st, "s1", &asked, None, Some(0.1), &dir).await;
    let got = got.unwrap()[0];
    let stays = got.0 as f64 / 60.0 - HEARD[2].1 + HEARD[4].0 - got.1 as f64 / 60.0;
    assert!((0.09..0.15).contains(&stays), "{got:?} {stays}");
    // A track the cut does not go through is not heard.
    let st = state(30.0, true);
    let asked = [(frame(SAID[2].0, 30.0), frame(SAID[3].1, 30.0))];
    let only = ["C1".to_string()];
    let got = word_edges(&st, "s1", &asked, Some(&only), None, &dir).await;
    assert_eq!(got.unwrap(), asked);
}
