//! The beats of a music clip on its timeline: found once per file (`ovs_media::beats`, kept in `cache/sound/`), then put
//! through the clip's place and speed.
use std::path::Path;

use ovs_media::{Beats, find_beats, with_temp_output};
use ovs_project::ClipItem;

use crate::scene::{RenderError, sha};
use crate::speed_media::{bad, made_or_cached, stamp};

/// The beats of `src`, in seconds into it.
pub async fn beats_of(src: &Path, project_dir: &Path) -> Result<Beats, RenderError> {
    let dir = project_dir.join("cache").join("sound");
    let file = dir.join(format!(
        "{}.json",
        sha(&[b"beats-2", stamp(src)?.as_bytes()])
    ));
    if let Ok(b) = tokio::fs::read(&file).await
        && let Ok(p) = serde_json::from_slice(&b)
    {
        return Ok(p);
    }
    tokio::fs::create_dir_all(&dir).await?;
    let found = find_beats(src, &dir).await?;
    let json = serde_json::to_vec(&found).map_err(|e| bad(e.to_string()))?;
    let made = with_temp_output(&file, |tmp| async move {
        tokio::fs::write(tmp, json).await?;
        Ok::<_, ovs_media::MediaError>(())
    })
    .await;
    made_or_cached(&file, made).await?;
    Ok(found)
}

/// The timeline frames at which clip `c` plays `beats`, in order (the studio's `beatFrames`, sound/beats.ts).
pub fn beat_frames(c: &ClipItem, beats: &[f64], fps: f64) -> Vec<i64> {
    let map = c.speed_map().and_then(|m| m.try_prepare().ok());
    let mut out: Vec<i64> = beats
        .iter()
        .map(|s| (s * fps).round() as i64)
        .filter(|f| (c.r#in..c.out).contains(f))
        .filter_map(|f| match &map {
            Some(m) => m.timeline_of_key(c.len(), f),
            None => Some(f - c.r#in),
        })
        .map(|t| c.start + t)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}
