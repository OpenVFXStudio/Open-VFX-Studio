//! H.265 encoders: a Mac's own, else a graphics card's only. Our ffmpeg has none in software (libx265 is GPL), so a PC
//! without such a card is not offered H.265.
use std::collections::HashSet;
use std::future::Future;

use tokio::sync::Mutex;

use crate::bin::{ffmpeg_path, os, run};
use crate::encoders::{listed_encoders, makes_size, software_only, to_try};
use crate::{MediaError, Result, RunOpts};

/// In preference order. ffmpeg lists the first only on a Mac, and none of the others there.
pub const HEVC_CANDIDATES: [&str; 4] = ["hevc_videotoolbox", "hevc_nvenc", "hevc_qsv", "hevc_amf"];

static CACHE: Mutex<Option<String>> = Mutex::const_new(None);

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

/// The H.265 encoder to use on this PC, `NoHevcEncoder` when no card has one. Asked once; a failure is not kept.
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
            let args = [
                "-hide_banner",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=256x256:r=30:d=0.2",
                "-frames:v",
                "1",
                "-c:v",
                enc.as_str(),
                "-f",
                "null",
                "-",
            ]
            .map(os);
            run(&ffmpeg, &args, RunOpts::default()).await.is_ok()
        }
    };
    let enc = first_working(names, works)
        .await
        .ok_or(MediaError::NoHevcEncoder)?;
    *guard = Some(enc.clone());
    Ok(enc)
}

/// The H.265 encoder for pictures of `width` × `height`. Only a card makes H.265, so a size this one refuses is
/// `HevcTooSmall`.
pub async fn hevc_for(width: u32, height: u32) -> Result<String> {
    let enc = detect_hevc().await?;
    let makes = makes_size(&enc, width, height).await;
    if_made(enc, makes, width, height)
}

fn if_made(enc: String, makes: bool, width: u32, height: u32) -> Result<String> {
    match makes {
        true => Ok(enc),
        false => Err(MediaError::HevcTooSmall { width, height }),
    }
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
    async fn the_first_card_that_works_is_taken_and_none_is_none() {
        let all = HEVC_CANDIDATES;
        let (got, tried) = picked(&all, &all, false).await;
        assert_eq!(got.as_deref(), Some("hevc_videotoolbox"));
        assert_eq!(tried, ["hevc_videotoolbox"], "the others are not tried");
        // On Windows ffmpeg does not list a Mac's.
        let (got, tried) = picked(&["hevc_nvenc", "hevc_qsv", "hevc_amf"], &all, false).await;
        assert_eq!(got.as_deref(), Some("hevc_nvenc"));
        assert_eq!(tried, ["hevc_nvenc"]);
        let (got, _) = picked(&all, &["hevc_amf"], false).await;
        assert_eq!(got.as_deref(), Some("hevc_amf"));
        let (got, tried) = picked(&all, &[], false).await;
        assert_eq!((got, tried.len()), (None, 4));
        let (got, tried) = picked(&["hevc_amf"], &all, false).await;
        assert_eq!(got.as_deref(), Some("hevc_amf"));
        assert_eq!(tried, ["hevc_amf"], "one that is not in ffmpeg is skipped");
    }

    #[tokio::test]
    async fn software_only_never_tries_the_card() {
        let cards = ["hevc_nvenc", "hevc_qsv", "hevc_amf"];
        let (got, tried) = picked(&cards, &cards, true).await;
        assert_eq!((got, tried.len()), (None, 0));
        // A Mac's is the system's, not a card's.
        let mac = ["hevc_videotoolbox"];
        let (got, _) = picked(&mac, &mac, true).await;
        assert_eq!(got.as_deref(), Some("hevc_videotoolbox"));
    }

    #[test]
    fn a_size_the_card_refuses_is_said_with_the_way_out() {
        let enc = || "hevc_nvenc".to_string();
        assert_eq!(if_made(enc(), true, 1920, 1080).unwrap(), "hevc_nvenc");
        let no = if_made(enc(), false, 64, 36).unwrap_err().to_string();
        assert_eq!(
            no,
            "64x36 is too small for H.265 on this PC's graphics card; export as h264 instead"
        );
    }

    #[test]
    fn only_a_cards_encoders() {
        assert!(HEVC_CANDIDATES.iter().all(|c| c.starts_with("hevc_")));
    }
}
