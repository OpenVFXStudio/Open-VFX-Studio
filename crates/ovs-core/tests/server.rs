//! Port of `packages/core/test/server.test.ts` (runs and undo go through `POST /api/runs`, `/api/runs/:id/end` and
//! `/api/undo`). The ffmpeg/Chrome cases live in `media_ffmpeg.rs`.
use crate::common;

use std::time::{Duration, Instant};

use common::*;
use ovs_core::routes::scene_page::inject_scene_page;
use ovs_project::{Actor, ActorKind};
use serde_json::{Value, json};

fn actor_of(v: &Value) -> Actor {
    serde_json::from_value(v.clone()).unwrap()
}

// --- core server: auth, session and binding ----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn rejects_a_missing_or_bad_token_with_401() {
    let core = Core::boot().await;
    assert_eq!(core.raw("GET", "/api/health", &[], None).await.status, 401);
    assert_eq!(
        core.raw(
            "GET",
            "/api/health",
            &[("authorization", "Bearer nope")],
            None
        )
        .await
        .status,
        401
    );
    assert_eq!(core.raw("GET", "/media/x.txt", &[], None).await.status, 401);
    let nowhere = core.raw("GET", "/nowhere", &[], None).await;
    assert_eq!(nowhere.status, 401);
    assert_eq!(nowhere.json()["error"]["code"], "Unauthorized");
    // deny-by-default also covers a wrong method on a known path
    assert_eq!(core.raw("POST", "/api/health", &[], None).await.status, 401);
    let ok = core.get("/api/health").await;
    assert_eq!(ok.status, 200);
    assert_eq!(ok.json()["ok"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn decides_auth_on_the_matched_route_percent_encoded_paths_need_the_token_too() {
    let core = Core::boot().await;
    let dir = core.tmp.path().join("p");
    assert_eq!(
        core.raw("GET", "/%61pi/health", &[], None).await.status,
        401
    );
    let body = json!({ "dir": dir, "name": "x" });
    assert_eq!(
        core.raw("POST", "/%61pi/project/create", &[], Some(&body))
            .await
            .status,
        401
    );
    assert!(!dir.join("project.json").exists());
    assert_eq!(
        core.raw("GET", "/%6dedia/project.json", &[], None)
            .await
            .status,
        401
    );
    assert_eq!(
        core.raw("GET", "/%61pi/events", &[], None).await.status,
        401
    );
    let bearer = format!("Bearer {}", core.token);
    assert_eq!(
        core.raw("GET", "/%61pi/health", &[("authorization", &bearer)], None)
            .await
            .status,
        200
    );
    assert_eq!(core.ws("/%61pi/events").await.err(), Some(401));
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_a_foreign_host_header_dns_rebinding_with_421() {
    let core = Core::boot().await;
    let bearer = format!("Bearer {}", core.token);
    let evil = format!("evil.example:{}", core.port);
    let local = format!("localhost:{}", core.port);
    let r = core
        .raw(
            "GET",
            "/api/health",
            &[("authorization", &bearer), ("host", &evil)],
            None,
        )
        .await;
    assert_eq!(r.status, 421);
    assert_eq!(r.json()["error"]["code"], "BadHost");
    assert_eq!(
        core.raw(
            "GET",
            "/api/health",
            &[("authorization", &bearer), ("host", "127.0.0.1:1")],
            None
        )
        .await
        .status,
        421
    );
    assert_eq!(
        core.raw(
            "GET",
            "/api/health",
            &[("authorization", &bearer), ("host", &local)],
            None
        )
        .await
        .status,
        200
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn separates_the_api_token_and_the_media_token_r25() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    std::fs::write(dir.join("m.txt"), "media").unwrap();
    let hex64 = |s: &str| {
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    };
    assert!(hex64(&core.media_token));
    assert_ne!(core.media_token, core.token);
    let s = core.get("/api/session").await;
    assert_eq!(s.json(), json!({ "mediaToken": core.media_token }));
    let bearer = format!("Bearer {}", core.token);
    let media_bearer = format!("Bearer {}", core.media_token);
    // API token never works on /media (header or query); media token never works on /api.
    assert_eq!(
        core.raw("GET", "/media/m.txt", &[("authorization", &bearer)], None)
            .await
            .status,
        401
    );
    assert_eq!(
        core.raw(
            "GET",
            &format!("/media/m.txt?token={}", core.token),
            &[],
            None
        )
        .await
        .status,
        401
    );
    assert_eq!(
        core.raw("GET", &format!("/media/m.txt?mt={}", core.token), &[], None)
            .await
            .status,
        401
    );
    assert_eq!(
        core.raw(
            "GET",
            "/api/health",
            &[("authorization", &media_bearer)],
            None
        )
        .await
        .status,
        401
    );
    assert_eq!(
        core.raw(
            "GET",
            &format!("/api/health?mt={}", core.media_token),
            &[],
            None
        )
        .await
        .status,
        401
    );
    assert_eq!(
        core.raw(
            "GET",
            &format!("/api/health?token={}", core.token),
            &[],
            None
        )
        .await
        .status,
        401
    );
    let ok = core
        .raw(
            "GET",
            &format!("/media/m.txt?mt={}", core.media_token),
            &[],
            None,
        )
        .await;
    assert_eq!(ok.status, 200);
    assert_eq!(ok.text(), "media");
    assert_eq!(
        ok.header("set-cookie").unwrap(),
        format!(
            "ovs_media={}; Path=/media; HttpOnly; SameSite=Strict",
            core.media_token
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn binds_127_0_0_1_only_and_writes_removes_the_session_file() {
    let mut core = Core::boot().await;
    // Only the loopback address answers: the port is not bound on other interfaces.
    assert!(core.token.len() == 64 && core.token.bytes().all(|c| c.is_ascii_hexdigit()));
    let file = core.home.path().join("session.json");
    let s: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        s,
        json!({ "port": core.port, "token": core.token, "pid": std::process::id(), "version": ovs_core::VERSION })
    );
    // `version` is also on /api/health (additive; clients reuse only a core of their own version).
    assert_eq!(
        core.get("/api/health").await.json()["version"],
        ovs_core::VERSION
    );
    let wildcard = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([0, 0, 0, 0], core.port)),
        Duration::from_millis(300),
    );
    // On every OS 0.0.0.0 as a destination means "this host", which reaches 127.0.0.1 too; the real check is that a
    // non-loopback interface address does not answer.
    drop(wildcard);
    if let Some(ip) = non_loopback_ip() {
        let r = std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from((ip, core.port)),
            Duration::from_millis(500),
        );
        assert!(r.is_err(), "the core answered on {ip}");
    }
    core.close().await;
    assert!(!file.exists());
}

/// A local non-loopback IPv4 address of this machine (found via a UDP "connect", which sends nothing).
fn non_loopback_ip() -> Option<std::net::Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_a_ws_client_without_the_token() {
    let core = Core::boot().await;
    assert_eq!(core.ws("/api/events?token=bad").await.err(), Some(401));
    assert_eq!(core.ws("/api/events").await.err(), Some(401));
    assert_eq!(
        core.ws(&format!("/api/events?mt={}", core.media_token))
            .await
            .err(),
        Some(401)
    );
    assert!(
        core.ws(&format!("/api/events?token={}", core.token))
            .await
            .is_ok()
    );
}

// --- core server: ops, conflicts and events ----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn adds_a_clip_a_stale_second_actor_gets_409_stale_version_and_the_first_edit_remains() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let add = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "c1", 0, 30)] }),
        )
        .await;
    assert_eq!(add.status, 200);
    assert_eq!(add.json()["touched"], json!({ "c1": 1 }));
    let mv = json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 60, "expect": 1 });
    assert_eq!(
        core.post("/api/ops", json!({ "actor": human(), "ops": [mv] }))
            .await
            .status,
        200
    );
    let stale_op =
        json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 300, "expect": 1 });
    let stale = core
        .post("/api/ops", json!({ "actor": agent(), "ops": [stale_op] }))
        .await;
    assert_eq!(stale.status, 409);
    assert_eq!(stale.json()["error"]["code"], "StaleVersion");
    assert_eq!(stale.json()["error"]["item"], "c1");
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let item = items_of(&s).into_iter().find(|i| i["id"] == "c1").unwrap();
    assert_eq!(item["start"], 60);
    assert_eq!(item["version"], 2);
}

