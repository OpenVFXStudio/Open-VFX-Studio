//! H.265 encoders: the graphics card's when it has one, else libkvazaar (BSD), which our ffmpeg always has. Never
//! libx265 (LGPL build).
use std::collections::HashSet;
use std::future::Future;

use tokio::sync::Mutex;

use crate::bin::{ffmpeg_path, os, run};
use crate::encoders::listed_encoders;
use crate::{MediaError, Result, RunOpts};

/// In preference order.
pub const HEVC_CANDIDATES: [&str; 4] = ["hevc_nvenc", "hevc_qsv", "hevc_amf", "libkvazaar"];

/// libkvazaar's own parameters without the quality. `cpuid=0` turns off its hand-written AVX code, which crashes in
/// Windows builds made with GCC (a stack that is not aligned; seen 2026-12-22 in the build of 2026-12-06).
pub const KVAZAAR_PARAMS: &str = "cpuid=0,preset=veryfast";

static CACHE: Mutex<Option<String>> = Mutex::const_new(None);

/// `OVS_ENCODERS=software`: leave the graphics card alone (a driver that fails, tests).
pub(crate) fn software_only() -> bool {
    std::env::var("OVS_ENCODERS").is_ok_and(|v| v.eq_ignore_ascii_case("software"))
}

/// The candidates to try, in order: those ffmpeg lists, and only software ones (`lib…`) when asked.
pub(crate) fn to_try<'a>(
    candidates: &[&'a str],
    listed: impl Fn(&str) -> bool,
    software: bool,
) -> Vec<&'a str> {
    candidates
        .iter()
        .copied()
        .filter(|c| listed(c) && (!software || c.starts_with("lib")))
        .collect()
}

/// The first of `names` that `works` on this PC: one that is listed may still have no card or driver. The rest are
/// not tried.
async fn first_working<F, Fut>(names: Vec<&str>, works: F) -> Option<String>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = bool>,
{
    for n in names {
        if works(n.to_string()).await {
            return Some(n.to_string());
        }
    }
    None
}

/// The H.265 encoder to use on this PC. Asked once; a failure is not kept.
pub async fn detect_hevc() -> Result<String> {
    let mut guard = CACHE.lock().await;
    if let Some(e) = guard.as_ref() {
        return Ok(e.clone());
    }
    let ffmpeg = ffmpeg_path()?;
    let listed: HashSet<String> = listed_encoders(&ffmpeg).await?;
    let names = to_try(&HEVC_CANDIDATES, |c| listed.contains(c), software_only());
    let works = |enc: String| {
        let ffmpeg = ffmpeg.clone();
        async move {
            let mut args: Vec<_> = [
                "-hide_banner",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=256x256:r=30:d=0.2",
                "-frames:v",
                "1",
                "-c:v",
                enc.as_str(),
            ]
            .map(os)
            .to_vec();
            if enc == "libkvazaar" {
                args.extend(["-kvazaar-params", KVAZAAR_PARAMS].map(os));
            }
            args.extend(["-f", "null", "-"].map(os));
            run(&ffmpeg, &args, RunOpts::default()).await.is_ok()
        }
    };
    let enc = first_working(names, works)
        .await
        .ok_or(MediaError::NoEncoder)?;
    *guard = Some(enc.clone());
    Ok(enc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    async fn picked(
        listed: &[&str],
        working: &[&str],
        software: bool,
    ) -> (Option<String>, Vec<String>) {
        let tried = StdMutex::new(vec![]);
        let names = to_try(&HEVC_CANDIDATES, |c| listed.contains(&c), software);
        let got = first_working(names, |e| {
            tried.lock().unwrap().push(e.clone());
            let ok = working.contains(&e.as_str());
            async move { ok }
        })
        .await;
        (got, tried.into_inner().unwrap())
    }

    /// No encoder of a graphics card is run here: what works is given.
    #[tokio::test]
    async fn the_cards_encoder_is_taken_when_it_works_else_the_software_one() {
        let all = HEVC_CANDIDATES;
        let (got, tried) = picked(&all, &all, false).await;
        assert_eq!(got.as_deref(), Some("hevc_nvenc"));
        assert_eq!(tried, ["hevc_nvenc"], "the others are not tried");
        let (got, _) = picked(&all, &["hevc_amf", "libkvazaar"], false).await;
        assert_eq!(got.as_deref(), Some("hevc_amf"));
        let (got, tried) = picked(&all, &["libkvazaar"], false).await;
        assert_eq!(got.as_deref(), Some("libkvazaar"));
        assert_eq!(tried, all);
    }

    #[tokio::test]
    async fn software_only_never_tries_the_card_and_an_unlisted_one_is_skipped() {
        let (got, tried) = picked(&HEVC_CANDIDATES, &HEVC_CANDIDATES, true).await;
        assert_eq!(got.as_deref(), Some("libkvazaar"));
        assert_eq!(tried, ["libkvazaar"]);
        let (got, tried) = picked(&["hevc_qsv"], &HEVC_CANDIDATES, false).await;
        assert_eq!((got.as_deref(), tried.len()), (Some("hevc_qsv"), 1));
        assert_eq!(picked(&[], &HEVC_CANDIDATES, false).await.0, None);
    }

    #[test]
    fn never_libx265() {
        assert!(!HEVC_CANDIDATES.contains(&"libx265"));
    }
}
