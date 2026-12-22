//! Songs with cover art, in projects from an OVS that took the cover for a video (`ovs_media::probe` leaves it out now):
//! the song was a video of 90000 frames a second without a preview. It becomes a sound as its project opens. Its clips stay
//! where they are: a sound on a video track is heard and shows nothing, there as on a sound track.
use std::sync::Arc;

use ovs_media::MediaKind;
use ovs_project::{Asset, AssetKind};
use serde_json::{Map, Value, json};

use crate::import::resolve;
use crate::proxy_colour;
use crate::service::ProjectService;

/// Whether the asset is one: ffprobe gives a cover the rate of its clock.
pub(crate) fn is_cover(a: &Asset) -> bool {
    a.kind == AssetKind::Video && a.src_fps == Some(90_000.0) && a.role.is_none()
}

/// What `a` has as a sound, and no more.
fn as_sound(a: &Asset) -> Value {
    let mut meta: Map<String, Value> = a.meta.clone();
    for k in ["thumbs", "proxyHeight", "proxyFps", proxy_colour::FIELD] {
        meta.remove(k);
    }
    json!({ "kind": "audio", "srcFps": null, "width": null, "height": null, "vfr": false, "proxy": null, "alpha": null,
        "meta": meta })
}

/// Looks at the open project's songs that were taken for videos, and makes them sounds. One whose file is not there now
/// stays; finding it (media_library.rs) puts it right.
pub fn put_right(svc: &Arc<ProjectService>) {
    let Ok((dir, state)) = svc.require() else {
        return;
    };
    let covers: Vec<Asset> = (state.project.assets.values())
        .filter(|a| is_cover(a))
        .cloned()
        .collect();
    if covers.is_empty() {
        return;
    }
    let svc = Arc::downgrade(svc);
    tokio::spawn(async move {
        for was in covers {
            let sound = ovs_media::probe(&resolve(&dir, &was.path))
                .await
                .is_ok_and(|p| p.kind == MediaKind::Audio);
            let Some(svc) = svc.upgrade().filter(|_| sound) else {
                continue;
            };
            svc.update_asset(&dir, &was.id, |a| {
                if is_cover(a) && a.path == was.path {
                    as_sound(a)
                } else {
                    Value::Null
                }
            });
        }
    });
}