/// Pro editor stage 1: tracks and markers are moved, set and removed from outside, and a track's fields survive a read
/// of part of the sequence and an undo.
#[tokio::test(flavor = "multi_thread")]
async fn track_and_marker_ops_are_public_and_keep_every_field() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let ops = async |ops: Value| {
        let r = core
            .post("/api/ops", json!({ "actor": human(), "ops": ops }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    };
    ops(json!([
        { "op": "setTrack", "sequence": seq, "track": v1, "patch": { "name": "Host", "solo": true, "ripple": false, "height": 60, "color": "#112233", "group": "Talk" } },
        { "op": "moveTrack", "sequence": seq, "track": v1, "index": 1 },
        { "op": "addMarker", "sequence": seq, "marker": { "id": "m", "at": 0, "label": "x", "kind": "marker", "color": "#00ff00" } },
        { "op": "setMarker", "sequence": seq, "marker": "m", "patch": { "at": 4 } },
    ]))
    .await;
    let whole = core.get(&format!("/api/sequence/{seq}")).await.json();
    let part = core
        .get(&format!("/api/sequence/{seq}?start=0&end=1"))
        .await
        .json();
    for s in [&whole, &part] {
        let t = &s["tracks"][1];
        assert_eq!(t["id"], v1);
        for (k, v) in [
            ("name", json!("Host")),
            ("solo", json!(true)),
            ("ripple", json!(false)),
            ("height", json!(60)),
            ("color", json!("#112233")),
            ("group", json!("Talk")),
        ] {
            assert_eq!(t[k], v, "{k}");
        }
        assert_eq!(s["markers"][0]["color"], "#00ff00");
        assert_eq!(s["markers"][0]["at"], 4);
    }
    let r = ops(json!([{ "op": "removeTrack", "sequence": seq, "track": v1 }, { "op": "removeMarker", "sequence": seq, "marker": "m" }])).await;
    let undone = core
        .post("/api/undo", json!({ "entryId": r["entryId"] }))
        .await;
    assert_eq!(undone.status, 200, "{}", undone.json());
    let back = core.get(&format!("/api/sequence/{seq}")).await.json();
    assert_eq!(back["tracks"][1]["group"], "Talk");
    assert_eq!(back["tracks"][1]["id"], v1);
    assert_eq!(back["markers"], whole["markers"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_internal_ops_r15_and_the_internal_index_field_r19_with_400_invalid() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let bad = [
        json!({ "op": "restoreItems", "items": [] }),
        json!({ "op": "addTrack", "sequence": seq, "kind": "video", "name": "V2", "after": v1 }),
        json!({ "op": "moveTrack", "sequence": seq, "track": v1, "index": 1, "before": "x" }),
        json!({ "op": "removeComment", "sequence": seq, "comment": "c" }),
        json!({ "op": "removeAsset", "asset": "av" }),
        json!({ "op": "removeSequence", "sequence": seq }),
        json!({ "op": "addTrack", "sequence": seq, "kind": "video", "name": "V2", "index": 0 }),
        json!({ "op": "addMarker", "sequence": seq, "marker": { "at": 0, "label": "x", "kind": "marker" }, "index": 0 }),
    ];
    for op in bad {
        let r = core
            .post("/api/ops", json!({ "actor": human(), "ops": [op] }))
            .await;
        assert_eq!(r.status, 400, "{op}");
        assert_eq!(r.json()["error"]["code"], "Invalid");
    }
    let t = json!({ "op": "addTrack", "sequence": seq, "kind": "video", "name": "V2" });
    assert_eq!(
        core.post("/api/ops", json!({ "actor": human(), "ops": [t] }))
            .await
            .status,
        200
    );
    assert_eq!(
        core.post(
            "/api/ops",
            json!({ "actor": { "kind": "robot", "name": "x" }, "ops": [] })
        )
        .await
        .status,
        400
    );
    assert_eq!(
        core.post("/api/ops", json!({ "actor": human(), "ops": "nope" }))
            .await
            .status,
        400
    );
    // P9: a bad id is an op-level failure: 409 Invalid naming the id rule.
    let bad_id = clip_op(&seq, &v1, "..\\..\\x", 0, 30);
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [bad_id] }))
        .await;
    assert_eq!(r.status, 409);
    assert_eq!(r.json()["error"]["code"], "Invalid");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("ids must be 1-64 characters")
    );
    // Malformed JSON is 400 Invalid too.
    let bearer = format!("Bearer {}", core.token);
    let junk = http(
        core.port,
        "POST",
        "/api/ops",
        &[("authorization", &bearer)],
        Some(b"{nope"),
    )
    .await;
    assert_eq!(junk.status, 400);
    assert_eq!(junk.json()["error"]["code"], "Invalid");
}

#[tokio::test(flavor = "multi_thread")]
async fn broadcasts_the_ops_event_over_ws() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let mut ws = core.events().await;
    core.post(
        "/api/ops",
        json!({ "actor": agent(), "ops": [clip_op(&seq, &v1, "w1", 0, 30)] }),
    )
    .await;
    let m = ws.wait_for(|m| m["type"] == "ops").await;
    assert_eq!(m["actor"], agent());
    assert_eq!(m["touched"], json!({ "w1": 1 }));
    assert_eq!(m["ops"][0]["op"], "addItem");
}

