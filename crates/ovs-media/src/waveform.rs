use crate::bin::{ffmpeg_path, os, run};
use crate::{Result, RunOpts, with_temp_output};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const RATE: u32 = 8000;
const PEAKS_PER_SEC: u32 = 100;
const WINDOW: usize = (RATE / PEAKS_PER_SEC) as usize; // 80 samples = 10 ms

/// Max |sample| (0..1, 4 decimals) per 10 ms window of mono s16le audio.
fn peaks(raw: &[u8]) -> Vec<f64> {
    let (pairs, _) = raw.as_chunks::<2>();
    let samples: Vec<i16> = pairs.iter().map(|b| i16::from_le_bytes(*b)).collect();
    samples
        .chunks(WINDOW)
        .map(|w| {
            let max = w
                .iter()
                .map(|s| i32::from(*s).unsigned_abs())
                .max()
                .unwrap_or(0);
            ((f64::from(max) / 32768.0 * 1e4).round() / 1e4).min(1.0)
        })
        .collect()
}

/// `{"rate":100,"peaks":[...]}` with JS-style numbers (`0`, not `0.0`).
fn to_json(peaks: &[f64]) -> String {
    let body: Vec<String> = peaks.iter().map(|p| crate::js_num(*p)).collect();
    format!(
        "{{\"rate\":{PEAKS_PER_SEC},\"peaks\":[{}]}}",
        body.join(",")
    )
}

/// Writes `{ rate: 100, peaks }` JSON: max |sample| (0..1) per 10 ms of mono 8 kHz audio.
pub async fn make_waveform(src: &Path, dest: &Path) -> Result<()> {
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let mut raw: OsString = dest.as_os_str().to_owned();
    raw.push(format!(
        ".{}-{:08x}.raw",
        std::process::id(),
        fastrand::u32(..)
    ));
    let raw = PathBuf::from(raw);
    let result = async {
        let args: Vec<OsString> = vec![
            os("-y"),
            os("-hide_banner"),
            os("-i"),
            src.as_os_str().to_owned(),
            os("-vn"),
            os("-ac"),
            os("1"),
            os("-ar"),
            os(RATE.to_string()),
            os("-f"),
            os("s16le"),
            raw.as_os_str().to_owned(),
        ];
        run(&ffmpeg_path()?, &args, RunOpts::default()).await?;
        let buf = tokio::fs::read(&raw).await?;
        let json = to_json(&peaks(&buf));
        with_temp_output(
            dest,
            |tmp| async move { Ok(tokio::fs::write(tmp, json).await?) },
        )
        .await
    }
    .await;
    let _ = tokio::fs::remove_file(&raw).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_window_and_round() {
        let mut raw = Vec::new();
        for i in 0..160i16 {
            raw.extend_from_slice(&(if i == 5 { -16384i16 } else { 0 }).to_le_bytes());
        }
        raw.extend_from_slice(&i16::MIN.to_le_bytes());
        assert_eq!(peaks(&raw), vec![0.5, 0.0, 1.0]);
        assert_eq!(
            to_json(&[0.5, 0.0, 1.0]),
            r#"{"rate":100,"peaks":[0.5,0,1]}"#
        );
    }
}
