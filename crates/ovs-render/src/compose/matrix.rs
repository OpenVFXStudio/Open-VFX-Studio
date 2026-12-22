//! The output's one colour space: BT.709, limited range, tagged. Every chunk of a render and every frame preview is
//! composited in it, whatever it shows (scenes alone used to come out in BT.601 without a tag, so colours shifted where
//! chunks met; ARCHITECTURE.md, "The output's colour space", in Open-VFX-Studio-dev).
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use ovs_project::AssetKind;

use super::resolve::{Layer, LayerSource};

/// Marks a picture that is BT.709 already as such (all four tags; no pixel changes).
pub const TAG: &str = ovs_media::TAG_709;

/// Converts whatever comes to the picture the output is made of. Named, or ffmpeg makes YUV out of RGB in BT.601.
pub const TO_YUV: &str = "format=pix_fmts=yuv420p:color_spaces=bt709:color_ranges=tv";

/// [`TO_YUV`] for a picture with a transparent ground.
const TO_YUVA: &str = "format=pix_fmts=yuva420p:color_spaces=bt709:color_ranges=tv";

/// What the picture so far is kept in, `clear` with its transparency.
pub fn to_yuv(clear: bool) -> &'static str {
    if clear { TO_YUVA } else { TO_YUV }
}

/// Ends the options of every overlay onto the picture so far. ffmpeg's overlay works on bands of rows side by side; on a
/// picture with transparency and half-size colours it reads the row below a band, which another band may have finished
/// already, and now and then the colours of four rows come out paler (seen 2026-12-22: blue 34 levels off). So there it takes one.
pub fn overlay_threads(clear: bool) -> &'static str {
    if clear { ":threads=1" } else { "" }
}

/// Turns a YUV source without a colour tag into RGB as BT.709 (ffmpeg takes every untagged one for BT.601). The scaler
/// itself, straight before the `format=rgba` it serves: a `setparams` here marks nothing, as ffmpeg puts its own
/// conversion ahead of the whole chain when the input is read from a start time.
pub const READ_AS_709: &str = ovs_media::READ_AS_709;

/// Goes before every `format` that may turn YUV into RGB: a layer's picture, the picture so far, a still.
pub const READ: &str = ovs_media::READ;

/// The clips' own files among `layers` whose picture is HD YUV without a colour tag
/// ([`ovs_media::Probe::untagged_hd`]). A file is probed once while it does not change; one that cannot be probed
/// counts as tagged (whatever reads it next says what is wrong with it).
pub async fn untagged_hd<'a>(layers: impl IntoIterator<Item = &'a Layer>) -> HashSet<String> {
    let files: HashSet<&str> = layers
        .into_iter()
        .filter_map(|l| match &l.source {
            LayerSource::File {
                file,
                asset_kind: AssetKind::Video,
                ..
            } => Some(file.as_str()),
            _ => None,
        })
        .collect();
    let asked = futures::future::join_all(
        files
            .into_iter()
            .map(|f| async move { is_untagged_hd(f).await.then(|| f.to_string()) }),
    )
    .await;
    asked.into_iter().flatten().collect()
}

async fn is_untagged_hd(file: &str) -> bool {
    /// By file, size and time.
    static KNOWN: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    // Few at once: a long project names hundreds of files.
    static PLACES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    let known = || KNOWN.lock().unwrap_or_else(|p| p.into_inner());
    let Some(stamp) = crate::scene::file_stamp(Path::new(file)) else {
        return false;
    };
    let key = format!("{file}|{stamp}");
    if let Some(yes) = known().as_ref().and_then(|m| m.get(&key).copied()) {
        return yes;
    }
    let _place = PLACES.acquire().await;
    let Ok(p) = ovs_media::probe(Path::new(file)).await else {
        return false;
    };
    known()
        .get_or_insert_with(HashMap::new)
        .insert(key, p.untagged_hd);
    p.untagged_hd
}
