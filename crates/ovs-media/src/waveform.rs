use crate::atomic::TempGuard;
use crate::bin::{ffmpeg_path, os, run};
use crate::sound_place::KEEP_PLACE;
use crate::{Result, RunOpts, with_temp_output};
use std::ffi::OsString;
use std::io::Read;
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

/// What a waveform made with the sound in its place ([`KEEP_PLACE`]) starts with; older ones have no version.
const HEAD: &str = r#"{"rate":100,"v":2,"#;
const OLD_HEAD: &str = r#"{"rate":100,"peaks"#;

/// Whether the waveform `file` is from before version 2: that of a sound that starts late has it too early. Blocking.
pub fn is_old_waveform(file: &Path) -> bool {
    let mut head = [0; OLD_HEAD.len()];
    std::fs::File::open(file).is_ok_and(|mut f| f.read_exact(&mut head).is_ok())
        && head == *OLD_HEAD.as_bytes()
}

/// Calls an old waveform one of version 2: its sound starts with its file, so making it again gives the same. Blocking.
pub fn mark_waveform(file: &Path) -> std::io::Result<()> {
    let text = std::fs::read_to_string(file)?;
    let Some(rest) = text.strip_prefix(r#"{"rate":100,"#) else {
        return Ok(());
    };
    ovs_disk::write_whole(file, format!("{HEAD}{rest}"))
}

/// `{"rate":100,"v":2,"peaks":[...]}` with JS-style numbers (`0`, not `0.0`).
fn to_json(peaks: &[f64]) -> String {
    let body: Vec<String> = peaks.iter().map(|p| crate::js_num(*p)).collect();
    format!("{HEAD}\"peaks\":[{}]}}", body.join(","))
}

/// Writes `{ rate: 100, v: 2, peaks }` JSON: max |sample| (0..1) per 10 ms of mono 8 kHz audio.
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
    // Removed when this ends, also by a cancel.
    let _guard = TempGuard::new(raw.clone());
    let args: Vec<OsString> = vec![
        os("-y"),
        os("-hide_banner"),
        os("-i"),
        src.as_os_str().to_owned(),
        os("-vn"),
        os("-af"),
        os(KEEP_PLACE),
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
            r#"{"rate":100,"v":2,"peaks":[0.5,0,1]}"#
        );
    }

    #[test]
    fn an_old_waveform_is_known_and_marked() {
        let f = std::env::temp_dir().join(format!("ovs-wave-{}.json", std::process::id()));
        std::fs::write(&f, r#"{"rate":100,"peaks":[0.5,0,1]}"#).unwrap();
        assert!(is_old_waveform(&f));
        mark_waveform(&f).unwrap();
        assert!(!is_old_waveform(&f));
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            to_json(&[0.5, 0.0, 1.0])
        );
        std::fs::remove_file(&f).unwrap();
        assert!(!is_old_waveform(&f), "one that is not there is not old");
    }
}
