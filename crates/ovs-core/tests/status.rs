//! `GET /api/status`: what OVS is doing and for how long (spec: agent chains).
use crate::common;

use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn status_says_who_is_editing_and_what_the_lanes_hold() {
    let core = Core::boot().await;
    core.with_project().await;
    let s = core.get("/api/status").await.json();
    assert!(s["stopped"].is_null(), "{s}");
    assert_eq!(s["editing"], json!([]));
    assert_eq!(s["lanes"]["gpu"]["running"], json!([]));
    assert_eq!(s["lanes"]["chain"]["queued"], json!([]));
    assert_eq!(s["chains"], json!([]));
    assert_eq!(s["freeInSec"], 0.0);
    core.post(
        "/api/runs",
        json!({ "actor": agent(), "description": "Cut" }),
    )
    .await;
    core.post("/api/agent-work/stop", json!({})).await;
    let s = core.get("/api/status").await.json();
    assert_eq!(s["stopped"]["by"], "user");
}

/// What this PC is using right now (the Jobs tab's "This PC" box; agents read it in get_status): CPU, RAM, and the
/// GPU when there is one OVS can read.
#[tokio::test(flavor = "multi_thread")]
async fn usage_reports_cpu_ram_and_the_gpu_if_any() {
    let core = Core::boot().await;
    let u = core.get("/api/system/usage").await;
    assert_eq!(u.status, 200, "{}", u.text());
    let u = u.json();
    let cpu = u["cpu"]["percent"].as_f64().unwrap();
    assert!((0.0..=100.0).contains(&cpu), "{u}");
    assert!(u["ram"]["totalGb"].as_f64().unwrap() > 0.5, "{u}");
    assert!(u["ram"]["usedGb"].as_f64().unwrap() > 0.0, "{u}");
    let gpu = &u["gpu"];
    if cfg!(target_os = "macos") {
        // A Mac's GPU works in the RAM: there is no memory of its own to tell of. A Mac without one (a virtual one) has none.
        assert!(gpu.is_null() || gpu["name"].is_string(), "{u}");
        assert!(gpu.get("vramTotalGb").is_none(), "{u}");
    } else {
        assert!(
            gpu.is_null() || gpu["vramTotalGb"].as_f64().unwrap() > 0.0,
            "{u}"
        );
    }
    core.with_project().await;
    let s = core.get("/api/status").await.json();
    assert!(s["usage"]["ram"]["totalGb"].is_number(), "{s}");
}

#[test]
fn reads_nvidia_smi_usage() {
    let g =
        ovs_core::usage::parse_nvidia_usage("45, 12345, 32607, NVIDIA GeForce RTX 5090\n").unwrap();
    assert_eq!(g.name, "NVIDIA GeForce RTX 5090");
    assert_eq!(g.percent, 45.0);
    assert!(
        (g.vram_used_gb - 12.06).abs() < 0.01 && (g.vram_total_gb - 31.84).abs() < 0.01,
        "{g:?}"
    );
    assert!(ovs_core::usage::parse_nvidia_usage("").is_none());
    assert!(ovs_core::usage::parse_nvidia_usage("[N/A], 1, 2, X").is_none());
}

#[test]
fn reads_what_macos_says_of_its_gpu() {
    // `ioreg -r -d 1 -w 0 -c IOAccelerator` on a MacBook Pro (macOS 27.3), shortened.
    let out = r#"+-o AGXAcceleratorG13X  <class AGXAcceleratorG13X, id 0x100000a5c, registered, matched, active, busy 0 (16218 ms), retain 79>
    {
      "PerformanceStatistics" = {"In use system memory (driver)"=0,"Alloc system memory"=2417311744,"Tiler Utilization %"=8,"Renderer Utilization %"=76,"Device Utilization %"=91,"In use system memory"=146554880}
      "model" = "Apple M1 Pro"
      "gpu-core-count" = 16
    }
"#;
    assert_eq!(
        ovs_core::usage::parse_mac_usage(out),
        Some(("Apple M1 Pro".to_string(), 91.0))
    );
    assert_eq!(ovs_core::usage::parse_mac_usage(""), None);
    assert_eq!(
        ovs_core::usage::parse_mac_usage("\"model\" = \"Apple M1 Pro\"\n"),
        None
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn status_says_the_engine_is_not_running_when_no_model_was_used() {
    let core = Core::boot().await;
    let s = core.get("/api/status").await.json();
    assert_eq!(s["engine"], json!({"running": false, "parts": []}), "{s}");
}