/// Live check L3: a clip added without an id (as `add_clip` sends it) gets its id once, in the core; the event, the
/// reply and the history carry it, so the studio replaying the event makes the same clip (and a redo too).
#[tokio::test(flavor = "multi_thread")]
async fn ops_without_ids_are_broadcast_with_the_ids_the_core_made() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let mut ws = core.events().await;
    let mut op = clip_op(&seq, &v1, "x", 0, 30);
    op["item"].as_object_mut().unwrap().remove("id");
    let r = core
        .post("/api/ops", json!({ "actor": agent(), "ops": [op] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let made = items_of(&core.get(&format!("/api/sequence/{seq}")).await.json())[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let m = ws.wait_for(|m| m["type"] == "ops").await;
    assert_eq!(m["ops"][0]["item"]["id"], made.as_str(), "{m}");
    assert_eq!(
        r.json()["ops"][0]["item"]["id"],
        made.as_str(),
        "{}",
        r.text()
    );
    let h = core.get("/api/history").await.json();
    let last = h["entries"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["ops"][0]["item"]["id"], made.as_str(), "{last}");
}

#[tokio::test(flavor = "multi_thread")]
async fn i6_history_events_carry_the_new_entry_summary_get_api_history_summary_1_has_no_ops_undo_sends_changed_entries()
 {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let mut ws = core.events().await;
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "hx", 0, 30)] }),
        )
        .await
        .json();
    let entry_id = r["entryId"].as_str().unwrap().to_string();
    let ev = ws.wait_for(|m| m["type"] == "history").await;
    assert_eq!(ev["entries"].as_array().unwrap().len(), 1);
    assert_eq!(ev["entries"][0]["id"], entry_id.as_str());
    assert_eq!(ev["entries"][0]["actor"], human());
    assert_eq!(ev["entries"][0]["undone"], false);
    assert!(ev["entries"][0].get("ops").is_none());
    let sum = core.get("/api/history?summary=1").await.json();
    let entries = sum["entries"].as_array().unwrap();
    assert_eq!(entries.last().unwrap()["id"], entry_id.as_str());
    assert!(
        entries
            .iter()
            .all(|e| e.get("ops").is_none() && e.get("inverse").is_none())
    );
    let full = core.get("/api/history").await.json();
    assert_eq!(
        full["entries"].as_array().unwrap().last().unwrap()["ops"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let u = core
        .post(
            "/api/undo",
            json!({ "entryId": entry_id, "actor": human() }),
        )
        .await;
    assert_eq!(u.status, 200, "{}", u.text());
    let ev = ws.wait_for(|m| m["type"] == "history").await;
    let es = ev["entries"].as_array().unwrap();
    assert!(
        es.iter()
            .any(|e| e["id"] == entry_id.as_str() && e["undone"] == true)
    );
    assert!(
        es.iter()
            .any(|e| e["undoOf"]["entryId"] == entry_id.as_str())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn i6_get_api_jobs_id_returns_one_job_404_for_unknown() {
    let core = Core::boot().await;
    let jobs = core.handle().service().jobs().clone();
    let job = jobs.add(ovs_core::JobSpec::new("x", "x", false, |_| async {
        Ok(json!(42))
    }));
    for _ in 0..100 {
        if jobs.get(&job.id).unwrap().state == ovs_core::JobState::Done {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let r = core.get(&format!("/api/jobs/{}", job.id)).await;
    assert_eq!(r.status, 200);
    let j = r.json();
    assert_eq!(j["id"], job.id.as_str());
    assert_eq!(j["state"], "done");
    assert_eq!(j["result"], 42);
    let missing = core.get("/api/jobs/nope").await;
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["error"]["code"], "NotFound");
    assert_eq!(
        core.post("/api/jobs/nope/cancel", json!({})).await.status,
        404
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn i6_saves_append_to_history_history_jsonl_instead_of_rewriting_it() {
    let core = Core::boot().await;
    let (dir, seq, v1) = core.with_project().await;
    core.handle().service().flush().await.unwrap();
    let file = dir.join("history").join("history.jsonl");
    let before = std::fs::read_to_string(&file).unwrap();
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "ap", 0, 30)] }),
    )
    .await;
    core.handle().service().flush().await.unwrap();
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(after.starts_with(&before));
    assert_eq!(after[before.len()..].trim().split('\n').count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn echoes_client_batch_id_in_the_response_and_the_ws_ops_event_r29_and_bounds_its_length() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let mut ws = core.events().await;
    let r = core
        .post("/api/ops", json!({ "actor": human(), "clientBatchId": "b-1", "ops": [clip_op(&seq, &v1, "e1", 0, 30)] }))
        .await;
    assert_eq!(r.json()["clientBatchId"], "b-1");
    let ev = ws.wait_for(|m| m["type"] == "ops").await;
    assert_eq!(ev["clientBatchId"], "b-1");
    let plain = core
        .post(
            "/api/ops",
            json!({ "actor": agent(), "ops": [clip_op(&seq, &v1, "e2", 100, 30)] }),
        )
        .await;
    let ev2 = ws.wait_for(|m| m["type"] == "ops").await;
    assert!(ev2.get("clientBatchId").is_none());
    assert_eq!(ev2["rev"], plain.json()["rev"]);
    let long = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "clientBatchId": "x".repeat(65), "ops": [] }),
        )
        .await;
    assert_eq!(long.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn carries_a_monotonic_project_revision_in_responses_and_ws_events_r30() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let mut ws = core.events().await;
    let r0 = core.get("/api/project").await.json()["rev"]
        .as_u64()
        .unwrap();
    assert_eq!(
        core.get(&format!("/api/sequence/{seq}")).await.json()["rev"],
        r0
    );
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "r1", 0, 30)] }),
    )
    .await;
    assert_eq!(core.get("/api/project").await.json()["rev"], r0 + 1);
    core.post(
        "/api/ops",
        json!({ "actor": agent(), "ops": [clip_op(&seq, &v1, "r2", 100, 30)] }),
    )
    .await;
    // a rejected batch does not consume a revision
    let bad = json!({ "op": "moveItem", "sequence": seq, "item": "r1", "start": 5, "expect": 99 });
    assert_eq!(
        core.post("/api/ops", json!({ "actor": agent(), "ops": [bad] }))
            .await
            .status,
        409
    );
    assert_eq!(
        core.get(&format!("/api/sequence/{seq}")).await.json()["rev"],
        r0 + 2
    );
    let hist = core.get("/api/history").await.json();
    let entry = hist["entries"].as_array().unwrap().last().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let u = core.post("/api/undo", json!({ "entryId": entry })).await;
    assert_eq!(u.status, 200, "{}", u.text());
    assert_eq!(core.get("/api/project").await.json()["rev"], r0 + 3);
    let revs: Vec<Value> = ws
        .collect(300)
        .await
        .into_iter()
        .filter(|m| m["type"] == "ops")
        .map(|m| m["rev"].clone())
        .collect();
    assert_eq!(revs, vec![json!(r0 + 1), json!(r0 + 2), json!(r0 + 3)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn post_api_ops_replies_with_the_batch_rev_and_opening_a_project_broadcasts_a_project_event_r30()
 {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let mut ws = core.events().await;
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "p1", 0, 30)] }),
        )
        .await
        .json();
    assert_eq!(r["rev"], core.get("/api/project").await.json()["rev"]);
    let dir = core.get("/api/health").await.json()["project"].clone();
    core.post("/api/project/open", json!({ "dir": dir })).await;
    let ev = ws.wait_for(|m| m["type"] == "project").await;
    assert_eq!(ev["rev"], core.get("/api/project").await.json()["rev"]);
    assert_eq!(ev["rev"].as_u64().unwrap(), r["rev"].as_u64().unwrap() + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn get_api_sequence_returns_only_items_intersecting_the_range_fast_on_a_5_000_item_track() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let ops: Vec<Value> = (0..5000)
        .map(|i| clip_op(&seq, &v1, &format!("k{i}"), i * 20, 20))
        .collect();
    assert_eq!(
        core.post("/api/ops", json!({ "actor": human(), "ops": ops }))
            .await
            .status,
        200
    );
    let t0 = Instant::now();
    let s = core
        .get(&format!("/api/sequence/{seq}?start=0&end=300"))
        .await;
    let ms = t0.elapsed().as_millis();
    assert_eq!(s.status, 200);
    let ids = ids_of(&s.json());
    assert_eq!(ids, (0..15).map(|i| format!("k{i}")).collect::<Vec<_>>());
    assert!(ms < 100, "{ms} ms");
    let mid = core
        .get(&format!("/api/sequence/{seq}?start=1010&end=1030"))
        .await
        .json();
    assert_eq!(ids_of(&mid), vec!["k50", "k51"]);
    assert_eq!(core.get("/api/sequence/nope").await.status, 404);
    assert_eq!(
        core.get(&format!("/api/sequence/{seq}?start=-1"))
            .await
            .status,
        400
    );
}

