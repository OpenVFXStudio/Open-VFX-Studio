//! The loudness pass of an export: what is equally soft in the mix stays equally soft, peaks stay under -1 dBTP, and the
//! loudness asked for is met or said to be missed. Needs ffmpeg (OVS_FFMPEG or PATH).
use std::path::Path;

use ovs_media::{Loudness, measure_loudness, measure_loudness_span};
use ovs_render::ExportLoudness;

use crate::render_timeline::{
    TempDir, audio_track, clip, ffmpeg_make, prerequisites, render_wav, sound_asset, sound_built,
};

const SEC: i64 = 24;

/// The sound of `filter` exported: the file it was, the file it became, and what the render says of its loudness.
async fn exported(filter: &str) -> (TempDir, [std::path::PathBuf; 2], Option<ExportLoudness>) {
    prerequisites().await;
    let tmp = TempDir::new();
    let file = tmp.0.join("소리 source.wav");
    let sound = ["-f", "lavfi", "-i", filter, "-ac", "2", "-c:a", "pcm_f32le"];
    ffmpeg_make(&sound, &file).await;
    let asset = sound_asset("a", &file.to_string_lossy().replace('\\', "/"), SEC);
    let mut b = sound_built(tmp, vec![asset], vec![]);
    let track = audio_track("s", vec![clip("c", 0, "a", SEC * 30)]);
    b.seq_mut().tracks.push(track);
    let r = render_wav(&b, &b.project_dir.join("결과.wav"), 60.0).await;
    (b.tmp, [file, r.out_file.clone()], r.loudness)
}

async fn over(file: &Path, from: f64, sec: f64) -> f64 {
    let l = measure_loudness_span(file, Some((from, sec))).await;
    l.unwrap().integrated
}

/// Syllables of noise with sharp peaks, a tenth of the level at both ends: a steady gain alone would lift the peaks over
/// the ceiling.
#[tokio::test(flavor = "multi_thread")]
async fn two_parts_as_soft_as_each_other_stay_so() {
    let filter = "anoisesrc=color=pink:seed=3:r=48000:a=0.5:d=24,volume='(if(between(t,8,14),0.35,0.05))*(0.25+0.75*pow(abs(sin(2*PI*2*t)),4))*if(lt(mod(t,0.5),0.004),4,1)':eval=frame:precision=double,asetnsamples=128";
    let (_tmp, [was, is], said) = exported(filter).await;
    let mut gains = vec![];
    for (from, sec) in [(1.0, 6.0), (9.0, 4.0), (17.0, 6.0)] {
        gains.push(over(&is, from, sec).await - over(&was, from, sec).await);
    }
    let Loudness {
        integrated,
        true_peak,
    } = measure_loudness(&is).await.unwrap();
    println!("{gains:?} dB, {integrated} LUFS, {true_peak} dBTP");
    assert!((gains[0] - gains[2]).abs() < 0.3, "{gains:?}");
    assert!((gains[0] - gains[1]).abs() < 0.6, "{gains:?}");
    assert!((integrated + 14.0).abs() < 0.4, "{integrated}");
    assert!(true_peak < -0.9, "{true_peak}");
    let said = said.expect("told"); // answer
    assert_eq!(said.target, -14.0); // answer
    assert!((said.lufs - integrated).abs() < 0.15, "{said:?}"); // answer
}

/// Sharp clicks over next to nothing: to be as loud as asked, the limiter would have to flatten them.
#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_made_as_loud_is_not_and_the_answer_says_so() {
    let filter = "aevalsrc='0.004*sin(2*PI*300*t)+if(lt(mod(t,0.4),0.001),0.5*sin(2*PI*1000*t),0)':s=48000:d=24";
    let (_tmp, [was, is], said) = exported(filter).await;
    let mix = measure_loudness(&was).await.unwrap();
    let made = measure_loudness(&is).await.unwrap();
    println!("{mix:?} -> {made:?}, {said:?}");
    assert!(made.true_peak < -0.9, "{made:?}");
    // What is under the clicks got the gain: the peaks were lifted by no more than the ceiling and six.
    let soft = |f: &Path| {
        let [s, _] = crate::sound::both_sides(f);
        s[96_000 + 9_600..96_000 + 14_400]
            .iter()
            .fold(0f32, |m, v| m.max(v.abs()))
    };
    let gain = 20.0 * f64::from(soft(&is) / soft(&was)).log10();
    assert!(gain < -1.0 + 6.0 - mix.true_peak + 0.5, "{gain}");
    let said = said.expect("told"); // answer
    assert!((said.lufs - made.integrated).abs() < 0.15, "{said:?}"); // answer
    assert!(said.lufs < -15.0, "{said:?}"); // answer
}

/// Room for a steady gain: the export is the mix, louder.
#[tokio::test(flavor = "multi_thread")]
async fn a_mix_with_room_only_gets_louder() {
    let filter = "aevalsrc='(0.02+0.02*lt(mod(t,8),4))*sin(2*PI*1000*t)':s=48000:d=24";
    let (_tmp, [was, is], said) = exported(filter).await;
    let made = measure_loudness(&is).await.unwrap();
    assert!((made.integrated + 14.0).abs() < 0.15, "{made:?}");
    let ([a, _], [b, _]) = (
        crate::sound::both_sides(&was),
        crate::sound::both_sides(&is),
    );
    let gain = b[1012] / a[1012];
    let off = (a.iter().zip(&b)).fold(0f32, |m, (a, b)| m.max((a * gain - b).abs()));
    assert!(off < 2e-3, "{off}");
    assert!((said.unwrap().lufs + 14.0).abs() < 0.01); // answer
}
