//! The output's one colour space: BT.709, limited range, tagged. Every chunk of a render and every frame preview is
//! composited in it, whatever it shows (scenes alone used to come out in BT.601 without a tag, so colours shifted where
//! chunks met; ARCHITECTURE.md, "The output's colour space", in Open-VFX-Studio-dev).
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use ovs_media::Colours;
use ovs_project::AssetKind;

use super::resolve::{Layer, LayerSource};
use crate::RenderError;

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

/// How a clip's picture is read, where that is not simply [`READ`]: the filters before `format=rgba`
/// ([`Colours::read`]) by the file it is read from.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub own_file: String,
    pub proxy: String,
    /// Its reversed intermediate ([`crate::speed_media::reversed_file`]).
    pub reversed: String,
    /// Where its pictures end, in seconds, when that is well before the file does ([`pictures_until`]): the last one is
    /// held from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<f64>,
    /// Its pixels are not square: the picture is made as wide or high as it is shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oblong: bool,
    /// Where it stands still, when its pictures may come unevenly ([`ovs_media::Probe::sparse`]) and it is read itself, not
    /// its proxy.
    #[serde(skip)]
    pub stills: Option<Arc<ovs_media::Stills>>,
}

/// How the clips among `layers` are read, by their own file: those that are not in it, with [`READ`]. One that cannot be
/// probed is not (whatever reads it next says what is wrong with it). `use_proxies`: a clip that has a proxy is read there.
pub async fn readings<'a>(
    layers: impl IntoIterator<Item = &'a Layer>,
    use_proxies: bool,
) -> Result<HashMap<String, Reading>, RenderError> {
    let layers: Vec<&Layer> = layers.into_iter().collect();
    let masked: std::collections::HashSet<&str> = (layers.iter())
        .filter(|l| l.mask.is_some())
        .filter_map(|l| match &l.source {
            LayerSource::File { file, .. } => Some(file.as_str()),
            _ => None,
        })
        .collect();
    let masked = &masked;
    let files: HashMap<&str, Option<&str>> = (layers.iter())
        .filter_map(|l| match &l.source {
            LayerSource::File {
                file,
                proxy,
                asset_kind: AssetKind::Video,
                ..
            } => Some((file.as_str(), proxy.as_deref().filter(|p| !p.is_empty()))),
            _ => None,
        })
        .collect();
    let asked = futures::future::join_all(files.into_iter().map(|(file, proxy)| async move {
        let own = colours(Path::new(file)).await;
        // The proxy of an HDR clip is BT.709, except one made before OVS converted them: that one says that it is HDR.
        let of_proxy = match (own, proxy) {
            (Colours::Hdr(_), Some(p)) => colours(Path::new(p)).await,
            _ => own,
        };
        // What a mask keeps of the last picture is held from its very end: the mask has no more pictures either.
        let until = if masked.contains(file) {
            let p = seen(Path::new(file)).await;
            p.and_then(|p| p.pictures_end.filter(|end| p.duration_sec - end > 0.001))
        } else {
            pictures_until(Path::new(file)).await
        };
        let seen = seen(Path::new(file)).await;
        let oblong = seen.as_ref().is_some_and(|p| p.pixel_shape != 1.0);
        let itself = !(use_proxies && proxy.is_some());
        let stills = match seen {
            Some(p) if p.sparse && itself => Some(ovs_media::stills(Path::new(file)).await),
            _ => None,
        };
        (file, own, of_proxy, until, oblong, stills.transpose())
    }))
    .await;
    let mut out = HashMap::new();
    for (file, own, of_proxy, until, oblong, stills) in asked {
        let stills = stills?;
        if own != Colours::Said || until.is_some() || oblong || stills.is_some() {
            let reading = Reading {
                own_file: own.read(None)?,
                proxy: of_proxy.read(None)?,
                // Made with the conversion.
                reversed: if own == Colours::Said {
                    READ.into()
                } else {
                    READ_AS_709.into()
                },
                until,
                oblong,
                stills,
            };
            out.insert(file.to_string(), reading);
        }
    }
    Ok(out)
}

/// The colours of the video `file`.
pub async fn colours(file: &Path) -> Colours {
    seen(file).await.map_or(Colours::Said, |p| p.colours())
}

/// Where the pictures of the video `file` end, in seconds, when a read at the file's end would not find the last of them
/// any more ([`ovs_media::grid_lead`]): its sound goes on that much longer.
pub async fn pictures_until(file: &Path) -> Option<f64> {
    let p = seen(file).await?;
    p.pictures_end.filter(|end| p.duration_sec - end > 0.2)
}

/// What the probe of the video `file` says. It is probed once while it does not change.
async fn seen(file: &Path) -> Option<ovs_media::Probe> {
    /// By file, size and time.
    static KNOWN: Mutex<Option<HashMap<String, ovs_media::Probe>>> = Mutex::new(None);
    // Few at once: a long project names hundreds of files.
    static PLACES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    let known = || KNOWN.lock().unwrap_or_else(|p| p.into_inner());
    let stamp = crate::scene::file_stamp(file)?;
    let key = format!("{}|{stamp}", file.display());
    if let Some(p) = known().as_ref().and_then(|m| m.get(&key).cloned()) {
        return Some(p);
    }
    let _place = PLACES.acquire().await;
    let p = ovs_media::probe(file).await.ok()?;
    known()
        .get_or_insert_with(HashMap::new)
        .insert(key, p.clone());
    Some(p)
}
