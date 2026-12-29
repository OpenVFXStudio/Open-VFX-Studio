//! Port of `packages/mcp/test/tools.test.ts` (19 cases) plus the R34 ranged re-read fix and tool-list parity.
use crate::common;

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use base64::Engine;
use common::*;
use ovs_core::session::{Session, write_session};
use ovs_mcp::{McpOpts, STALE_TEXT};
use serde_json::{Value, json};

fn b64(v: &Value) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(v["data"].as_str().unwrap())
        .unwrap()
}

const NAMES: [&str; 140] = [
    "get_project",
    "get_timeline",
    "edit_timelines",
    "get_frame",
    "list_assets",
    "import_media",
    "move_to_folder",
    "edit_folder",
    "remove_media",
    "relink_media",
    "get_pending_edits",
    "get_recovery",
    "resolve_pending_edit",
    "begin_run",
    "end_run",
    "undo_run",
    "add_clip",
    "add_scene",
    "write_scene",
    "get_scene_example",
    "get_guide",
    "add_caption",
    "set_captions",
    "move_item",
    "trim_item",
    "split_item",
    "save_frame",
    "delete_item",
    "move_items",
    "ripple_delete",
    "cut_range",
    "close_gap",
    "insert_gap",
    "duplicate_items",
    "detach_audio",
    "set_transition",
    "remove_transition",
    "set_fade",
    "set_volume",
    "level_audio",
    "set_master",
    "set_sound",
    "remove_noise",
    "set_ducking",
    "mark_beats",
    "measure_loudness",
    "find_pauses",
    "set_loudness",
    "set_transform",
    "set_keys",
    "set_chroma_key",
    "set_shape_masks",
    "set_steady",
    "track_object",
    "reframe",
    "set_speed",
    "set_grade",
    "copy_settings",
    "replace_clip",
    "match_grade",
    "add_lut",
    "list_luts",
    "read_scopes",
    "add_effect",
    "set_effect",
    "remove_effect",
    "write_effect",
    "list_effects",
    "keep_effect",
    "set_track",
    "move_track",
    "delete_track",
    "add_blur",
    "add_adjustment",
    "set_blur",
    "add_marker",
    "set_marker",
    "delete_marker",
    "add_track",
    "apply_ops",
    "render",
    "export_queue",
    "get_job",
    "cancel_job",
    "export_otio",
    "export_captions",
    "list_models",
    "find_models",
    "install_model",
    "inspect_model",
    "install_hf_model",
    "find_addons",
    "install_addon",
    "list_addons",
    "install_scene_package",
    "write_model",
    "write_family",
    "read_model_docs",
    "set_model_guide",
    "generate",
    "find_objects",
    "make_mask",
    "set_mask",
    "subject_on_top",
    "replace_background",
    "remove_object",
    "upscale_clip",
    "make_control_map",
    "get_control_map",
    "set_pose",
    "run_chain",
    "get_status",
    "list_projects",
    "open_project",
    "new_project",
    "list_recording_sources",
    "start_recording",
    "get_recording",
    "stop_recording",
    "get_recipe",
    "make_again",
    "list_looks",
    "save_look",
    "update_look",
    "rename_look",
    "run_pipeline",
    "save_technique",
    "list_techniques",
    "run_technique",
    "update_technique",
    "rename_technique",
    "list_styles",
    "create_style",
    "edit_style",
    "save_style_as",
    "use_style",
    "rename_style",
    "export_style",
    "import_style",
    "get_style_sources",
];

#[tokio::test(flavor = "multi_thread")]
async fn lists_every_tool() {
    let s = setup("claude-test").await;
    let tools = s.mcp.client.list_all_tools().await.unwrap();
    let names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    for n in NAMES {
        assert!(names.contains(&n.to_string()), "{n}");
    }
    assert!(names.contains(&"export_otio".to_string()));
    s.close().await;
}