// --- core server: runs, undo, locks, history, saving ---------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn undoes_a_run_with_a_conflict_nothing_is_applied_unless_forced() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let run = core
        .post(
            "/api/runs",
            json!({ "actor": agent(), "description": "two clips" }),
        )
        .await;
    assert_eq!(run.status, 200, "{}", run.text());
    let run_id = run.json()["id"].as_str().unwrap().to_string();
    assert_eq!(run.json()["actor"], agent());
    assert_eq!(run.json()["description"], "two clips");
    assert!(run.json()["endedAt"].is_null());
    for (id, at) in [("r1", 0), ("r2", 100)] {
        let r = core
            .post("/api/ops", json!({ "actor": agent(), "runId": run_id, "ops": [clip_op(&seq, &v1, id, at, 30)] }))
            .await;
        assert_eq!(r.status, 200);
    }
    let ended = core
        .post(&format!("/api/runs/{run_id}/end"), json!({}))
        .await;
    assert_eq!(ended.status, 200);
    assert!(!ended.json()["endedAt"].is_null());
    let mv = json!({ "op": "moveItem", "sequence": seq, "item": "r2", "start": 200, "expect": 1 });
    assert_eq!(
        core.post("/api/ops", json!({ "actor": human(), "ops": [mv] }))
            .await
            .status,
        200
    );
    let blocked = core.post("/api/undo", json!({ "runId": run_id })).await;
    assert_eq!(blocked.status, 200);
    assert_eq!(blocked.json(), json!({ "undone": 0, "conflicts": ["r2"] }));
    assert_eq!(
        ids_of(&core.get(&format!("/api/sequence/{seq}")).await.json()),
        vec!["r1", "r2"]
    );
    let forced = core
        .post("/api/undo", json!({ "runId": run_id, "force": true }))
        .await;
    assert_eq!(forced.json(), json!({ "undone": 1, "conflicts": ["r2"] }));
    assert_eq!(
        ids_of(&core.get(&format!("/api/sequence/{seq}")).await.json()),
        vec!["r2"]
    );
    let h = core.get("/api/history").await.json();
    let last = h["entries"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["description"], "Undo: two clips");
    assert_eq!(last["undoOf"], json!({ "runId": run_id }));
    assert!(
        h["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["runId"] == run_id.as_str())
            .all(|e| e["undone"] == true)
    );
    assert!(!h["runs"][0]["endedAt"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_ops_for_an_ended_run_or_a_run_of_another_actor() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let run = core
        .post("/api/runs", json!({ "actor": agent(), "description": "r" }))
        .await
        .json();
    let run_id = run["id"].as_str().unwrap().to_string();
    let other = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "runId": run_id, "ops": [clip_op(&seq, &v1, "x1", 0, 30)] }),
        )
        .await;
    assert_eq!(other.status, 409);
    assert_eq!(other.json()["error"]["code"], "Invalid");
    let ok = core
        .post(
            "/api/ops",
            json!({ "actor": agent(), "runId": run_id, "ops": [clip_op(&seq, &v1, "x1", 0, 30)] }),
        )
        .await;
    assert_eq!(ok.status, 200);
    let end = core
        .post(&format!("/api/runs/{run_id}/end"), json!({}))
        .await;
    assert_eq!(end.status, 200);
    let ended = core
        .post("/api/ops", json!({ "actor": agent(), "runId": run_id, "ops": [clip_op(&seq, &v1, "x2", 100, 30)] }))
        .await;
    assert_eq!(ended.status, 409);
    assert_eq!(ended.json()["error"]["code"], "Invalid");
    assert_eq!(
        ids_of(&core.get(&format!("/api/sequence/{seq}")).await.json()),
        vec!["x1"]
    );
    let unknown = core
        .post(
            "/api/ops",
            json!({ "actor": agent(), "runId": "rnope", "ops": [] }),
        )
        .await;
    assert_eq!(unknown.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn undoes_a_single_entry_by_entry_id() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "e1", 0, 30)] }),
        )
        .await
        .json();
    let u = core
        .post("/api/undo", json!({ "entryId": r["entryId"] }))
        .await;
    assert_eq!(u.json(), json!({ "undone": 1, "conflicts": [] }));
    assert!(items_of(&core.get(&format!("/api/sequence/{seq}")).await.json()).is_empty());
    let e = core.post("/api/undo", json!({ "entryId": "hnope" })).await;
    assert_eq!(e.status, 404);
    assert_eq!(e.json()["error"]["code"], "NotFound");
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_and_undo_validate_their_bodies() {
    let core = Core::boot().await;
    core.with_project().await;
    let both = core
        .post("/api/undo", json!({ "runId": "a", "entryId": "b" }))
        .await;
    assert_eq!(both.status, 400);
    assert_eq!(
        both.json()["error"]["message"],
        "body: give exactly one of runId or entryId"
    );
    assert_eq!(core.post("/api/undo", json!({})).await.status, 400);
    assert_eq!(
        core.post("/api/undo", json!({ "runId": "rnope" }))
            .await
            .status,
        404
    );
    assert_eq!(
        core.post("/api/runs", json!({ "description": "x" }))
            .await
            .json()["error"]["message"],
        "actor: Required"
    );
    assert_eq!(
        core.post("/api/runs/rnope/end", json!({})).await.status,
        404
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn locks_reject_other_actors_until_released() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    core.post(
        "/api/ops",
        json!({ "actor": agent(), "ops": [clip_op(&seq, &v1, "l1", 0, 30)] }),
    )
    .await;
    let lock = core
        .post("/api/locks", json!({ "item": "l1", "actor": human() }))
        .await;
    assert_eq!(lock.status, 200);
    assert_eq!(lock.json()["item"], "l1");
    assert_eq!(lock.json()["actor"], human());
    assert!(lock.json()["expiresAt"].is_number());
    assert_eq!(
        core.get("/api/locks").await.json()["locks"][0]["item"],
        "l1"
    );
    let other = core
        .post("/api/locks", json!({ "item": "l1", "actor": agent() }))
        .await;
    assert_eq!(other.status, 409);
    assert_eq!(other.json()["error"]["code"], "Locked");
    let mv = json!({ "op": "moveItem", "sequence": seq, "item": "l1", "start": 90 });
    let moved = core
        .post("/api/ops", json!({ "actor": agent(), "ops": [mv.clone()] }))
        .await;
    assert_eq!(moved.status, 409);
    assert_eq!(moved.json()["error"]["code"], "Locked");
    assert_eq!(moved.json()["error"]["item"], "l1");
    assert_eq!(
        core.api("DELETE", "/api/locks/l1", Some(json!({ "actor": agent() })))
            .await
            .status,
        409
    );
    assert_eq!(
        core.api("DELETE", "/api/locks/l1", Some(json!({ "actor": human() })))
            .await
            .status,
        200
    );
    assert_eq!(
        core.post("/api/ops", json!({ "actor": agent(), "ops": [mv] }))
            .await
            .status,
        200
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn saves_dirty_files_debounced_and_flushes_on_close() {
    let mut core = Core::boot().await;
    let (dir, seq, v1) = core.with_project().await;
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "s1", 0, 30)] }),
    )
    .await;
    let seq_file = dir.join("sequences").join(format!("{seq}.json"));
    assert!(
        !std::fs::read_to_string(&seq_file)
            .unwrap()
            .contains("\"s1\"")
    );
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        std::fs::read_to_string(&seq_file)
            .unwrap()
            .contains("\"s1\"")
    );
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "s2", 100, 30)] }),
    )
    .await;
    core.close().await;
    assert!(
        std::fs::read_to_string(&seq_file)
            .unwrap()
            .contains("\"s2\"")
    );
    assert!(
        std::fs::read_to_string(dir.join("history").join("history.jsonl"))
            .unwrap()
            .contains("\"s2\"")
    );
    let p: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("project.json")).unwrap()).unwrap();
    assert_eq!(p["assets"]["av"]["id"], "av");
}

