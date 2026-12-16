//! Media jobs finishing at the same time (thumbnails and waveform of one video) must both land in the asset's meta.
use crate::common;

use std::time::Duration;

use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_media_results_for_one_asset_at_once_both_land() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let svc = core.handle().service().clone();
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    let dir = svc.dir().unwrap_or(dir);

    // Each result reads the asset's meta, takes a while, then writes it back: the second must see the first.
    let (s1, d1) = (svc.clone(), dir.clone());
    let a = std::thread::spawn(move || {
        s1.update_asset(&d1, "av", |a| {
            std::thread::sleep(Duration::from_millis(150));
            let mut m = a.meta.clone();
            m.insert("thumbs".into(), json!("cache/thumbs/av.jpg"));
            json!({ "meta": m })
        })
    });
    std::thread::sleep(Duration::from_millis(30));
    let (s2, d2) = (svc.clone(), dir.clone());
    let b = std::thread::spawn(move || {
        s2.update_asset(&d2, "av", |a| {
            let mut m = a.meta.clone();
            m.insert("waveform".into(), json!("cache/waveforms/av.json"));
            json!({ "meta": m })
        })
    });
    a.join().unwrap();
    b.join().unwrap();

    let p = core.get("/api/project").await.json();
    let meta = &p["project"]["assets"]["av"]["meta"];
    assert_eq!(meta["thumbs"], json!("cache/thumbs/av.jpg"), "{meta}");
    assert_eq!(meta["waveform"], json!("cache/waveforms/av.json"), "{meta}");
}
