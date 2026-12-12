//! Loudness measurement (what an agent's level_audio sets clip volumes from): a whole file or a clip's span.
//! Needs ffmpeg (OVS_FFMPEG or PATH); without it the tests print a skip reason and return.

use ovs_media::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "ovs-loud-{}-{}",
        std::process::id(),
        fastrand::u32(..)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

/// A 3 s 440 Hz tone peaking at `db` dBFS (with a short burst at `burst_db` in the middle when given), as a 48 kHz wav.
async fn tone(path: &Path, db: f64, burst_db: Option<f64>) {
    // Amplitude as an expression: the tone at `db`, the burst (when given) at `burst_db` for 5 ms at 1.4 s.
    let base = 10f64.powf(db / 20.0);
    let amp = match burst_db {
        Some(b) => format!("if(between(t,1.4,1.405),{},{base})", 10f64.powf(b / 20.0)),
        None => format!("{base}"),
    };
    let filter = format!("aevalsrc='{amp}*sin(2*PI*440*t)':s=48000:d=3");
    let args: Vec<OsString> = [
        "-y",
        "-hide_banner",
        "-f",
        "lavfi",
        "-i",
        &filter,
        "-c:a",
        "pcm_s16le",
    ]
    .iter()
    .map(OsString::from)
    .chain([path.as_os_str().to_owned()])
    .collect();
    run(&ffmpeg_path().unwrap(), &args, RunOpts::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_tone_20_db_quieter_measures_20_db_lower_with_its_peak() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let (loud, quiet) = (tmp("loud.wav"), tmp("quiet.wav"));
    tone(&loud, -6.0, None).await;
    tone(&quiet, -26.0, None).await;
    let (l, q) = (
        measure_loudness(&loud).await.unwrap(),
        measure_loudness(&quiet).await.unwrap(),
    );
    assert!(
        ((l.integrated - q.integrated) - 20.0).abs() < 0.5,
        "{l:?} {q:?}"
    );
    assert!((l.true_peak - -6.0).abs() < 0.6, "{l:?}");
}

#[tokio::test]
async fn a_span_measures_only_its_part_and_silence_reads_minus_70() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    // Quiet for 1.4 s, a loud click, quiet again: a span before the click does not hear it.
    let p = tmp("click.wav");
    tone(&p, -30.0, Some(-6.0)).await;
    let all = measure_loudness(&p).await.unwrap();
    let early = measure_loudness_span(&p, Some((0.2, 1.0))).await.unwrap();
    assert!(all.true_peak > -8.0, "{all:?}");
    assert!(early.true_peak < -28.0, "{early:?}");
    let s = tmp("silence.wav");
    let args: Vec<OsString> = [
        "-y",
        "-hide_banner",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=48000:cl=mono",
        "-t",
        "2",
        "-c:a",
        "pcm_s16le",
    ]
    .iter()
    .map(OsString::from)
    .chain([s.as_os_str().to_owned()])
    .collect();
    run(&ffmpeg_path().unwrap(), &args, RunOpts::default())
        .await
        .unwrap();
    assert!(measure_loudness(&s).await.unwrap().integrated <= -69.0);
}