#[tokio::test(flavor = "multi_thread")]
async fn reopens_a_saved_project() {
    let core = Core::boot().await;
    let (dir, seq, v1) = core.with_project().await;
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "o1", 0, 30)] }),
    )
    .await;
    let open = core.post("/api/project/open", json!({ "dir": dir })).await;
    assert_eq!(open.status, 200);
    assert_eq!(open.json()["dir"], dir.to_string_lossy().as_ref());
    assert_eq!(
        ids_of(&core.get(&format!("/api/sequence/{seq}")).await.json()),
        vec!["o1"]
    );
    assert_eq!(
        core.get("/api/history").await.json()["entries"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let again = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "again" }),
        )
        .await;
    assert_eq!(again.status, 409);
    assert_eq!(again.json()["error"]["code"], "Exists");
    let missing = core
        .post(
            "/api/project/open",
            json!({ "dir": format!("{}-missing", dir.display()) }),
        )
        .await;
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["error"]["code"], "NotFound");
    assert_eq!(core.post("/api/project/open", json!({})).await.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_a_request_that_needs_a_project_with_400_no_project_and_starts_with_a_project() {
    let core = Core::boot().await;
    let r = core.get("/api/project").await;
    assert_eq!(r.status, 400);
    assert_eq!(r.json()["error"]["code"], "NoProject");
    assert_eq!(core.get("/api/health").await.json()["project"], Value::Null);
    let (dir, _, _) = core.with_project().await;
    core.handle().service().flush().await.unwrap();
    let with = Core::boot_with(Boot {
        studio_dist: None,
        project_dir: Some(dir.clone()),
        ..Default::default()
    })
    .await;
    assert_eq!(
        with.get("/api/health").await.json()["project"],
        dir.to_string_lossy().as_ref()
    );
    assert_eq!(
        with.get("/api/project").await.json()["project"]["name"],
        "Test"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn project_service_locks_expire_after_10_s_without_renewal() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};
    let now = Arc::new(AtomicI64::new(1_000));
    let n = now.clone();
    let mut opts = ovs_core::ServiceOpts::new(ovs_core::resolve_scene_runtime());
    opts.now = Some(Arc::new(move || n.load(Ordering::SeqCst)));
    let svc = ovs_core::ProjectService::new(ovs_core::EventBus::new(), opts);
    let tmp = Tmp::new("ovs-locks-");
    svc.create(&tmp.path().join("p"), "x", Default::default())
        .await
        .unwrap();
    let (h, a) = (actor_of(&human()), actor_of(&agent()));
    svc.lock_item("i1", &h).unwrap();
    let e = svc.lock_item("i1", &a).unwrap_err();
    assert!(e.message.to_lowercase().contains("locked"));
    now.fetch_add(9_000, Ordering::SeqCst);
    svc.lock_item("i1", &h).unwrap(); // renew
    now.fetch_add(9_000, Ordering::SeqCst);
    assert!(svc.lock_item("i1", &a).is_err());
    now.fetch_add(1_500, Ordering::SeqCst);
    assert_eq!(
        svc.lock_item("i1", &a).unwrap().actor.kind,
        ActorKind::Agent
    );
    svc.close().await.unwrap();
}

// --- core server: /media -----------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn serves_project_files_with_range_requests_query_cookie_token_and_blocks_traversal() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    std::fs::create_dir_all(dir.join("cache").join("thumbs")).unwrap();
    std::fs::write(
        dir.join("cache").join("thumbs").join("썸네일 a.txt"),
        "0123456789",
    )
    .unwrap();
    std::fs::write(dir.parent().unwrap().join("secret.txt"), "secret").unwrap();
    let f = format!("/media/cache/thumbs/{}", enc("썸네일 a.txt"));
    let full = core.get(&f).await;
    assert_eq!(full.status, 200);
    assert_eq!(full.text(), "0123456789");
    assert_eq!(full.header("accept-ranges").unwrap(), "bytes");
    let mt = format!("?mt={}", core.media_token);
    let fm = format!("{f}{mt}");
    let part = core.raw("GET", &fm, &[("range", "bytes=2-5")], None).await;
    assert_eq!(part.status, 206);
    assert_eq!(part.text(), "2345");
    assert_eq!(part.header("content-range").unwrap(), "bytes 2-5/10");
    let tail = core.raw("GET", &fm, &[("range", "bytes=-3")], None).await;
    assert_eq!(tail.text(), "789");
    assert_eq!(part.header("access-control-allow-origin").unwrap(), "*");
    assert!(part.header("access-control-allow-credentials").is_none());
    let bad = core
        .raw("GET", &fm, &[("range", "bytes=50-60")], None)
        .await;
    assert_eq!(bad.status, 416);
    assert_eq!(bad.header("content-range").unwrap(), "bytes */10");
    // <video>/<iframe> cannot send headers: ?mt= sets a /media cookie that later sub-requests carry.
    let q = core.raw("GET", &fm, &[], None).await;
    assert_eq!(q.status, 200);
    assert_eq!(q.header("access-control-allow-origin").unwrap(), "*");
    assert_eq!(core.raw("GET", &f, &[], None).await.status, 401);
    let cookie = q
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert_eq!(
        core.raw("GET", &f, &[("cookie", &cookie)], None)
            .await
            .status,
        200
    );
    // Cookies are not accepted on /api.
    assert_eq!(
        core.raw("GET", "/api/health", &[("cookie", &cookie)], None)
            .await
            .status,
        401
    );
    assert_eq!(core.get("/media/..%2Fsecret.txt").await.status, 403);
    let abs = dir.parent().unwrap().join("secret.txt");
    assert_eq!(
        core.get(&format!("/media/{}", enc(&abs.to_string_lossy())))
            .await
            .status,
        403
    );
    assert_eq!(
        core.get("/media/%2e%2e/%2e%2e/etc/passwd").await.status,
        403
    );
    assert_eq!(core.get("/media/cache/missing.txt").await.status, 404);
    // A name that merely starts with ".." is inside the project.
    std::fs::write(dir.join("..notes.txt"), "dots").unwrap();
    let dots = core.get("/media/..notes.txt").await;
    assert_eq!(dots.status, 200);
    assert_eq!(dots.text(), "dots");
    use ovs_core::import::asset_path;
    assert_eq!(asset_path(&dir, &dir.join("..clip.mp4")), "..clip.mp4");
    let out = dir.parent().unwrap().join("x.mp4");
    assert_eq!(asset_path(&dir, &out), out.to_string_lossy());
}