/// P43: the whole `tools/list` result as it goes over the wire (raw JSON-RPC, not through an rmcp client, which would
/// drop fields it does not model) equals the capture of the TS `ovs mcp` (`ts-tools-list.json`), including the SDK's
/// `execution: {taskSupport: "forbidden"}` on every tool.
#[tokio::test(flavor = "multi_thread")]
async fn tool_list_is_the_ts_list_names_descriptions_and_schemas() {
    let home = Tmp::new("ovs-home-");
    let list = raw_tools_list(opts_for(home.path())).await;
    let fixture: Value = serde_json::from_str(include_str!("ts-tools-list.json")).unwrap();
    assert_eq!(list, fixture);
    let served = list["tools"].as_array().unwrap().clone();
    let mut names: Vec<&str> = served.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    let mut want = NAMES.to_vec();
    want.sort();
    assert_eq!(names, want);
    for t in &served {
        assert!(!t["description"].as_str().unwrap().is_empty());
        assert_eq!(t["inputSchema"]["type"], "object");
        assert_eq!(
            t["execution"],
            json!({"taskSupport": "forbidden"}),
            "{}",
            t["name"]
        );
    }
    // Spot checks against packages/mcp/src/tools.ts.
    let by = |n: &str| served.iter().find(|t| t["name"] == n).unwrap().clone();
    assert_eq!(
        by("set_volume")["inputSchema"]["required"],
        json!(["item", "db"])
    );
    assert_eq!(
        by("get_timeline")["inputSchema"]["properties"]["endSec"],
        json!({"$ref": "#/properties/startSec"})
    );
    assert_eq!(
        by("export_otio")["description"],
        "Exports a sequence as an OpenTimelineIO file for Premiere/Resolve/Final Cut (scenes are rendered to clips first) and waits. An existing file is never overwritten (-2, -3 appended). Returns the written path."
    );
    // The rmcp client view (which drops `execution`) still sees the same tools.
    let s = setup("claude-test").await;
    assert_eq!(
        s.mcp.client.list_all_tools().await.unwrap().len(),
        NAMES.len()
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_arguments_and_unknown_tools_are_tool_errors_with_the_ts_sdk_text() {
    let s = setup("claude-test").await;
    let r = s.tool("set_volume", json!({"item": ""})).await;
    assert!(r.is_error);
    assert_eq!(
        r.text,
        "MCP error -32602: Input validation error: Invalid arguments for tool set_volume: String must contain at least 1 character(s) at item\nRequired at db"
    );
    let r = s.tool("nope", json!({})).await;
    assert_eq!(
        (r.is_error, r.text.as_str()),
        (true, "MCP error -32602: Tool nope not found")
    );
    let r = s
        .tool(
            "trim_item",
            json!({"item": "a", "edge": "middle", "toSec": -1}),
        )
        .await;
    assert_eq!(
        r.text,
        "MCP error -32602: Input validation error: Invalid arguments for tool trim_item: Invalid enum value. Expected 'start' | 'end', received 'middle' at edge\nNumber must be greater than or equal to 0 at toSec"
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn export_otio_waits_for_the_job_and_returns_the_path_a_second_call_gets_2() {
    let s = setup("claude-test").await;
    let a = s
        .tool(
            "add_clip",
            json!({"asset": "av", "track": s.v1, "startSec": 1, "inSec": 0, "outSec": 2}),
        )
        .await;
    assert!(!a.is_error, "{}", a.text);
    let out = s.dir.join("cut.otio");
    let a = s
        .tool("export_otio", json!({"path": out.to_string_lossy()}))
        .await;
    assert!(!a.is_error, "{}", a.text);
    assert_eq!(a.json()["path"], out.to_string_lossy().as_ref());
    let otio: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(otio["OTIO_SCHEMA"], "Timeline.1");
    let b = s
        .tool("export_otio", json!({"path": out.to_string_lossy()}))
        .await;
    assert_eq!(
        b.json()["path"],
        s.dir.join("cut-2.otio").to_string_lossy().as_ref()
    );
    assert!(
        s.tool(
            "export_otio",
            json!({"path": out.to_string_lossy(), "sequence": "nope"})
        )
        .await
        .is_error
    );
    s.close().await;
}

/// A second use of a scene can go on from where the first left off: add_scene's inSec is the item's in point.
#[tokio::test(flavor = "multi_thread")]
async fn add_scene_starts_partway_into_the_scene_with_in_sec() {
    let s = setup("claude-test").await;
    for (start, in_sec) in [(0.0, None), (3.0, Some(2.0))] {
        let mut args =
            json!({"src": "scenes/a.html", "track": s.v1, "startSec": start, "durationSec": 2});
        if let Some(i) = in_sec {
            args["inSec"] = json!(i);
        }
        let a = s.tool("add_scene", args).await;
        assert!(!a.is_error, "{}", a.text);
    }
    let items = s.items(&s.v1).await;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].get("in"), None, "{}", items[0]);
    assert_eq!(
        (&items[1]["start"], &items[1]["in"]),
        (&json!(90), &json!(60))
    );
    s.close().await;
}

/// An example goes on the timeline in one call: copied into the project, its own props under the ones given.
#[tokio::test(flavor = "multi_thread")]
async fn add_scene_takes_an_example_by_name() {
    let s = setup("claude-test").await;
    let args = |more: Value| {
        let mut a = json!({"track": s.v1, "startSec": 0, "durationSec": 2});
        a.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        a
    };
    let a = s
        .tool(
            "add_scene",
            args(json!({"example": "text-headline.html", "props": {"title": "안녕"}})),
        )
        .await;
    assert!(!a.is_error, "{}", a.text);
    let items = s.items(&s.v1).await;
    assert_eq!(items[0]["src"], "scenes/text-headline.html");
    assert_eq!(items[0]["props"]["title"], "안녕");
    assert_eq!(items[0]["props"]["accent"], "#ff6a3d");
    let a = s
        .tool("add_scene", args(json!({"example": "nope.html"})))
        .await;
    assert!(
        a.is_error && a.text.contains("get_scene_example"),
        "{}",
        a.text
    );
    let a = s.tool("add_scene", args(json!({}))).await;
    assert!(a.is_error && a.text.contains("example"), "{}", a.text);
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn begin_run_add_clip_end_run_makes_one_run_with_the_clip_undo_run_removes_it() {
    let s = setup("claude-test").await;
    let b = s
        .tool("begin_run", json!({"description": "rough cut"}))
        .await;
    assert!(!b.is_error);
    let run_id = b.json()["id"].as_str().unwrap().to_string();
    let a = s
        .tool(
            "add_clip",
            json!({"asset": "av", "track": s.v1, "startSec": 1, "inSec": 0, "outSec": 2}),
        )
        .await;
    assert!(!a.is_error, "{}", a.text);
    assert!(!s.tool("end_run", json!({})).await.is_error);

    let items = s.items(&s.v1).await;
    assert_eq!(items.len(), 1);
    assert_eq!(
        (
            &items[0]["type"],
            &items[0]["asset"],
            &items[0]["start"],
            &items[0]["in"],
            &items[0]["out"]
        ),
        (
            &json!("clip"),
            &json!("av"),
            &json!(30),
            &json!(0),
            &json!(60)
        )
    );
    let (_, hist) = s.api("GET", "/api/history", None).await;
    let run = hist["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == run_id.as_str())
        .unwrap();
    assert_eq!(run["description"], "rough cut");
    assert_eq!(
        run["actor"],
        json!({"kind": "agent", "name": "claude-test"})
    );
    assert!(hist.to_string().contains(&run_id));

    assert!(!s.tool("undo_run", json!({"runId": run_id})).await.is_error);
    assert_eq!(s.items(&s.v1).await.len(), 0);
    s.close().await;
}

/// Parallel agents (Open-VFX-Studio-dev specs/2026-12-07-parallel-agents-design.md): subagents share one MCP connection,
/// so several runs are open at once. Each edit names its run; a second begin_run no longer ends the first.
#[tokio::test(flavor = "multi_thread")]
async fn several_runs_stay_open_and_each_edit_goes_to_the_run_it_names() {
    let s = setup("claude-test").await;
    let a = s
        .tool("begin_run", json!({"description": "titles"}))
        .await
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = s
        .tool("begin_run", json!({"description": "captions"}))
        .await
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let open = |runs: &Value, id: &str| {
        runs.as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()["endedAt"]
            .is_null()
    };
    let runs = s.api("GET", "/api/history?summary=1", None).await.1["runs"].clone();
    assert!(open(&runs, &a) && open(&runs, &b));

    // Each edit lands in the run it names.
    let r = s
        .tool("add_marker", json!({"atSec": 1, "label": "t", "runId": a}))
        .await;
    assert!(!r.is_error, "{}", r.text);
    let r = s
        .tool(
            "add_caption",
            json!({"text": "Hi", "startSec": 0, "durationSec": 1, "runId": b}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    let h = s.api("GET", "/api/history?summary=1", None).await.1;
    let in_run = |id: &str| {
        h["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["runId"] == id)
            .count()
    };
    assert_eq!((in_run(&a), in_run(&b)), (1, 1));

    // With two open, an edit or end_run without runId asks which.
    let r = s
        .tool("add_marker", json!({"atSec": 2, "label": "x"}))
        .await;
    assert!(
        r.is_error && r.text.contains("runId") && r.text.contains(&a) && r.text.contains(&b),
        "{}",
        r.text
    );
    let r = s.tool("end_run", json!({})).await;
    assert!(r.is_error && r.text.contains("runId"), "{}", r.text);
    // An unknown run is refused.
    assert!(
        s.tool(
            "add_marker",
            json!({"atSec": 2, "label": "x", "runId": "nope"})
        )
        .await
        .is_error
    );

    // Ending one leaves the other open; with one left, runId is optional again.
    assert!(!s.tool("end_run", json!({"runId": a})).await.is_error);
    let runs = s.api("GET", "/api/history?summary=1", None).await.1["runs"].clone();
    assert!(!open(&runs, &a) && open(&runs, &b));
    let r = s
        .tool("add_marker", json!({"atSec": 3, "label": "y"}))
        .await;
    assert!(!r.is_error, "{}", r.text);
    assert!(!s.tool("end_run", json!({})).await.is_error);
    let runs = s.api("GET", "/api/history?summary=1", None).await.1["runs"].clone();
    assert!(!open(&runs, &b));
    let h = s.api("GET", "/api/history?summary=1", None).await.1;
    assert_eq!(
        h["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["runId"] == b.as_str())
            .count(),
        2
    );

    // Undo one subagent's run leaves the other's edits.
    let u = s.tool("undo_run", json!({"runId": a})).await;
    assert!(!u.is_error, "{}", u.text);
    let (_, sq) = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await;
    let captions: usize = sq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["kind"] == "caption")
        .map(|t| t["items"].as_array().unwrap().len())
        .sum();
    assert_eq!(captions, 1);
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_tools_and_end_run_take_a_run_id() {
    let s = setup("claude-test").await;
    let (_, list) = (0, s.mcp.client.list_all_tools().await.unwrap());
    for name in [
        "add_clip",
        "add_scene",
        "add_caption",
        "set_captions",
        "add_track",
        "add_marker",
        "set_marker",
        "delete_marker",
        "move_track",
        "delete_track",
        "move_items",
        "ripple_delete",
        "cut_range",
        "close_gap",
        "insert_gap",
        "duplicate_items",
        "detach_audio",
        "set_transition",
        "remove_transition",
        "set_fade",
        "move_item",
        "trim_item",
        "split_item",
        "delete_item",
        "set_volume",
        "set_transform",
        "set_keys",
        "set_chroma_key",
        "set_shape_masks",
        "set_steady",
        "track_object",
        "reframe",
        "set_speed",
        "set_grade",
        "copy_settings",
        "replace_clip",
        "match_grade",
        "add_effect",
        "set_effect",
        "remove_effect",
        "set_track",
        "add_blur",
        "add_adjustment",
        "set_blur",
        "apply_ops",
        "end_run",
    ] {
        let t = list.iter().find(|t| t.name == name).unwrap();
        assert!(
            t.input_schema
                .get("properties")
                .and_then(|p| p.get("runId"))
                .is_some(),
            "{name}"
        );
    }
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn write_scene_rejects_paths_outside_scenes_and_writes_inside() {
    let s = setup("claude-test").await;
    for p in ["../x.tsx", "scenes/../../x.tsx", "/etc/x.tsx", "C:/x.tsx"] {
        let r = s
            .tool("write_scene", json!({"path": p, "source": "x"}))
            .await;
        assert!(r.is_error, "{p}: {}", r.text);
    }
    assert!(!s.dir.join("x.tsx").exists());
    let ok = s
        .tool(
            "write_scene",
            json!({"path": "title.tsx", "source": "export default 1"}),
        )
        .await;
    assert!(!ok.is_error, "{}", ok.text);
    assert_eq!(
        std::fs::read_to_string(s.dir.join("scenes").join("title.tsx")).unwrap(),
        "export default 1"
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_human_lock_makes_move_item_return_the_exact_stale_locked_text() {
    let s = setup("claude-test").await;
    let ops =
        json!([{"op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip("c1", 0, 30)}]);
    assert_eq!(
        s.api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": ops}))
        )
        .await
        .0,
        200
    );
    assert_eq!(
        s.api(
            "POST",
            "/api/locks",
            Some(json!({"item": "c1", "actor": human()}))
        )
        .await
        .0,
        200
    );
    let r = s
        .tool("move_item", json!({"item": "c1", "startSec": 5}))
        .await;
    assert!(r.is_error);
    assert_eq!(r.text, STALE_TEXT);
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_tools_send_the_current_version_move_trim_split_volume_transform_delete() {
    let s = setup("claude-test").await;
    let id = s
        .tool(
            "add_clip",
            json!({"asset": "av", "track": s.v1, "startSec": 0, "outSec": 4}),
        )
        .await
        .json();
    let item = id["touched"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    assert!(
        !s.tool("set_volume", json!({"item": item, "db": -6}))
            .await
            .is_error
    );
    assert!(
        !s.tool(
            "set_transform",
            json!({"item": item, "scale": 0.5, "opacity": 0.8})
        )
        .await
        .is_error
    );
    assert!(
        !s.tool("move_item", json!({"item": item, "startSec": 1}))
            .await
            .is_error
    );
    assert!(
        !s.tool(
            "trim_item",
            json!({"item": item, "edge": "end", "toSec": 4})
        )
        .await
        .is_error
    );
    assert!(
        !s.tool("split_item", json!({"item": item, "atSec": 2}))
            .await
            .is_error
    );
    let items = s.items(&s.v1).await;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["start"], 30);
    assert_eq!(items[0]["volumeDb"], -6);
    assert_eq!(items[0]["transform"]["scale"], 0.5);
    assert_eq!(items[0]["transform"]["opacity"], 0.8);
    assert!(
        !s.tool("delete_item", json!({"item": items[1]["id"]}))
            .await
            .is_error
    );
    assert!(
        !s.tool("add_marker", json!({"atSec": 1, "label": "hi"}))
            .await
            .is_error
    );
    assert!(
        !s.tool(
            "add_caption",
            json!({"text": "Hello", "startSec": 0, "durationSec": 1})
        )
        .await
        .is_error
    );
    let sc = s.tool("add_scene", json!({"src": "scenes/a.tsx", "track": s.v1, "startSec": 10, "durationSec": 2, "props": {"a": 1}})).await;
    assert!(!sc.is_error, "{}", sc.text);
    assert!(
        s.tool("move_item", json!({"item": "nope", "startSec": 1}))
            .await
            .is_error
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn r34_an_edit_sends_the_version_the_agent_last_saw_so_a_human_change_made_after_get_timeline_is_not_overwritten()
 {
    let s = setup("claude-test").await;
    let ops =
        json!([{"op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip("c1", 0, 30)}]);
    s.api(
        "POST",
        "/api/ops",
        Some(json!({"actor": human(), "ops": ops})),
    )
    .await;
    assert!(!s.tool("get_timeline", json!({})).await.is_error); // the agent looks: c1 at version 1
    let h = s
        .api("POST", "/api/ops", Some(json!({"actor": human(), "ops": [{"op": "setItem", "sequence": s.seq, "item": "c1", "patch": {"volumeDb": -12}, "expect": 1}]})))
        .await;
    assert_eq!(h.0, 200);
    let stale = s.tool("set_volume", json!({"item": "c1", "db": -3})).await;
    assert!(stale.is_error);
    assert_eq!(stale.text, STALE_TEXT);
    assert_eq!(
        s.api("GET", "/api/item/c1", None).await.1["item"]["volumeDb"],
        -12
    ); // the human's edit stands
    assert!(!s.tool("get_timeline", json!({})).await.is_error); // re-read: now at version 2
    let ok = s.tool("set_volume", json!({"item": "c1", "db": -3})).await;
    assert!(!ok.is_error, "{}", ok.text);
    assert_eq!(
        s.api("GET", "/api/item/c1", None).await.1["item"]["volumeDb"],
        -3
    );
    // Its own edits keep the agent's view current: a second edit in a row needs no re-read.
    assert!(
        !s.tool("set_volume", json!({"item": "c1", "db": -4}))
            .await
            .is_error
    );
    s.close().await;
}

/// The parked R34 minor: after a stale reply the agent re-reads a time range that does not contain the item. The
/// stale reply cleared `seen[item]`, so the next edit looks the item up afresh instead of failing again and again.
#[tokio::test(flavor = "multi_thread")]
async fn r34_a_stale_reply_forgets_the_item_so_a_ranged_re_read_does_not_loop() {
    let s = setup("claude-test").await;
    let ops =
        json!([{"op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip("c1", 0, 30)}]);
    s.api(
        "POST",
        "/api/ops",
        Some(json!({"actor": human(), "ops": ops})),
    )
    .await;
    assert!(!s.tool("get_timeline", json!({})).await.is_error);
    let h = s
        .api("POST", "/api/ops", Some(json!({"actor": human(), "ops": [{"op": "setItem", "sequence": s.seq, "item": "c1", "patch": {"volumeDb": -12}, "expect": 1}]})))
        .await;
    assert_eq!(h.0, 200);
    assert_eq!(
        s.tool("set_volume", json!({"item": "c1", "db": -3}))
            .await
            .text,
        STALE_TEXT
    );
    // A ranged re-read far away from c1 (frames 0..30): the item is not in it.
    let ranged = s
        .tool("get_timeline", json!({"startSec": 100, "endSec": 110}))
        .await
        .json();
    assert!(!ranged.to_string().contains("\"c1\""), "{ranged}");
    let ok = s.tool("set_volume", json!({"item": "c1", "db": -3})).await;
    assert!(!ok.is_error, "{}", ok.text);
    assert_eq!(ok.json()["touched"], json!({"c1": 3}));
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_ops_surfaces_the_core_error_for_internal_ops() {
    let s = setup("claude-test").await;
    let r = s
        .tool(
            "apply_ops",
            json!({"ops": [{"op": "removeSequence", "sequence": s.seq}]}),
        )
        .await;
    assert!(r.is_error);
    assert!(r.text.contains("internal"), "{}", r.text);
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn get_recovery_says_what_a_crash_left_and_what_to_do() {
    let s = setup("claude-test").await;
    let r = s.tool("get_recovery", json!({})).await;
    assert!(!r.is_error, "{}", r.text);
    let v = r.json();
    assert_eq!(v["runs"], json!([]));
    assert_eq!(v["renders"], json!([]));
    assert_eq!(v["crashes"], json!([]));
    assert_eq!(v["next"], json!("Nothing to recover: carry on."));
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn get_pending_edits_returns_comments_pending_and_sent_with_a_frame_image_resolve_works() {
    let s = setup("claude-test").await;
    let (st, c) = s
        .api(
            "POST",
            "/api/comments",
            Some(json!({"sequence": s.seq, "comment": {"at": 0, "text": "fix this"}})),
        )
        .await;
    assert_eq!(st, 200, "{c}");
    let cid = c["comment"]["id"].clone();
    let r = s.tool("get_pending_edits", json!({})).await;
    assert!(!r.is_error);
    assert_eq!(r.json()[0]["id"], cid);
    assert_eq!(r.json()[0]["text"], "fix this");
    // an empty timeline still renders a frame
    let img = r
        .content
        .iter()
        .find(|x| x["type"] == "image")
        .expect("an image");
    assert_eq!(img["mimeType"], "image/png");
    assert_eq!(&b64(img)[1..4], b"PNG");
    assert!(
        !s.tool("resolve_pending_edit", json!({"id": cid, "note": "done"}))
            .await
            .is_error
    );
    assert_eq!(
        s.tool("get_pending_edits", json!({})).await.json(),
        json!([])
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn r37_get_pending_edits_returns_the_screenshot_captured_with_the_comment_when_there_is_one()
{
    let s = setup("claude-test").await;
    let mut shot = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    shot.extend_from_slice(b"captured-at-comment-time");
    std::fs::create_dir_all(s.dir.join("cache").join("comments")).unwrap();
    std::fs::write(s.dir.join("cache").join("comments").join("shot.png"), &shot).unwrap();
    let (st, c) = s
        .api("POST", "/api/comments", Some(json!({"sequence": s.seq, "comment": {"at": 0, "text": "this", "screenshot": "cache/comments/shot.png"}})))
        .await;
    assert_eq!(st, 200, "{c}");
    let cid = c["comment"]["id"].as_str().unwrap().to_string();
    let r = s.tool("get_pending_edits", json!({})).await;
    let i = r.content.iter().position(|x| x["type"] == "image").unwrap();
    assert_eq!(
        r.content[i - 1],
        json!({"type": "text", "text": format!("comment {cid}")})
    );
    assert_eq!(b64(&r.content[i]), shot);
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn get_frame_returns_png_image_content() {
    let s = setup("claude-test").await;
    let r = s.tool("get_frame", json!({"atSec": 0})).await;
    let img = r
        .content
        .iter()
        .find(|x| x["type"] == "image")
        .expect("an image");
    assert_eq!(&b64(img)[1..4], b"PNG");
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forwards_pending_edits_events_as_an_mcp_logging_notification() {
    let s = setup("claude-test").await;
    let core = s.core.as_ref().unwrap();
    until("the WS hello", 5000, async || {
        core.agents()
            .list()
            .iter()
            .any(|a| a.client == "claude-test")
            .then_some(())
    })
    .await;
    s.api(
        "POST",
        "/api/comments",
        Some(json!({"sequence": s.seq, "comment": {"at": 0, "text": "x"}})),
    )
    .await;
    let (st, b) = s
        .api(
            "POST",
            "/api/send-to-agent",
            Some(json!({"sequence": s.seq, "mode": "connected"})),
        )
        .await;
    assert_eq!(st, 200, "{b}");
    let want = "1 new edit requests in Open VFX Studio — call get_pending_edits.";
    until("the logging notification", 5000, async || {
        s.mcp.logs().iter().any(|l| l == want).then_some(())
    })
    .await;
    s.close().await;
}

/// Claude Code channels (research preview): the server declares `experimental['claude/channel']` and pushes each
/// pending-edits event as `notifications/claude/channel`, so a session started with the channel acts by itself.
/// Clients that do not know the method ignore it.
#[tokio::test(flavor = "multi_thread")]
async fn declares_a_claude_channel_and_pushes_pending_edits_into_it() {
    let s = setup("claude-test").await;
    let info = s.mcp.client.peer_info().expect("server info");
    let caps = serde_json::to_value(&info.capabilities).unwrap();
    assert_eq!(caps["experimental"]["claude/channel"], json!({}), "{caps}");
    let instructions = info.instructions.clone().unwrap_or_default();
    assert!(instructions.contains("get_pending_edits"), "{instructions}");
    // What the user asks to make goes into the project (motion graphics as scenes), not into a web page or artifact.
    assert!(
        instructions.contains("write_scene") && instructions.contains("artifact"),
        "{instructions}"
    );

    let core = s.core.as_ref().unwrap();
    until("the WS hello", 5000, async || {
        core.agents()
            .list()
            .iter()
            .any(|a| a.client == "claude-test")
            .then_some(())
    })
    .await;
    for text in ["a", "b"] {
        s.api(
            "POST",
            "/api/comments",
            Some(json!({"sequence": s.seq, "comment": {"at": 0, "text": text}})),
        )
        .await;
    }
    let (st, b) = s
        .api(
            "POST",
            "/api/send-to-agent",
            Some(json!({"sequence": s.seq, "mode": "connected"})),
        )
        .await;
    assert_eq!(st, 200, "{b}");
    let params = until("the channel notification", 5000, async || {
        s.mcp
            .custom()
            .into_iter()
            .find(|(m, _)| m == "notifications/claude/channel")
            .map(|(_, p)| p)
    })
    .await;
    let content = params["content"].as_str().unwrap_or_default();
    assert!(content.contains("get_pending_edits"), "{params}");
    assert_eq!(params["meta"], json!({"count": "2"}));
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn get_project_get_timeline_list_assets() {
    let s = setup("claude-test").await;
    assert_eq!(
        s.tool("get_project", json!({})).await.json()["project"]["name"],
        "T"
    );
    assert!(
        !s.tool("get_timeline", json!({"startSec": 0, "endSec": 10}))
            .await
            .is_error
    );
    assert_eq!(s.tool("list_assets", json!({})).await.json()[0]["id"], "av");
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_media_library_has_folders_and_lets_unused_files_go() {
    let s = setup("claude-test").await;
    assert!(
        s.tool("list_assets", json!({})).await.json()[0]
            .get("folder")
            .is_none()
    );
    let r = s
        .tool(
            "move_to_folder",
            json!({"assets": ["av"], "folder": "Interviews"}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    // Its name in any case; one of that name is not made twice.
    s.tool(
        "move_to_folder",
        json!({"assets": ["av"], "folder": "interviews"}),
    )
    .await;
    let p = s.tool("get_project", json!({})).await.json();
    assert_eq!(p["project"]["bins"].as_array().unwrap().len(), 1);
    assert_eq!(
        s.tool("list_assets", json!({"folder": "Interviews"}))
            .await
            .json()[0]["folder"],
        "Interviews"
    );
    assert!(
        !s.tool(
            "edit_folder",
            json!({"folder": "Interviews", "name": "Talks"})
        )
        .await
        .is_error
    );
    let r = s.tool("list_assets", json!({"folder": "Interviews"})).await;
    assert!(r.is_error && r.text.contains("Talks"), "{}", r.text);
    assert!(
        !s.tool("edit_folder", json!({"folder": "Talks", "remove": true}))
            .await
            .is_error
    );
    assert!(
        s.tool("edit_folder", json!({"folder": "Talks"}))
            .await
            .is_error
    );
    // Its file was never there, and nothing uses it.
    assert_eq!(
        s.tool("list_assets", json!({"show": "missing"}))
            .await
            .json()[0]["id"],
        "av"
    );
    let r = s.tool("remove_media", json!({"assets": ["av"]})).await;
    assert_eq!(r.json()["removed"], json!(["av"]), "{}", r.text);
    assert_eq!(s.tool("list_assets", json!({})).await.json(), json!([]));
    assert!(
        s.tool("relink_media", json!({"asset": "av", "path": "x.mp4"}))
            .await
            .is_error
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn get_pending_edits_labels_each_image_with_its_comment_id() {
    let s = setup("claude-test").await;
    let (_, c) = s
        .api(
            "POST",
            "/api/comments",
            Some(json!({"sequence": s.seq, "comment": {"at": 0, "text": "a"}})),
        )
        .await;
    let cid = c["comment"]["id"].as_str().unwrap().to_string();
    let r = s.tool("get_pending_edits", json!({})).await;
    let i = r.content.iter().position(|x| x["type"] == "image").unwrap();
    assert_eq!(
        r.content[i - 1],
        json!({"type": "text", "text": format!("comment {cid}")})
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_ops_rejects_the_internal_index_field_r19() {
    let s = setup("claude-test").await;
    let r = s
        .tool("apply_ops", json!({"ops": [{"op": "addMarker", "sequence": s.seq, "index": 0, "marker": {"at": 0, "label": "x", "kind": "marker"}}]}))
        .await;
    assert!(r.is_error);
    assert!(r.text.contains("index"), "{}", r.text);
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn recovers_when_the_core_restarts_on_a_new_port() {
    let mut s = setup("claude-test").await;
    assert!(!s.tool("get_project", json!({})).await.is_error);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let old = s.core().port;
    s.core.take().unwrap().shutdown().await.unwrap();
    let next = core_in(s.home.path(), Some(s.dir.clone())).await;
    assert_ne!(next.port, old);
    let r = s.tool("get_project", json!({})).await;
    assert!(!r.is_error, "{}", r.text);
    assert_eq!(r.json()["project"]["name"], "T");
    // the WS re-registers (hello) with the new core
    until("the agent on the new core", 5000, async || {
        next.agents()
            .list()
            .iter()
            .any(|a| a.client == "claude-test")
            .then_some(())
    })
    .await;
    next.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_first_connect_is_not_cached() {
    let home = Tmp::new("ovs-home-");
    let core = core_in(home.path(), None).await;
    let h = home.path().to_path_buf();
    let port = core.port;
    // live core, bad token: 401, no fallback
    tokio::task::spawn_blocking(move || {
        write_session(
            &h,
            &Session {
                port,
                token: "wrong".into(),
                pid: std::process::id(),
                version: None,
            },
        )
    })
    .await
    .unwrap()
    .unwrap();
    let mcp = Mcp::connect("c", opts_for(home.path())).await;
    let bad = mcp.tool("get_project", json!({})).await;
    assert!(bad.is_error);
    let (h, token) = (home.path().to_path_buf(), core.token.clone());
    tokio::task::spawn_blocking(move || {
        write_session(
            &h,
            &Session {
                port,
                token,
                pid: std::process::id(),
                version: None,
            },
        )
    })
    .await
    .unwrap()
    .unwrap();
    let good = mcp.tool("list_assets", json!({})).await;
    assert!(!good.text.contains("Unauthorized"), "{}", good.text);
    mcp.close().await;
    core.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_edit_on_a_5000_item_sequence_is_one_lookup_and_no_big_answer() {
    let s = setup("claude-test").await;
    let ops: Vec<Value> = (0..5000)
        .map(|i| json!({"op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip(&format!("k{i}"), i * 10, 10)}))
        .collect();
    let (st, b) = s
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": ops})),
        )
        .await;
    assert_eq!(st, 200, "{b}");
    s.tool("set_volume", json!({"item": "k4000", "db": -3}))
        .await; // warm: fps cache, index
    let client = s.mcp.server.client().await.unwrap();
    let before = client.request_log().len();
    let r = s
        .tool("set_volume", json!({"item": "k4001", "db": -6}))
        .await;
    assert!(!r.is_error, "{}", r.text);
    let sent: Vec<String> = client.request_log()[before..].to_vec();
    let lookups = sent
        .iter()
        .filter(|l| l.starts_with("GET /api/item/"))
        .count();
    assert_eq!(lookups, 1, "{sent:?}");
    assert!(
        !sent.iter().any(|l| l.starts_with("GET /api/sequence/")),
        "{sent:?}"
    );
    assert_eq!(sent.len(), 2, "one lookup and one edit: {sent:?}");
    // Not timed: a busy PC takes ten times as long. What it costs is what is read and said, and that does not grow.
    assert!(r.text.len() < 2000, "{}", r.text.len());
    s.close().await;
}

// --- who has the project: an agent in its own app, or the one in OVS while it works -------------------------------

/// The first edit takes the project for this side; reading takes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn an_outside_agent_takes_control_with_its_first_edit() {
    let s = setup("claude-test").await;
    assert!(!s.tool("get_project", json!({})).await.is_error);
    let (_, c) = s.api("GET", "/api/control", None).await;
    assert_eq!(c["owner"], "none", "reading takes nothing");
    let r = s.tool("begin_run", json!({ "description": "trim" })).await;
    assert!(!r.is_error, "{}", r.text);
    let (_, c) = s.api("GET", "/api/control", None).await;
    assert_eq!(c["owner"], "external");
    let (_, w) = s.api("GET", "/api/agent-work", None).await;
    assert_eq!(w["editing"][0]["side"], "external");
    s.close().await;
}

fn node() -> std::path::PathBuf {
    ovs_core::process::resolve_program("node".as_ref(), std::env::var_os("PATH").as_deref(), None)
        .expect("node on the PATH")
}

/// While the agent in OVS works, an outside agent's edits are refused with what the user can do, and OVS shows its
/// question. Let on, the same edit goes through.
#[tokio::test(flavor = "multi_thread")]
async fn while_the_agent_in_ovs_works_outside_edits_are_refused_with_what_to_do() {
    let s = setup("claude-test").await;
    // An agent that never answers: the message stays at work.
    let command = format!("\"{}\" -e \"setInterval(()=>{{}},1000)\"", node().display());
    let (st, _) = s
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "agent": "custom", "customCommand": command })),
        )
        .await;
    assert_eq!(st, 200);
    let (st, v) = s
        .api("POST", "/api/chat/prompt", Some(json!({ "text": "hi" })))
        .await;
    assert_eq!(st, 200, "{v}");
    let r = s.tool("begin_run", json!({ "description": "trim" })).await;
    assert!(r.is_error);
    assert!(r.text.contains("\"Hand over\""), "{}", r.text);
    assert!(
        !s.tool("get_timeline", json!({})).await.is_error,
        "reading still works"
    );
    let (_, c) = s.api("GET", "/api/control", None).await;
    assert_eq!(c["owner"], "inApp");
    assert_eq!(c["request"]["client"], "claude-test");

    s.api("POST", "/api/control", Some(json!({ "owner": "external" })))
        .await;
    assert!(
        !s.tool("begin_run", json!({ "description": "trim" }))
            .await
            .is_error
    );
    s.close().await;
}

/// The MCP server OVS starts for the chat edits as the agent in OVS, says so in the list and on its runs, and is
/// refused once the project went to an outside agent.
#[tokio::test(flavor = "multi_thread")]
async fn the_mcp_server_of_the_chat_edits_as_the_agent_in_ovs() {
    let s = setup("claude-test").await;
    let inapp = Mcp::connect(
        "claude-in-ovs",
        McpOpts {
            in_app: true,
            ..opts_for(s.home.path())
        },
    )
    .await;
    assert!(
        !inapp
            .tool("begin_run", json!({ "description": "a" }))
            .await
            .is_error
    );
    let (_, c) = s.api("GET", "/api/control", None).await;
    assert_eq!(c["owner"], "inApp");
    let (_, w) = s.api("GET", "/api/agent-work", None).await;
    assert_eq!(w["editing"][0]["side"], "inApp");
    let (_, a) = s.api("GET", "/api/agents", None).await;
    let of = |name: &str| {
        a["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["client"] == name)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(of("claude-in-ovs")["inApp"], true, "{a}");
    s.api("POST", "/api/control", Some(json!({ "owner": "external" })))
        .await;
    assert!(inapp.tool("end_run", json!({})).await.is_error);
    inapp.close().await;
    s.close().await;
}

/// Live check (2026-12-07): an agent could not add a second video track. `apply_ops` with `addTrack` failed on every
/// shape it guessed, with an error that did not say the right one, and `add_scene` took only track ids. Now there is an
/// `add_track` tool, tools that take a track take its name too, and the addTrack error spells out its shape.
#[tokio::test(flavor = "multi_thread")]
async fn add_track_makes_a_track_and_tools_accept_track_names() {
    let s = setup("claude-test").await;
    let r = s.tool("add_track", json!({"kind": "video"})).await;
    assert!(!r.is_error, "{}", r.text);
    let made = r.json();
    assert_eq!(made["kind"], "video");
    assert_eq!(made["name"], "V2");
    let id = made["id"].as_str().unwrap().to_string();
    let (_, sq) = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await;
    let names: Vec<&str> = sq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"V2"), "{names:?}");
    // By name ("V2", any case) as well as by id.
    let sc = s
        .tool(
            "add_scene",
            json!({"src": "scenes/a.tsx", "track": "v2", "startSec": 0, "durationSec": 2}),
        )
        .await;
    assert!(!sc.is_error, "{}", sc.text);
    let (_, sq) = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await;
    let v2 = sq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == id.as_str())
        .unwrap();
    assert_eq!(v2["items"].as_array().unwrap().len(), 1);
    // A name that is not there says which tracks there are.
    let bad = s
        .tool(
            "add_scene",
            json!({"src": "scenes/a.tsx", "track": "V9", "startSec": 0, "durationSec": 2}),
        )
        .await;
    assert!(bad.is_error);
    assert!(
        bad.text.contains("V2") && bad.text.contains("V1"),
        "{}",
        bad.text
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_add_track_op_says_the_right_shape() {
    let s = setup("claude-test").await;
    let r = s
        .tool("apply_ops", json!({"ops": [{"op": "addTrack", "sequence": s.seq, "track": {"kind": "video", "name": "V2"}}]}))
        .await;
    assert!(r.is_error);
    assert!(
        r.text.contains("kind") && r.text.contains("name") && r.text.contains("add_track"),
        "{}",
        r.text
    );
    s.close().await;
}

/// Live check (2026-12-07): write_scene("red-box.tsx") writes scenes/red-box.tsx, but add_scene("red-box.tsx") put
/// the bare name on the timeline and the preview could not find it. A bare name means the file under scenes/.
#[tokio::test(flavor = "multi_thread")]
async fn add_scene_takes_the_bare_name_write_scene_took() {
    let s = setup("claude-test").await;
    let sc = s
        .tool(
            "add_scene",
            json!({"src": "red-box.tsx", "track": s.v1, "startSec": 0, "durationSec": 1}),
        )
        .await;
    assert!(!sc.is_error, "{}", sc.text);
    let (_, sq) = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await;
    let v1 = sq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == s.v1.as_str())
        .unwrap();
    let scene = v1["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["type"] == "scene")
        .unwrap();
    assert_eq!(scene["src"], "scenes/red-box.tsx");
    s.close().await;
}

/// Model store tools (Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md): verified models by what they do,
/// each with its status for this PC.
#[tokio::test(flavor = "multi_thread")]
async fn find_models_by_capability() {
    let s = setup("claude-test").await;
    let r = s
        .tool(
            "find_models",
            json!({"capability": "speech-to-text", "source": "verified"}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    let cards = r.json()["models"].as_array().unwrap().clone();
    assert_eq!(cards.len(), 1, "{}", r.text);
    let m = &cards[0];
    assert_eq!(
        (m["id"].as_str(), m["source"].as_str()),
        (Some("whisper-turbo"), Some("verified"))
    );
    assert!(
        m["status"].is_string() && m["sizeGb"].is_number() && m["remoteCode"] == false,
        "{m}"
    );
    assert!(m["why"].is_string(), "{m}");
    s.close().await;
}

/// VFX tools (Open-VFX-Studio-dev specs/2026-12-07-vfx-compositing-design.md): without the model they need, they say
/// which one to install.
#[tokio::test(flavor = "multi_thread")]
async fn vfx_tools_say_which_model_to_install() {
    let s = setup("claude-test").await;
    let (st, b) = s
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [
        {"op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip("c1", 0, 90)}]})),
        )
        .await;
    assert_eq!(st, 200, "{b}");
    let r = s
        .tool("find_objects", json!({"item": "c1", "query": "cup"}))
        .await;
    assert!(
        r.is_error && r.text.contains("install_model grounding-dino-tiny"),
        "{}",
        r.text
    );
    let r = s
        .tool("make_mask", json!({"item": "c1", "method": "cutout"}))
        .await;
    assert!(
        r.is_error && r.text.contains("install_model birefnet"),
        "{}",
        r.text
    );
    s.close().await;
}

/// Generator tools (Open-VFX-Studio-dev specs/2026-12-07-generator-design.md): the agent lists models by what they do,
/// installs one, and generates. Here nothing is installed, so generate says so with the size.
#[tokio::test(flavor = "multi_thread")]
async fn generator_tools_list_models_by_capability_and_say_when_one_is_not_installed() {
    let s = setup("claude-test").await;
    let r = s
        .tool("list_models", json!({"capability": "speech-to-text"}))
        .await;
    assert!(!r.is_error, "{}", r.text);
    let ids: Vec<String> = r.json()["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, vec!["whisper-turbo"]);
    let m = &r.json()["models"][0];
    assert_eq!(m["installed"], false);
    assert_eq!(m["makes"], "captions: speech-to-text, captions");
    assert_eq!(m["notes"], "none yet");
    let m = s
        .tool("inspect_model", json!({"model": "whisper-turbo"}))
        .await
        .json();
    assert!(m["inputs"].is_array() && m["diskGb"].is_number());
    // How to use it, from its official documentation (with the link), so agents prompt it well.
    assert!(
        m["guide"].as_str().is_some_and(|g| g.contains("https://")),
        "{m}"
    );
    let listed = s.tool("list_models", json!({})).await.json();
    // Two generators (Z-Image Turbo of the collection, Whisper) and the four VFX models. The three control detectors (ViTPose, DWPose, Depth Anything) make
    // control maps, not media: they are listed apart, for make_control_map, and generate refuses them.
    assert_eq!(listed["models"].as_array().unwrap().len(), 6, "{listed}");
    let detectors: Vec<&str> = listed["controlDetectors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        detectors,
        ["depth-anything-v2-small", "dwpose", "vitpose"],
        "{listed}"
    );
    assert_eq!(listed["controlDetectors"][0]["installed"], false);
    let g = s
        .tool(
            "generate",
            json!({"model": "vitpose", "inputs": {"source": "x"}}),
        )
        .await;
    assert!(
        g.is_error && g.text.contains("make_control_map"),
        "{}",
        g.text
    );
    let g = s
        .tool(
            "generate",
            json!({"model": "z-image-turbo", "inputs": {"prompt": "a red bicycle"}}),
        )
        .await;
    assert!(
        g.is_error && g.text.contains("not installed") && g.text.contains("install_model"),
        "{}",
        g.text
    );
    s.close().await;
}

/// get_job can wait for the job to end (agents polled it ~30 times in a live run).
#[tokio::test(flavor = "multi_thread")]
async fn get_job_waits_for_the_end() {
    let s = setup("claude-test").await;
    let seq = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .1;
    let cc = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "caption")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, b) = s.api("POST", "/api/ops", Some(json!({"actor": human(), "ops": [
        {"op": "addItem", "sequence": s.seq, "track": cc, "item": {"type": "caption", "start": 0, "duration": 60, "text": "wait", "style": "default"}}]}))).await;
    assert_eq!(st, 200, "{b}");
    let out = s.dir.join("wait test.mp4");
    let r = s
        .tool(
            "render",
            json!({"preset": "preview", "outFile": out.to_string_lossy()}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    let id = r.json()["id"].as_str().unwrap().to_string();
    let j = s.tool("get_job", json!({"id": id, "waitSec": 60})).await;
    assert!(!j.is_error, "{}", j.text);
    let state = j.json()["state"].as_str().unwrap().to_string();
    assert!(
        ["done", "failed", "cancelled"].contains(&state.as_str()),
        "{state}"
    );
    s.close().await;
}

/// A job Hugging Face refused says why in fields (what to open), not only in words: get_job passes them on.
#[tokio::test(flavor = "multi_thread")]
async fn get_job_carries_the_refusal() {
    use ovs_core::{JobError, JobSpec};
    let s = setup("claude-test").await;
    let job = s.core.as_ref().unwrap().service().jobs().add(JobSpec::new(
        "model-install",
        "Install",
        false,
        |_ctx| async {
            Err(JobError::Refused {
                code: "AcceptTerms".into(),
                message: "Accept the terms.".into(),
                url: Some("https://huggingface.co/org/model".into()),
                settings: None,
            })
        },
    ));
    let j = s
        .tool("get_job", json!({"id": job.id, "waitSec": 10}))
        .await;
    assert!(!j.is_error, "{}", j.text);
    let j = j.json();
    assert_eq!(j["state"], "failed", "{j}");
    assert_eq!(j["error"], "Accept the terms.");
    assert_eq!(j["errorCode"], "AcceptTerms");
    assert_eq!(j["errorUrl"], "https://huggingface.co/org/model");
    assert!(j.get("errorSettings").is_none(), "{j}");
    s.close().await;
}

/// Stop in OVS reaches a connected agent at once, as a channel event it acts on.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_reaches_the_agent_as_a_channel_event() {
    let s = setup("claude-test").await;
    let core = s.core.as_ref().unwrap();
    until("the WS hello", 5000, async || {
        core.agents()
            .list()
            .iter()
            .any(|a| a.client == "claude-test")
            .then_some(())
    })
    .await;
    let (st, b) = s.api("POST", "/api/agent-work/stop", Some(json!({}))).await;
    assert_eq!(st, 200, "{b}");
    let params = until("the stop notification", 5000, async || {
        s.mcp
            .custom()
            .into_iter()
            .find(|(m, p)| m == "notifications/claude/channel" && p["meta"]["kind"] == "stopped")
            .map(|(_, p)| p)
    })
    .await;
    assert!(
        params["content"]
            .as_str()
            .unwrap()
            .starts_with("The user pressed Stop in OVS."),
        "{params}"
    );
    // Edits now say so plainly.
    let r = s
        .tool("add_marker", json!({"atSec": 1, "label": "x"}))
        .await;
    assert!(r.is_error);
    assert!(
        r.text.starts_with("The user pressed Stop in OVS."),
        "{}",
        r.text
    );
    s.close().await;
}

/// run_chain end to end: the steps run in the core, and waitSec answers when the chain ends.
#[tokio::test(flavor = "multi_thread")]
async fn run_chain_runs_steps_and_waits() {
    let s = setup("claude-test").await;
    let r = s
        .tool(
            "run_chain",
            json!({"label": "marks", "waitSec": 20, "steps": [
                {"id": "t", "tool": "add_track", "args": {"kind": "video", "name": "Titles"}},
                {"tool": "add_marker", "args": {"atSec": 1, "label": {"$from": "t", "path": "name"}}}
            ]}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    let v = r.json();
    assert_eq!(v["job"]["state"], "done", "{v}");
    assert!(v["runId"].is_string());
    let st = s.tool("get_status", json!({})).await.json();
    assert_eq!(st["chains"], json!([]), "{st}");
    s.close().await;
}

/// cancel_job: a connection's own jobs only, told by the id its requests carry.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_job_takes_only_this_connections_jobs() {
    let s = setup("claude-test").await;
    let steps = json!([{"tool": "add_marker", "args": {"atSec": 1, "label": "x"}}]);
    let r = s
        .tool(
            "run_chain",
            json!({"label": "mine", "waitSec": 20, "steps": steps}),
        )
        .await;
    let mine = r.json()["job"]["id"].clone();
    let r = s.tool("cancel_job", json!({ "id": mine })).await;
    assert!(!r.is_error, "{}", r.text);
    assert_eq!(r.json()["state"], "done");
    assert!(r.text.contains("finished already"), "{}", r.text);
    // One the user started (the studio sends no id).
    let core = s.core.as_ref().unwrap();
    let spec = ovs_core::jobs::JobSpec::new("render", "a.mp4", true, |ctx| async move {
        ctx.cancel_token().cancelled().await;
        Ok(Value::Null)
    });
    let theirs = core.service().jobs().add(spec).id;
    let r = s.tool("cancel_job", json!({ "id": theirs })).await;
    assert!(r.is_error, "{}", r.text);
    assert!(r.text.contains("is not your job"), "{}", r.text);
    let j = core.service().jobs().get(&theirs).unwrap();
    assert!(j.state.is_live(), "{j:?}");
    core.service().jobs().cancel(&theirs);
    s.close().await;
}

/// Stop ends the agent's runs; once the user lets agents edit again, its edits work without naming the old run.
#[tokio::test(flavor = "multi_thread")]
async fn after_stop_and_resume_edits_work_again() {
    let s = setup("claude-test").await;
    let core = s.core.as_ref().unwrap();
    until("the WS hello", 5000, async || {
        core.agents()
            .list()
            .iter()
            .any(|a| a.client == "claude-test")
            .then_some(())
    })
    .await;
    assert!(
        !s.tool("begin_run", json!({"description": "cut"}))
            .await
            .is_error
    );
    s.api("POST", "/api/agent-work/stop", Some(json!({}))).await;
    until("the stop notification", 5000, async || {
        s.mcp
            .custom()
            .into_iter()
            .find(|(m, p)| m == "notifications/claude/channel" && p["meta"]["kind"] == "stopped")
            .map(|_| ())
    })
    .await;
    s.api("POST", "/api/agent-work/resume", Some(json!({})))
        .await;
    let r = s
        .tool("add_marker", json!({"atSec": 1, "label": "again"}))
        .await;
    assert!(!r.is_error, "{}", r.text);
    assert!(
        !s.tool("begin_run", json!({"description": "next"}))
            .await
            .is_error
    );
    let r = s
        .tool("add_marker", json!({"atSec": 2, "label": "in the new run"}))
        .await;
    assert!(!r.is_error, "{}", r.text);
    s.close().await;
}

/// In developer mode the MCP server's instructions say the user is developing OVS itself.
#[test]
fn developer_mode_is_in_the_instructions() {
    let home = Tmp::new("ovs-home-");
    assert!(!ovs_mcp::tools::instructions_for(home.path()).contains("Developer mode is on"));
    std::fs::write(
        home.path().join("settings.json"),
        r#"{"developerMode": true}"#,
    )
    .unwrap();
    let text = ovs_mcp::tools::instructions_for(home.path());
    assert!(text.starts_with("Open VFX Studio (OVS)"), "{text}");
    assert!(text.contains("Developer mode is on"), "{text}");
}

/// Agents make and open projects (spec: 2026-12-07-agent-project-tools-design.md): new_project makes and opens one,
/// open_project switches back, list_projects shows both, and edits after a switch land in the project now open.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_makes_and_opens_projects() {
    let s = setup("claude-test").await;
    let first = s.dir.to_string_lossy().into_owned();
    let list = s.tool("list_projects", json!({})).await.json();
    assert_eq!(list["open"], json!(first), "{list}");
    assert!(
        list["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["dir"] == json!(first) && p["exists"] == true),
        "{list}"
    );
    let second = s
        .root
        .path()
        .join("새 프로젝트")
        .to_string_lossy()
        .into_owned();
    let r = s
        .tool(
            "new_project",
            json!({"dir": second, "name": "Launch", "fps": 24}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    // The answer is a summary: a big project whole ran to hundreds of thousands of characters.
    let made = r.json();
    assert_eq!(
        (&made["name"], &made["dir"], &made["fps"], &made["width"]),
        (&json!("Launch"), &json!(second), &json!(24), &json!(1920)),
        "{made}"
    );
    assert!(made.get("project").is_none(), "{made}");
    assert_eq!(made["assets"], 0);
    let p = s.tool("get_project", json!({})).await.json();
    assert_eq!(p["project"]["name"], "Launch", "{p}");
    assert_eq!(p["dir"], json!(second));
    // An edit goes to the new project's sequence (not one remembered from the first project).
    let r = s
        .tool("add_marker", json!({"atSec": 1, "label": "in launch"}))
        .await;
    assert!(!r.is_error, "{}", r.text);
    let r = s
        .tool(
            "add_scene",
            json!({"src": "a", "track": "V1", "startSec": 2, "durationSec": 3}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    let r = s.tool("open_project", json!({"dir": first})).await;
    assert!(!r.is_error, "{}", r.text);
    let again = s.tool("open_project", json!({"dir": second})).await.json();
    let main = &again["sequences"][0];
    assert_eq!(
        (
            &main["lengthSec"],
            &main["tracks"],
            &main["clips"],
            &main["markers"],
            &main["pendingComments"],
            &main["main"]
        ),
        (
            &json!(5.0),
            &json!(3),
            &json!(1),
            &json!(1),
            &json!(0),
            &json!(true)
        ),
        "{again}"
    );
    for tool in ["get_timeline", "list_assets", "get_project"] {
        assert!(again["next"].as_str().unwrap().contains(tool), "{again}");
    }
    let r = s.tool("open_project", json!({"dir": first})).await;
    assert!(!r.is_error, "{}", r.text);
    let p = s.tool("get_project", json!({})).await.json();
    assert_eq!(p["project"]["name"], "T", "{p}");
    let t = s.tool("get_timeline", json!({})).await.json();
    assert_eq!(t["id"], json!(s.seq), "{t}");
    let list = s.tool("list_projects", json!({})).await.json();
    let dirs: Vec<&str> = list["projects"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["dir"].as_str())
        .collect();
    assert!(
        dirs.contains(&first.as_str()) && dirs.contains(&second.as_str()),
        "{list}"
    );
    s.close().await;
}

/// A project of the user's files without a folder (it goes beside their others), and the list of recent ones put right:
/// one found again after it was moved, one taken off.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_starts_from_files_and_tidies_the_list() {
    let s = setup("claude-test").await;
    let photo = s.root.path().join("해변.png");
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    std::fs::write(
        &photo,
        base64::engine::general_purpose::STANDARD
            .decode(png)
            .unwrap(),
    )
    .unwrap();
    let gone = s.root.path().join("gone.mp4");
    let r = s.tool("new_project", json!({"files": [photo, gone]})).await;
    assert!(!r.is_error, "{}", r.text);
    let made = r.json();
    let beside = s.dir.parent().unwrap().join("해변");
    assert_eq!(
        (&made["name"], &made["dir"], &made["assets"]),
        (&json!("해변"), &json!(beside), &json!(1)),
        "{made}"
    );
    assert_eq!(made["sequences"][0]["clips"], 1, "{made}");
    assert_eq!(made["refused"][0]["why"], "missing", "{made}");
    let r = s.tool("new_project", json!({"fps": 24})).await;
    assert!(r.is_error && r.text.contains("name"), "{}", r.text);
    let r = s.tool("new_project", json!({"copyOf": "open"})).await;
    assert!(r.is_error && r.text.contains("dir"), "{}", r.text);

    let first = s.dir.to_string_lossy().into_owned();
    s.tool("open_project", json!({"dir": first})).await;
    let moved = s.root.path().join("옮긴 곳");
    std::fs::rename(&beside, &moved).unwrap();
    let find = json!({"find": {"dir": beside, "to": moved}});
    let r = s.tool("list_projects", find).await;
    assert!(!r.is_error, "{}", r.text);
    let dirs = |v: &Value| -> Vec<Value> {
        let l = v["projects"].as_array().unwrap();
        l.iter().map(|p| p["dir"].clone()).collect()
    };
    assert!(dirs(&r.json()).contains(&json!(moved)), "{}", r.text);
    let r = s.tool("list_projects", json!({"remove": moved})).await;
    assert!(!dirs(&r.json()).contains(&json!(moved)), "{}", r.text);
    assert!(moved.join("project.json").exists(), "its files stay");
    let r = s.tool("list_projects", json!({"remove": moved})).await;
    assert!(
        r.is_error && r.text.contains("not in the list"),
        "{}",
        r.text
    );
    s.close().await;
}

/// With no project open, the error says how to go on.
#[tokio::test(flavor = "multi_thread")]
async fn no_project_says_how_to_open_or_make_one() {
    let home = Tmp::new("ovs-home-");
    let core = core_in(home.path(), None).await;
    let mcp = Mcp::connect("claude-test", opts_for(home.path())).await;
    let r = mcp.tool("get_timeline", json!({})).await;
    assert!(r.is_error);
    assert!(
        r.text
            .contains("make one with new_project, or ask the user")
            && r.text.contains("open_project"),
        "{}",
        r.text
    );
    let list = mcp.tool("list_projects", json!({})).await.json();
    assert_eq!(list["open"], Value::Null, "{list}");
    mcp.close().await;
    core.shutdown().await.unwrap();
}

/// After Stop, an agent cannot switch the user's project either.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_agent_cannot_open_or_make_projects() {
    let s = setup("claude-test").await;
    let (st, b) = s.api("POST", "/api/agent-work/stop", Some(json!({}))).await;
    assert_eq!(st, 200, "{b}");
    let other = s.root.path().join("other").to_string_lossy().into_owned();
    for (tool, args) in [
        ("new_project", json!({"dir": other, "name": "X"})),
        ("open_project", json!({"dir": s.dir.to_string_lossy()})),
    ] {
        let r = s.tool(tool, args).await;
        assert!(r.is_error, "{tool}");
        assert!(
            r.text.starts_with("The user pressed Stop in OVS."),
            "{tool}: {}",
            r.text
        );
    }
    assert!(!s.root.path().join("other").join("project.json").exists());
    s.close().await;
}

/// write_model reaches the core's /api/models/agent as the agent, and its answers come back as the agent needs them
/// (what to fix; Stop). The waitingForUser answer is the one install_hf_model gives.
#[tokio::test(flavor = "multi_thread")]
async fn write_model_hands_the_model_to_ovs_and_says_when_the_user_must_answer() {
    let s = setup("claude-test").await;
    let r = s
        .tool(
            "write_model",
            json!({
                "recipe": {"id": "Bad Id", "name": "X", "kind": "audio", "output": "audio", "vramGb": 1,
                           "python": {"packages": []}, "files": [], "inputs": []},
                "adapter": "def generate(inputs, out, report):\n    return {}\n",
                "example": {}
            }),
        )
        .await;
    assert!(r.is_error, "{}", r.text);
    assert!(r.text.contains("notes.leavesOut"), "{}", r.text);
    let r = s
        .tool(
            "write_model",
            json!({
                "recipe": {"id": "Bad Id", "name": "X", "kind": "audio", "output": "audio", "vramGb": 1,
                           "python": {"packages": []}, "files": [], "inputs": []},
                "adapter": "def generate(inputs, out, report):\n    return {}\n",
                "example": {}, "notes": {"leavesOut": []}
            }),
        )
        .await;
    assert!(r.is_error, "{}", r.text);
    assert!(r.text.contains("recipe.id"), "{}", r.text);
    let (st, b) = s.api("POST", "/api/agent-work/stop", Some(json!({}))).await;
    assert_eq!(st, 200, "{b}");
    let r = s
        .tool(
            "write_model",
            json!({"recipe": {"id": "ok-model"}, "adapter": "def generate(i, o, r): pass", "example": {},
                   "notes": {"leavesOut": []}}),
        )
        .await;
    assert!(r.is_error);
    assert!(
        r.text.starts_with("The user pressed Stop in OVS."),
        "{}",
        r.text
    );
    s.close().await;
}

/// Motion graphics 2, goal 6: the agent lists OVS's example scenes and reads one's source.
#[tokio::test(flavor = "multi_thread")]
async fn get_scene_example_lists_them_and_gives_one_source() {
    let s = setup("claude-test").await;
    let all = s.tool("get_scene_example", json!({})).await;
    assert!(!all.is_error, "{}", all.text);
    let names: Vec<String> = all.json()["examples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_string())
        .collect();
    assert!(
        names.contains(&"product-spin-3d.html".to_string()),
        "{names:?}"
    );
    let one = s
        .tool("get_scene_example", json!({"name": "product-spin-3d.html"}))
        .await;
    assert!(!one.is_error, "{}", one.text);
    assert!(
        one.json()["files"]["product-spin-3d.html"]
            .as_str()
            .unwrap()
            .contains("from 'three'")
    );
    let none = s.tool("get_scene_example", json!({"name": "nope"})).await;
    assert!(none.is_error);
    assert!(
        none.text.contains("get_scene_example without a name"),
        "{}",
        none.text
    );
    s.close().await;
}

/// The agent guide's topics: the list, then one topic's text (the same for every agent).
#[tokio::test(flavor = "multi_thread")]
async fn get_guide_lists_topics_and_gives_one() {
    let s = setup("claude-test").await;
    let all = s.tool("get_guide", json!({})).await;
    assert!(!all.is_error, "{}", all.text);
    let names: Vec<String> = all.json()["topics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"3d-lottie".to_string()), "{names:?}");
    let one = s.tool("get_guide", json!({"topic": "vfx"})).await;
    assert!(!one.is_error, "{}", one.text);
    assert!(
        one.json()["text"]
            .as_str()
            .unwrap()
            .contains("find_objects")
    );
    let none = s.tool("get_guide", json!({"topic": "nope"})).await;
    assert!(none.is_error);
    s.close().await;
}

/// A stand-in for a newer OVS: answers every request with 200 and `body` (its `/api/health`).
async fn newer_core(body: Value) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = l.local_addr().unwrap().port();
    let body = body.to_string();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let res = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = c.write_all(res.as_bytes()).await;
            });
        }
    });
    port
}

/// OVS was updated while this agent session kept its connection (its `ovs mcp` is the old build): the tool call says
/// to reconnect, at once, and does not open OVS again (it is open).
#[tokio::test(flavor = "multi_thread")]
async fn an_updated_ovs_asks_the_agent_to_reconnect_instead_of_opening_ovs_again() {
    let home = Tmp::new("ovs-home-");
    let port = newer_core(json!({ "ok": true, "version": "999.0.0" })).await;
    let h = home.path().to_path_buf();
    tokio::task::spawn_blocking(move || {
        write_session(
            &h,
            &Session {
                port,
                token: "t".into(),
                pid: std::process::id(),
                version: Some("999.0.0".into()),
            },
        )
    })
    .await
    .unwrap()
    .unwrap();
    let spawned = Arc::new(AtomicUsize::new(0));
    let sp = spawned.clone();
    let mut opts = opts_for(home.path());
    opts.connect.spawn = Some(Arc::new(move |_: &ovs_core::SpawnSpec| {
        sp.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }));
    let mcp = Mcp::connect("c", opts).await;
    let t = Instant::now();
    let r = mcp.tool("get_status", json!({})).await;
    assert!(r.is_error);
    assert!(
        r.text.contains("updated") && r.text.contains("999.0.0") && r.text.contains("/mcp"),
        "{}",
        r.text
    );
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    assert_eq!(spawned.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// The same when OVS was closed at the first call: opening it starts the newer app, whose core this old connection never
/// takes. It says so as soon as that core is up, and does not wait for one of its own version until the time is over.
#[tokio::test(flavor = "multi_thread")]
async fn an_updated_ovs_that_was_closed_asks_the_agent_to_reconnect_once_it_opened() {
    let home = Tmp::new("ovs-home-");
    let port = newer_core(json!({ "ok": true, "version": "999.0.0" })).await;
    let h = home.path().to_path_buf();
    let mut opts = opts_for(home.path());
    opts.connect.timeout = Some(Duration::from_secs(20));
    opts.connect.spawn = Some(Arc::new(move |_: &ovs_core::SpawnSpec| {
        write_session(
            &h,
            &Session {
                port,
                token: "t".into(),
                pid: std::process::id(),
                version: Some("999.0.0".into()),
            },
        )
    }));
    let mcp = Mcp::connect("c", opts).await;
    let t = Instant::now();
    let r = mcp.tool("get_status", json!({})).await;
    assert!(r.is_error);
    assert!(
        r.text.contains("updated") && r.text.contains("999.0.0") && r.text.contains("/mcp"),
        "{}",
        r.text
    );
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

/// A client on the 2026-07-28 MCP protocol (Claude Code now) sends no `notifications/initialized`: it still shows in
/// OVS as a connected agent once it talks to this server, so the studio's chip says connected.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_without_the_initialized_notification_still_shows_as_connected() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let home = Tmp::new("ovs-home-");
    let core = core_in(home.path(), None).await;
    let (a, b) = tokio::io::duplex(1 << 20);
    let server = ovs_mcp::OvsMcp::new(opts_for(home.path()));
    let s = server.clone();
    tokio::spawn(async move {
        use rmcp::ServiceExt;
        if let Ok(r) = s.service().serve(b).await {
            let _ = r.waiting().await;
        }
    });
    let (rd, mut wr) = tokio::io::split(a);
    let mut lines = BufReader::new(rd).lines();
    let mut send = async |v: Value| {
        wr.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    };
    send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2026-07-28", "capabilities": {},
        "clientInfo": {"name": "modern-client", "version": "1"}}}),
    )
    .await;
    let first = lines.next_line().await.unwrap().unwrap();
    let first: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(first["id"], 1, "{first}");
    // It says which OVS it is.
    let version = &first["result"]["serverInfo"]["version"];
    assert_eq!(version, env!("CARGO_PKG_VERSION"), "{first}");
    send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).await;
    let listed = lines.next_line().await.unwrap().unwrap();
    assert!(listed.contains("\"id\":2"), "{listed}");
    until("the modern client on the core", 5000, async || {
        core.agents()
            .list()
            .iter()
            .any(|a| a.client == "modern-client")
            .then_some(())
    })
    .await;
    core.shutdown().await.unwrap();
}

/// A 2026-07-28 client that skips `initialize` names itself in each request's `_meta` (Claude Code now): OVS shows
/// the agent under that name, not as "agent".
#[tokio::test(flavor = "multi_thread")]
async fn a_client_named_only_in_request_meta_shows_under_its_name() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let home = Tmp::new("ovs-home-");
    let core = core_in(home.path(), None).await;
    let (a, b) = tokio::io::duplex(1 << 20);
    let server = ovs_mcp::OvsMcp::new(opts_for(home.path()));
    let s = server.clone();
    tokio::spawn(async move {
        use rmcp::ServiceExt;
        if let Ok(r) = s.service().serve(b).await {
            let _ = r.waiting().await;
        }
    });
    let (rd, mut wr) = tokio::io::split(a);
    let mut lines = BufReader::new(rd).lines();
    wr.write_all(
        format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientInfo": {"name": "meta-client", "version": "1"},
                "io.modelcontextprotocol/clientCapabilities": {}}}})
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let listed = lines.next_line().await.unwrap().unwrap();
    assert!(listed.contains("\"id\":1"), "{listed}");
    until("the meta client on the core", 5000, async || {
        let agents = core.agents().list();
        agents
            .iter()
            .any(|a| a.client == "meta-client")
            .then_some(())
    })
    .await;
    core.shutdown().await.unwrap();
}

/// Stage 2d, Decision 10: the agent makes, reads and fixes control maps. Nothing is installed here, so a map made with
/// a model detector says which recipe to install; an own detector (edges) needs none and starts a job.
#[tokio::test(flavor = "multi_thread")]
async fn control_map_tools_say_which_detector_to_install_and_reject_stray_keys() {
    let s = setup("claude-test").await;
    let (st, b) = s
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [
        {"op": "addAsset", "asset": {"id": "ref", "path": "media/ref.png", "kind": "image", "durationFrames": 0,
            "srcFps": null, "width": 16, "height": 16, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}}}]})),
        )
        .await;
    assert_eq!(st, 200, "{b}");
    let r = s
        .tool(
            "make_control_map",
            json!({"from": {"asset": "ref"}, "kind": "pose"}),
        )
        .await;
    assert!(
        r.is_error && r.text.contains("install_model vitpose"),
        "{}",
        r.text
    );
    let r = s
        .tool(
            "make_control_map",
            json!({"from": {"asset": "ref"}, "kind": "depth", "bogus": 1}),
        )
        .await;
    assert!(r.is_error, "{}", r.text);
    let r = s
        .tool("make_control_map", json!({"from": {"asset": "ref"}}))
        .await;
    assert!(r.is_error, "kind is required: {}", r.text);
    let r = s.tool("get_control_map", json!({"asset": "ref"})).await;
    assert!(r.is_error, "not a control map: {}", r.text);
    s.close().await;
}

/// `get_control_map`: the map's picture as an image block, then text JSON with kind, detector, settings, label and the
/// pose joints.
#[tokio::test(flavor = "multi_thread")]
async fn get_control_map_returns_the_picture_and_the_joints() {
    let s = setup("claude-test").await;
    let f = s.tool("get_frame", json!({"atSec": 0})).await;
    let shot = b64(f.content.iter().find(|x| x["type"] == "image").unwrap());
    std::fs::create_dir_all(s.dir.join("media")).unwrap();
    std::fs::write(s.dir.join("media").join("map.png"), &shot).unwrap();
    let pose = json!({"width": 16, "height": 16, "people": [{"body": [[0.5, 0.2]]}]});
    let (st, b) = s
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [
        {"op": "addAsset", "asset": {"id": "map", "path": "media/map.png", "kind": "image", "durationFrames": 0,
            "srcFps": null, "width": 16, "height": 16, "hasAudio": false, "vfr": false, "proxy": null, "role": "control", "of": "ref",
            "meta": {"control": {"kind": "pose", "detector": "vitpose", "settings": {}, "licence": "apache-2.0",
                "label": "Commercial", "from": {"asset": "ref"}, "pose": pose}}}}]})),
        )
        .await;
    assert_eq!(st, 200, "{b}");
    let r = s.tool("get_control_map", json!({"asset": "map"})).await;
    assert!(!r.is_error, "{}", r.text);
    let img = r
        .content
        .iter()
        .find(|x| x["type"] == "image")
        .expect("an image");
    assert_eq!(&b64(img)[1..4], b"PNG");
    let info: Value = serde_json::from_str(&r.text).unwrap();
    assert_eq!(info["kind"], "pose");
    assert_eq!(info["detector"], "vitpose");
    assert_eq!(info["label"], "Commercial");
    // The joints by name (2d UX): the nose is there, the rest of this short body is out of sight.
    assert_eq!(
        (&info["pose"]["width"], &info["pose"]["height"]),
        (&json!(16), &json!(16))
    );
    let joints = &info["pose"]["people"][0]["joints"];
    assert_eq!(joints["nose"], json!([0.5, 0.2]), "{info}");
    assert_eq!(joints["right_wrist"], Value::Null, "{info}");
    assert_eq!(joints.as_object().unwrap().len(), 18, "{info}");
    assert_eq!(info["asset"], "map");
    s.close().await;
}

/// Stage 3a: `get_recipe` over MCP answers the card and `made`; an asset without a card is explained, and
/// `make_again` refuses it with what to do (a picture OVS did not generate has no recipe).
#[tokio::test(flavor = "multi_thread")]
async fn recipe_tools_answer_the_card_and_refuse_an_asset_without_one() {
    let s = setup("claude-test").await;
    let asset = |id: &str, meta: Value| {
        json!({"op": "addAsset", "asset": {"id": id, "path": format!("media/{id}.png"), "kind": "image", "durationFrames": 0,
            "srcFps": null, "width": 16, "height": 16, "hasAudio": false, "vfr": false, "proxy": null, "meta": meta}})
    };
    let (st, b) = s
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [
                asset("fox", json!({"recipe": {"v": 1, "model": "z-image-turbo", "seed": 7}, "made": {"model": "z-image-turbo"}})),
                asset("plain", json!({}))]})),
        )
        .await;
    assert_eq!(st, 200, "{b}");
    let r = s.tool("get_recipe", json!({"asset": "fox"})).await;
    assert!(!r.is_error, "{}", r.text);
    let v: Value = serde_json::from_str(&r.text).unwrap();
    assert_eq!(v["recipe"]["seed"], 7, "{v}");
    assert_eq!(v["made"]["model"], "z-image-turbo", "{v}");
    let r = s.tool("get_recipe", json!({"asset": "plain"})).await;
    assert!(
        r.is_error && r.text.contains("no recipe card"),
        "{}",
        r.text
    );
    let r = s
        .tool("make_again", json!({"asset": "plain", "mode": "exact"}))
        .await;
    assert!(
        r.is_error && r.text.contains("no recipe card") && r.text.contains("generate"),
        "{}",
        r.text
    );
    let r = s
        .tool("make_again", json!({"asset": "fox", "mode": "again"}))
        .await;
    assert!(r.is_error, "mode is an enum: {}", r.text);
    s.close().await;
}

/// The agent saves what a model's makers say about using it, and every agent after that sees that there are notes and
/// gets them with the model; an unknown model and a field that is not one are refused.
#[tokio::test(flavor = "multi_thread")]
async fn set_model_guide_saves_notes_that_agents_get_with_the_model() {
    let s = setup("claude-test").await;
    let notes = "From https://huggingface.co/Tongyi-MAI/Z-Image-Turbo: 8 steps, guidance 0; describe light and lens.";
    let r = s
        .tool(
            "set_model_guide",
            json!({"model": "z-image-turbo", "notes": notes}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    let list = s.tool("list_models", json!({})).await;
    assert!(!list.is_error, "{}", list.text);
    let m = list.json()["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "z-image-turbo")
        .cloned()
        .unwrap();
    assert_eq!(m["notes"], "partly read", "{m}");
    let more = json!({"takes": "Make three.", "examples": [{"inputs": {"prompt": "a fox"}}]});
    let r = s
        .tool(
            "set_model_guide",
            json!({"model": "z-image-turbo", "notes": more}),
        )
        .await;
    assert!(!r.is_error, "{}", r.text);
    let m = s
        .tool("inspect_model", json!({"model": "z-image-turbo"}))
        .await
        .json();
    assert_eq!(m["notes"]["prompting"], notes, "{m}");
    assert_eq!(m["notes"]["takes"], "Make three.", "{m}");
    let r = s
        .tool(
            "set_model_guide",
            json!({"model": "z-image-turbo", "notes": {"examples": [{"inputs": {"voice": "x"}}]}}),
        )
        .await;
    assert!(r.is_error && r.text.contains("no input"), "{}", r.text);
    let r = s
        .tool(
            "set_model_guide",
            json!({"model": "no-such-model", "notes": "x"}),
        )
        .await;
    assert!(r.is_error, "{}", r.text);
    s.close().await;
}

/// When the user asks for even sound, level_audio sets each clip's volume so it plays at one loudness (-20 LUFS by
/// default, its peak kept under -1.5 dBTP), as one edit; the files are not touched.
#[tokio::test(flavor = "multi_thread")]
async fn level_audio_sets_clip_volumes_to_one_loudness() {
    let Some(ff) = std::env::var_os("OVS_FFMPEG") else {
        eprintln!("SKIP: set OVS_FFMPEG");
        return;
    };
    let s = setup("claude-test").await;
    let tone = |name: &str, peak_db: f64| {
        let p = s.dir.join(name);
        let amp = 10f64.powf(peak_db / 20.0);
        let st = std::process::Command::new(&ff)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg(format!("aevalsrc='{amp}*sin(2*PI*440*t)':s=48000:d=3"))
            .args(["-c:a", "pcm_s16le"])
            .arg(&p)
            .status()
            .unwrap();
        assert!(st.success());
        p
    };
    let (q, l) = (tone("quiet.wav", -30.0), tone("loud.wav", -8.0));
    let (_, imp) = s
        .api("POST", "/api/import", Some(json!({"paths": [q, l]})))
        .await;
    let ids: Vec<&str> = imp["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    let (_, seq) = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await;
    let a1 = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "audio")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let add = |id: &str, asset: &str, start: i64| {
        json!({"op": "addItem", "sequence": s.seq, "track": a1, "item": {"id": id, "type": "clip", "start": start,
            "asset": asset, "in": 0, "out": 60, "volumeDb": 0, "transform": transform()}})
    };
    s.api(
        "POST",
        "/api/ops",
        Some(json!({"actor": human(), "ops": [add("q", ids[0], 0), add("l", ids[1], 60)]})),
    )
    .await;
    let r = s.tool("level_audio", json!({"track": a1})).await;
    assert!(!r.is_error, "{}", r.text);
    let items = s.items(&a1).await;
    let vol = |id: &str| {
        items.iter().find(|i| i["id"] == id).unwrap()["volumeDb"]
            .as_f64()
            .unwrap()
    };
    // The quiet one comes up, the loud one goes down; 22 dB apart before, the same after.
    assert!(vol("q") > 5.0, "{items:?}");
    assert!(vol("l") < -5.0, "{items:?}");
    assert!(((vol("q") - vol("l")) - 22.0).abs() < 0.8, "{items:?}");
    assert!(r.text.contains("\"item\":\"q\""), "{}", r.text);
    // Nothing to level: said, not an error.
    let none = s.tool("level_audio", json!({"items": ["nope"]})).await;
    assert!(none.text.contains("nope"), "{}", none.text);
    s.close().await;
}

/// A clip whose volume is keyed (a fade) is levelled by moving every key by the same dB: the fade stays, and its
/// loudest key lands where a plain clip of the same sound goes (keyframes and native looks, stage 1).
#[tokio::test(flavor = "multi_thread")]
async fn level_audio_moves_a_keyed_volume_keeping_its_fade() {
    let Some(ff) = std::env::var_os("OVS_FFMPEG") else {
        eprintln!("SKIP: set OVS_FFMPEG");
        return;
    };
    let s = setup("claude-test").await;
    let p = s.dir.join("quiet.wav");
    let st = std::process::Command::new(&ff)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg("aevalsrc='0.0316*sin(2*PI*440*t)':s=48000:d=3")
        .args(["-c:a", "pcm_s16le"])
        .arg(&p)
        .status()
        .unwrap();
    assert!(st.success());
    let (_, imp) = s
        .api("POST", "/api/import", Some(json!({"paths": [p]})))
        .await;
    let asset = imp["assets"][0]["id"].as_str().unwrap().to_string();
    let (_, seq) = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await;
    let a1 = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "audio")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let add = |id: &str, start: i64, volume: Value| {
        json!({"op": "addItem", "sequence": s.seq, "track": a1, "item": {"id": id, "type": "clip", "start": start,
            "asset": asset, "in": 0, "out": 60, "volumeDb": volume, "transform": transform()}})
    };
    let fade = json!({"keys": [{"f": 0, "v": -24}, {"f": 30, "v": -4, "ease": "out"}]});
    s.api(
        "POST",
        "/api/ops",
        Some(json!({"actor": human(), "ops": [add("plain", 0, json!(0)), add("fade", 60, fade)]})),
    )
    .await;
    let r = s.tool("level_audio", json!({"track": a1})).await;
    assert!(!r.is_error, "{}", r.text);
    let items = s.items(&a1).await;
    let get = |id: &str| items.iter().find(|i| i["id"] == id).unwrap()["volumeDb"].clone();
    let plain = get("plain").as_f64().unwrap();
    assert!(plain > 5.0, "{items:?}");
    let keys = get("fade")["keys"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{items:?}"));
    assert_eq!(keys.len(), 2, "{keys:?}");
    let v = |i: usize| keys[i]["v"].as_f64().unwrap();
    assert!((v(1) - plain).abs() < 1e-6, "{keys:?} against {plain}");
    assert!((v(1) - v(0) - 20.0).abs() < 1e-6, "{keys:?}");
    assert_eq!(keys[1]["ease"], "out");
    assert_eq!(
        (keys[0]["f"].as_i64(), keys[1]["f"].as_i64()),
        (Some(0), Some(30))
    );
    s.close().await;
}
