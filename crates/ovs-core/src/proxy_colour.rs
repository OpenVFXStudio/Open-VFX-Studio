//! Proxies made before every one was BT.709 with its tags whole (`ovs_media::make_proxy`): the preview shows their colours
//! differently from the render. Each is made again when the preview next plays it, one at a time, after the work the user
//! started, and only then: opening a project queues none. The old one plays until its new one is written.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use ovs_project::{Asset, AssetKind};

use crate::import::{queue_proxy_job, queue_thumbs_job, resolve};
use crate::service::ProjectService;

/// The asset's `meta` field that says its proxy's colours.
pub const FIELD: &str = "proxyColour";
/// What a proxy made now has there. Those with "bt709" alone were made before HDR clips were converted.
pub const NOW: &str = "bt709-2";

/// Whether the proxy of `a` has the colours one made now has.
pub(crate) fn is_now(a: &Asset) -> bool {
    a.meta.get(FIELD).is_some_and(|c| c == NOW)
}

/// How often to look whether the user's own work is done.
const LOOK: Duration = Duration::from_millis(500);
/// The longest wait for one proxy, before the next is made all the same.
const MOST: Duration = Duration::from_secs(3600);

/// The proxies waiting to be made again.
#[derive(Default)]
pub struct OldColours(Mutex<Waiting>);

#[derive(Default)]
struct Waiting {
    /// The project they are of.
    dir: PathBuf,
    /// Every asset asked about since that project opened: each is looked at once.
    asked: HashSet<String>,
    /// The last one asked for is made first: it is what the user looks at.
    next: Vec<String>,
    at_work: bool,
}

impl OldColours {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The preview plays the proxy of `asset`, of the open project in `dir`. Cheap: asked with every piece of a file.
pub fn played(svc: &Arc<ProjectService>, dir: &Path, asset: &Asset) {
    let proxy = asset.proxy.as_deref().unwrap_or_default();
    if asset.kind != AssetKind::Video || proxy.is_empty() || is_now(asset) {
        return;
    }
    let mut w = svc.old_colours().lock();
    if w.dir != dir {
        w.dir = dir.to_path_buf();
        w.asked.clear();
        w.next.clear();
    }
    if !w.asked.insert(asset.id.clone()) {
        return;
    }
    w.next.push(asset.id.clone());
    if !std::mem::replace(&mut w.at_work, true) {
        tokio::spawn(work(Arc::downgrade(svc)));
    }
}

async fn work(svc: Weak<ProjectService>) {
    loop {
        let (dir, asset) = {
            let Some(s) = svc.upgrade() else { return };
            let mut w = s.old_colours().lock();
            let Some(asset) = w.next.pop() else {
                w.at_work = false;
                return;
            };
            (w.dir.clone(), asset)
        };
        make_again(&svc, &dir, &asset).await;
    }
}

/// Makes the proxy again when it is an old one and its source is there, and waits until it is done.
async fn make_again(svc: &Weak<ProjectService>, dir: &Path, id: &str) {
    let svc = loop {
        let Some(s) = svc.upgrade() else { return };
        // A render, a model or an import goes first: they share the lane.
        if !s.jobs().list().iter().any(|j| j.gpu && j.state.is_live()) {
            break s;
        }
        drop(s);
        tokio::time::sleep(LOOK).await;
    };
    let old = |svc: &ProjectService| {
        let (open, state) = svc.require().ok()?;
        let a = state.project.assets.get(id)?.clone();
        (open == dir && !is_now(&a)).then_some((state, a))
    };
    let Some((_, asset)) = old(&svc) else { return };
    let Some(proxy) = asset.proxy.as_deref().filter(|p| !p.is_empty()) else {
        return;
    };
    // Without its source the old one is all there is; one that says BT.709 is right already, unless its source is HDR.
    let (Ok(made), Ok(source)) = (
        ovs_media::probe(&resolve(dir, proxy)).await,
        ovs_media::probe(&resolve(dir, &asset.path)).await,
    ) else {
        return;
    };
    if made.says_709 && source.hdr.is_none() {
        return;
    }
    let Some((state, asset)) = old(&svc) else {
        return;
    };
    let p = &state.project;
    let job = queue_proxy_job(&svc, dir, p.fps, p.height, &asset, true);
    if source.hdr.is_some() {
        // Its pictures in the media list and on the clip are as old.
        queue_thumbs_job(&svc, dir, &asset);
    }
    let jobs = svc.jobs().clone();
    drop(svc);
    jobs.ended(&[job.id], MOST).await;
}