#[tokio::test(flavor = "multi_thread")]
async fn i2_serves_an_asset_by_id_original_or_proxy_even_when_it_lives_outside_the_project_media_token_required()
 {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let outside_dir = Tmp::new("ovs-outside-");
    let outside = outside_dir.path().join("바깥 clip.mp4");
    std::fs::write(&outside, "ORIGINAL-BYTES").unwrap();
    std::fs::create_dir_all(dir.join("cache").join("proxies")).unwrap();
    std::fs::write(dir.join("cache").join("proxies").join("ext.mp4"), "PROXY").unwrap();
    let mut ext = asset_json();
    ext["id"] = json!("ext");
    ext["path"] = json!(outside);
    ext["proxy"] = json!("cache/proxies/ext.mp4");
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "addAsset", "asset": ext }] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // The plain /media/* route refuses anything outside the project folder.
    assert_eq!(
        core.get(&format!("/media/{}", enc(&outside.to_string_lossy())))
            .await
            .status,
        403
    );
    let orig = core.get("/media/asset/ext?variant=original").await;
    assert_eq!(orig.status, 200);
    assert_eq!(orig.text(), "ORIGINAL-BYTES");
    assert_eq!(orig.header("content-type").unwrap(), "video/mp4");
    let part = core
        .raw(
            "GET",
            &format!("/media/asset/ext?mt={}", core.media_token),
            &[("range", "bytes=0-7")],
            None,
        )
        .await;
    assert_eq!(part.status, 206);
    assert_eq!(part.text(), "ORIGINAL");
    assert_eq!(
        core.get("/media/asset/ext?variant=proxy").await.text(),
        "PROXY"
    );
    assert_eq!(core.get("/media/asset/av?variant=proxy").await.status, 404); // no proxy yet
    for id in ["nope", "..", "__proto__", "constructor", &enc("../secret")] {
        assert_eq!(
            core.get(&format!("/media/asset/{id}")).await.status,
            404,
            "{id}"
        );
    }
    assert_eq!(
        core.raw("GET", "/media/asset/ext", &[], None).await.status,
        401
    );
    let bearer = format!("Bearer {}", core.token);
    assert_eq!(
        core.raw(
            "GET",
            "/media/asset/ext",
            &[("authorization", &bearer)],
            None
        )
        .await
        .status,
        401
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn closes_media_asset_read_from_preview_scenes_no_cors_foreign_origin_refused_csp_lockdown_ovs_home_hidden()
 {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let outside_dir = Tmp::new("ovs-outside-");
    let outside = outside_dir.path().join("clip.mp4");
    std::fs::write(&outside, "ORIGINAL-BYTES").unwrap();
    let mut ext = asset_json();
    ext["id"] = json!("ext");
    ext["path"] = json!(outside);
    assert_eq!(
        core.post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "addAsset", "asset": ext }] })
        )
        .await
        .status,
        200
    );
    let own = format!("http://127.0.0.1:{}", core.port);
    let url = format!("/media/asset/ext?mt={}", core.media_token);
    let ok = core.raw("GET", &url, &[], None).await;
    assert_eq!(ok.status, 200);
    assert!(ok.header("access-control-allow-origin").is_none());
    for origin in ["null", "http://evil.example", "http://127.0.0.1:1"] {
        let r = core.raw("GET", &url, &[("origin", origin)], None).await;
        assert_eq!(r.status, 403, "{origin}");
        assert_eq!(r.json()["error"]["code"], "Forbidden");
        assert!(r.header("access-control-allow-origin").is_none());
    }
    assert_eq!(
        core.raw("GET", &url, &[("origin", &own)], None)
            .await
            .status,
        200
    );
    let lh = format!("localhost:{}", core.port);
    let lo = format!("http://localhost:{}", core.port);
    assert_eq!(
        core.raw("GET", &url, &[("origin", &lo), ("host", &lh)], None)
            .await
            .status,
        200
    );
    assert_eq!(
        core.raw("GET", &url, &[], None)
            .await
            .header("x-content-type-options")
            .unwrap(),
        "nosniff"
    );
    // Project-relative media keeps R32 CORS.
    std::fs::write(dir.join("a.txt"), "x").unwrap();
    let a = core.get("/media/a.txt").await;
    assert_eq!(a.header("access-control-allow-origin").unwrap(), "*");
    assert_eq!(a.header("x-content-type-options").unwrap(), "nosniff");
    assert!(a.header("content-security-policy").is_none());
    // Scene page and project .html get the network lockdown next to the sandbox.
    std::fs::write(
        dir.join("scenes").join("plain.html"),
        "<!doctype html><html><head></head><body>hi</body></html>",
    )
    .unwrap();
    let expected = format!(
        "default-src 'none'; script-src 'unsafe-inline' {own}/media/; style-src 'unsafe-inline' {own}/media/; img-src {own}/media/ data: blob:; media-src {own}/media/ data: blob:; font-src {own}/media/ data:; connect-src {own}/media/; form-action 'none'; base-uri 'none'"
    );
    // The scene page may also load from the internet over https and wss (motion graphics 2, goal 5): never plain
    // http, so neither the core nor a local-network service is reachable (a name that resolves to one fails TLS).
    let scene = format!(
        "default-src 'none'; script-src 'unsafe-inline' {own}/media/ https:; style-src 'unsafe-inline' {own}/media/ https:; img-src {own}/media/ data: blob: https:; media-src {own}/media/ data: blob: https:; font-src {own}/media/ data: https:; connect-src {own}/media/ https: wss:; form-action 'none'; base-uri 'none'"
    );
    for (u, want) in [
        ("/media/scene-page?src=scenes/plain.html", &scene),
        ("/media/scenes/plain.html", &expected),
    ] {
        let r = core.get(u).await;
        assert_eq!(r.status, 200, "{u} {}", r.text());
        let csp = r.header("content-security-policy").unwrap();
        assert!(csp.contains("sandbox allow-scripts"), "{u}");
        assert!(csp.contains(want.as_str()), "{u}: {csp}");
        assert_eq!(r.header("x-content-type-options").unwrap(), "nosniff");
    }
    // An encoded path routes to /media/* but must not skip the hook.
    for u in [
        format!("/%6Dedia/scenes/plain.html?mt={}", core.media_token),
        format!(
            "/%6Dedia/scene-page?src=scenes/plain.html&mt={}",
            core.media_token
        ),
    ] {
        let r = core.raw("GET", &u, &[], None).await;
        assert_eq!(r.status, 200, "{u}");
        assert!(
            r.header("content-security-policy")
                .unwrap()
                .contains("sandbox allow-scripts; default-src 'none'")
        );
        assert_eq!(r.header("x-content-type-options").unwrap(), "nosniff");
    }
    assert_eq!(
        core.raw("GET", "/%6Dedia/scenes/plain.html", &[], None)
            .await
            .status,
        401
    );
    // Defence in depth: nothing inside the OVS home dir is served by id.
    let secret = core.home.path().join("session.json");
    assert!(secret.exists());
    let mut sec = asset_json();
    sec["id"] = json!("sec");
    sec["path"] = json!(secret);
    assert_eq!(
        core.post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "addAsset", "asset": sec }] })
        )
        .await
        .status,
        200
    );
    assert_eq!(
        core.raw(
            "GET",
            &format!("/media/asset/sec?mt={}", core.media_token),
            &[],
            None
        )
        .await
        .status,
        404
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_project_svg_html_media_with_a_sandbox_csp() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    std::fs::write(
        dir.join("a.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
    )
    .unwrap();
    std::fs::write(dir.join("a.txt"), "x").unwrap();
    let csp = core
        .get("/media/a.svg")
        .await
        .header("content-security-policy")
        .unwrap();
    assert!(csp.contains("sandbox allow-scripts"));
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains(&format!(
        "connect-src http://127.0.0.1:{}/media/",
        core.port
    )));
    assert!(
        core.get("/media/a.txt")
            .await
            .header("content-security-policy")
            .is_none()
    );
}

/// Review fix: the preview's globals never go before the doctype (that would switch the page to quirks mode).
#[test]
fn the_scene_page_globals_go_into_the_head_never_before_the_doctype() {
    for page in [
        "<!doctype html><body>x</body>",
        "<!DOCTYPE html><HTML><HEAD></HEAD><body>x</body></HTML>",
    ] {
        let html = inject_scene_page(page, "http://o/media/", "", None);
        assert!(
            html.to_ascii_lowercase().starts_with("<!doctype html>"),
            "{html}"
        );
        assert!(html.contains("__OVS_ASSET_BASE__"));
    }
}

#[test]
fn escapes_lt_in_every_value_injected_into_the_scene_page_script() {
    let html = inject_scene_page(
        "<html><head></head><body></body></html>",
        "http://evil</script><script>alert(1)/media/",
        "?mt=</script>x",
        None,
    );
    assert!(!html.contains("</script><script>alert"));
    assert_eq!(html.split("</script>").count(), 2);
    assert!(html.contains("\\u003c/script>"));
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_scene_pages_with_the_media_asset_base_r20() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    std::fs::write(
        dir.join("scenes").join("plain.html"),
        "<!doctype html><html><head></head><body>hi</body></html>",
    )
    .unwrap();
    let r = core.get("/media/scene-page?src=scenes/plain.html").await;
    assert_eq!(r.status, 200);
    assert!(r.header("content-type").unwrap().contains("text/html"));
    let body = opened_page(&r.text());
    let base = format!(
        "globalThis.__OVS_ASSET_BASE__=\"http://127.0.0.1:{}/media/\"",
        core.port
    );
    assert!(body.contains(&base), "{body}");
    assert!(body.find("__OVS_ASSET_BASE__").unwrap() < body.find("<body>hi").unwrap());
    // With ?mt= the suffix carries the media token (R26); authenticated by cookie only it is empty.
    let with_mt = core
        .raw(
            "GET",
            &format!(
                "/media/scene-page?src=scenes/plain.html&mt={}",
                core.media_token
            ),
            &[],
            None,
        )
        .await;
    assert_eq!(with_mt.status, 200);
    assert!(opened_page(&with_mt.text()).contains(&format!(
        "globalThis.__OVS_ASSET_QUERY__=\"?mt={}\"",
        core.media_token
    )));
    let cookie = with_mt
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let via_cookie = core
        .raw(
            "GET",
            "/media/scene-page?src=scenes/plain.html",
            &[("cookie", &cookie)],
            None,
        )
        .await;
    assert!(opened_page(&via_cookie.text()).contains("globalThis.__OVS_ASSET_QUERY__=\"\""));
    // postMessage bridge: the sandboxed iframe is driven from the studio.
    let t = with_mt.text();
    for s in [
        "window.__ovs.seek",
        "window.__ovs.setProps",
        "'ovs:seek'",
        "'ovs:seeked'",
        // Where the page has something on it: the box around a title in the preview.
        "function ovsParts",
        "'ovs:parts'",
    ] {
        assert!(t.contains(s), "{s}");
    }
    assert_eq!(
        core.get("/media/scene-page?src=../x.html").await.status,
        403
    );
}

// --- POST /api/scenes, GET /api/item/:id, studio UI -----------------------------------------------------------

/// Rewriting a scene tells the studio, so its preview reloads that scene (it showed the old one when an agent
/// rewrote a file under the same name).
#[tokio::test(flavor = "multi_thread")]
async fn writing_a_scene_tells_the_studio() {
    // (The two texts differ in length: a version is a file's size and time, and both are written within one tick.)
    let core = Core::boot().await;
    core.with_project().await;
    let mut ws = core.events().await;
    core.post(
        "/api/scenes",
        json!({ "path": "scenes/내 지구.tsx", "source": "a" }),
    )
    .await;
    let first = ws
        .wait_for(|e| e["type"] == "scene" && e["src"] == "scenes/내 지구.tsx")
        .await;
    core.post(
        "/api/scenes",
        json!({ "path": "scenes/내 지구.tsx", "source": "bb" }),
    )
    .await;
    let second = ws
        .wait_for(|e| e["type"] == "scene" && e["version"] != first["version"])
        .await;
    assert_eq!(second["src"], "scenes/내 지구.tsx");
    assert!(second["version"].is_string(), "{second}");
}

/// A scene file changed on disk, not through `/api/scenes` (an agent's own file tools, a text editor), tells the
/// studio too, so its preview reloads that scene; a write through `/api/scenes` that the watcher also sees names the
/// same version, so the preview does not reload twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_scene_edited_on_disk_tells_the_studio() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let mut ws = core.events().await;
    core.post(
        "/api/scenes",
        json!({ "path": "scenes/news/index.html", "source": "<p>one</p>" }),
    )
    .await;
    let first = ws
        .wait_for(|e| e["type"] == "scene" && e["src"] == "scenes/news/index.html")
        .await;
    // Long enough for the watcher to see the write too: it names the version the write did.
    let more = ws.collect(2500).await;
    for e in more.iter().filter(|e| e["type"] == "scene") {
        assert_eq!(e["version"], first["version"], "{e}");
    }

    let file = dir.join("scenes").join("news").join("index.html");
    std::fs::write(&file, "<p>two, edited in place</p>").unwrap();
    let edited = ws
        .wait_for(|e| e["type"] == "scene" && e["src"] == "scenes/news/index.html")
        .await;
    assert_ne!(edited["version"], first["version"]);

    // A new file in the folder (and one in a scene's node_modules, which is left out).
    std::fs::create_dir_all(dir.join("scenes").join("news").join("node_modules")).unwrap();
    std::fs::write(
        dir.join("scenes")
            .join("news")
            .join("node_modules")
            .join("x.js"),
        "x",
    )
    .unwrap();
    std::fs::write(dir.join("scenes").join("news").join("main.js"), "1").unwrap();
    // The page may be told once more first: a look between emptying the file and filling it saw a version of its own.
    let added = ws
        .wait_for(|e| e["type"] == "scene" && e["src"] != "scenes/news/index.html")
        .await;
    assert_eq!(added["src"], "scenes/news/main.js");
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_only_under_scenes_and_rejects_traversal_and_absolute_paths() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let ok = core
        .post(
            "/api/scenes",
            json!({ "path": "scenes/a/b.tsx", "source": "x" }),
        )
        .await;
    assert_eq!(ok.status, 200);
    assert_eq!(ok.json()["path"], "scenes/a/b.tsx");
    assert_eq!(
        std::fs::read_to_string(dir.join("scenes").join("a").join("b.tsx")).unwrap(),
        "x"
    );
    for p in [
        "../x.tsx",
        "scenes/../x.tsx",
        "scenes",
        "media/x.tsx",
        "/abs/x.tsx",
        "C:/x.tsx",
        "scenes\\..\\x.tsx",
        "x.tsx",
    ] {
        let r = core
            .post("/api/scenes", json!({ "path": p, "source": "x" }))
            .await;
        assert_eq!(r.status, 400, "{p}");
        assert_eq!(r.json()["error"]["code"], "Invalid");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn returns_the_item_and_its_track_follows_edits_404_for_unknown() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "c1", 0, 30)] }),
    )
    .await;
    let r = core.get("/api/item/c1").await;
    assert_eq!(r.status, 200);
    let j = r.json();
    assert_eq!(j["item"]["id"], "c1");
    assert_eq!(j["item"]["version"], 1);
    assert_eq!(j["item"]["start"], 0);
    assert_eq!(j["track"]["id"], v1.as_str());
    assert_eq!(j["track"]["kind"], "video");
    assert_eq!(j["sequence"], seq.as_str());
    let mv = json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 50 });
    core.post("/api/ops", json!({ "actor": human(), "ops": [mv] }))
        .await;
    let again = core
        .get(&format!("/api/item/c1?sequence={seq}"))
        .await
        .json();
    assert_eq!(again["item"]["start"], 50);
    assert_eq!(again["item"]["version"], 2);
    let none = core.get("/api/item/nope").await;
    assert_eq!(none.status, 404);
    assert_eq!(none.json()["error"]["code"], "NotFound");
    assert_eq!(core.get("/api/item/c1?sequence=zzz").await.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_index_html_and_assets_without_a_token_from_the_studio_dist() {
    let dist = Tmp::new("ovs-dist-");
    std::fs::create_dir_all(dist.path().join("assets")).unwrap();
    std::fs::write(
        dist.path().join("index.html"),
        "<!doctype html><title>studio</title>",
    )
    .unwrap();
    std::fs::write(dist.path().join("assets").join("app.js"), "console.log(1)").unwrap();
    std::fs::write(dist.path().join("secret.txt"), "nope").unwrap();
    let core = Core::boot_with(Boot {
        studio_dist: Some(dist.path().to_path_buf()),
        project_dir: None,
        ..Default::default()
    })
    .await;
    let idx = core.raw("GET", "/?token=abc", &[], None).await;
    assert_eq!(idx.status, 200);
    assert!(idx.text().contains("<title>studio</title>"));
    assert!(idx.header("content-type").unwrap().contains("text/html"));
    let js = core.raw("GET", "/assets/app.js", &[], None).await;
    assert_eq!(js.status, 200);
    assert!(js.header("content-type").unwrap().contains("javascript"));
    assert_eq!(
        core.raw("GET", "/assets/..%2fsecret.txt", &[], None)
            .await
            .status,
        404
    );
    assert_eq!(
        core.raw("GET", "/assets/missing.js", &[], None)
            .await
            .status,
        404
    );
    // the API stays closed, and the Host check still applies to the UI
    assert_eq!(core.raw("GET", "/api/health", &[], None).await.status, 401);
    assert_eq!(
        core.raw("GET", "/", &[("host", "evil.example:1")], None)
            .await
            .status,
        421
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_slash_with_a_404_hint_when_the_ui_is_not_built() {
    let nodist = Tmp::new("ovs-nodist-");
    let core = Core::boot_with(Boot {
        studio_dist: Some(nodist.path().join("dist")),
        project_dir: None,
        ..Default::default()
    })
    .await;
    let r = core.raw("GET", "/", &[], None).await;
    assert_eq!(r.status, 404);
    assert!(r.text().contains("pnpm --filter studio build"));
}

/// Motion graphics 2, goal 4: the preview's HTML scene page maps the checked libraries' names to OVS's builds (with the
/// media token, as the sandboxed page sends no cookie), and serves only those.
#[tokio::test(flavor = "multi_thread")]
async fn the_html_scene_page_maps_the_checked_libraries_and_serves_them() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    std::fs::write(
        dir.join("scenes").join("libs.html"),
        "<!doctype html><html><head></head><body><script type=\"module\">import * as T from 'three'</script></body></html>",
    )
    .unwrap();
    let mt = &core.media_token;
    let r = core
        .raw(
            "GET",
            &format!("/media/scene-page?src=scenes/libs.html&mt={mt}"),
            &[],
            None,
        )
        .await;
    assert_eq!(r.status, 200);
    let body = opened_page(&r.text());
    let map = body
        .find("<script type=\"importmap\">")
        .expect("an import map");
    assert!(map < body.find("<script type=\"module\">").unwrap());
    let three = format!(
        "\"three\":\"http://127.0.0.1:{}/media/scene-libs/three.js?mt={mt}\"",
        core.port
    );
    assert!(body.contains(&three), "{body}");
    let js = core
        .raw(
            "GET",
            &format!("/media/scene-libs/three.js?mt={mt}"),
            &[],
            None,
        )
        .await;
    assert_eq!(js.status, 200);
    assert!(js.header("content-type").unwrap().contains("javascript"));
    assert_eq!(js.header("access-control-allow-origin").unwrap(), "*");
    let other = core
        .raw(
            "GET",
            &format!("/media/scene-libs/evil.js?mt={mt}"),
            &[],
            None,
        )
        .await;
    assert_eq!(other.status, 404);
    // A TSX scene bundles its libraries: no import map.
    std::fs::write(
        dir.join("scenes").join("t.tsx"),
        "export default function S() { return <i>t</i> }\n",
    )
    .unwrap();
    let tsx = core.get("/media/scene-page?src=scenes/t.tsx").await;
    assert!(!tsx.text().contains("importmap"));
}
