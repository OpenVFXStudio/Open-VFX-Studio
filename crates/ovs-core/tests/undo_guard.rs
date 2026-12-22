//! Port of `packages/core/test/undoGuard.test.ts`. R35 (I1): undo of non-item effects (comments, tracks, sequences) is
//! guarded like items.
use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::Tmp;
use ovs_core::agents::AgentRegistry;
use ovs_core::comments::{AgentDeps, SendMode, send_to_agent};
use ovs_core::events::AgentInfo;

use ovs_core::service::{default_actor, system_actor};
use ovs_core::{EventBus, ProjectService, ServiceOpts};
use ovs_project::{Actor, ActorKind, CreateProjectOpts, UndoTarget};
use serde_json::{Value, json};

fn human() -> Actor {
    default_actor()
}

fn agent() -> Actor {
    Actor {
        kind: ActorKind::Agent,
        name: "claude".into(),
    }
}

struct Setup {
    svc: Arc<ProjectService>,
    seq: String,
    _tmp: Tmp,
}

impl Setup {
    async fn new() -> Setup {
        let mut opts = ServiceOpts::new(ovs_core::resolve_scene_runtime());
        opts.save_delay = Duration::from_secs(10);
        let svc = ProjectService::new(EventBus::new(), opts);
        let tmp = Tmp::new("ovs-undo-");
        svc.create(&tmp.path().join("p"), "p", CreateProjectOpts::default())
            .await
            .unwrap();
        let seq = svc.require().unwrap().1.project.main_sequence.clone();
        let s = Setup {
            svc,
            seq,
            _tmp: tmp,
        };
        s.ok(
            vec![json!({ "op": "addAsset", "asset": {
                "id": "av", "path": "a.mp4", "kind": "video", "durationFrames": 1000, "srcFps": 30, "width": 64,
                "height": 36, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}
            } })],
            &human(),
            None,
        );
        s
    }

    fn ok(&self, ops: Vec<Value>, actor: &Actor, run: Option<&str>) -> String {
        self.svc
            .apply(&ops, actor, run, None, None)
            .unwrap()
            .entry_id
            .unwrap()
    }

    fn comment(&self, id: &str) -> Value {
        json!({ "op": "addComment", "sequence": self.seq, "comment": {
            "id": id, "at": 0, "region": null, "drawing": null, "itemIds": [], "text": "fix", "screenshot": null,
            "author": "user", "status": "pending", "resolution": null, "createdAt": "now"
        } })
    }

    fn set_comment(&self, id: &str, patch: Value) -> Value {
        json!({ "op": "setComment", "sequence": self.seq, "comment": id, "patch": patch })
    }

    fn clip(&self, seq: &str, track: &str, id: &str, start: i64) -> Value {
        json!({ "op": "addItem", "sequence": seq, "track": track, "item": {
            "id": id, "type": "clip", "start": start, "asset": "av", "in": 0, "out": 30, "volumeDb": 0,
            "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 }
        } })
    }

    fn undo(&self, t: UndoTarget, force: bool) -> Value {
        json!(self.svc.undo(&t, force, &default_actor()).unwrap())
    }

    fn first_comment(&self) -> Value {
        let (_, st) = self.svc.require().unwrap();
        json!(st.sequences[&self.seq].comments[0])
    }

    fn track_items(&self, track: &str) -> Option<Vec<String>> {
        let (_, st) = self.svc.require().unwrap();
        st.sequences[&self.seq]
            .tracks
            .iter()
            .find(|t| t.id == track)
            .map(|t| t.items.iter().map(|i| i.id().to_string()).collect())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_comment_the_agent_resolved_after_the_target_touched_it_is_a_conflict_force_skips_it_instead_of_failing()
 {
    let s = Setup::new().await;
    let add = s.ok(vec![s.comment("c1")], &human(), None);
    s.ok(
        vec![s.set_comment("c1", json!({ "status": "resolved", "resolution": "done" }))],
        &agent(),
        None,
    );
    assert_eq!(
        s.undo(UndoTarget::entry(&add), false),
        json!({ "undone": 0, "conflicts": ["comment:c1"] })
    );
    assert_eq!(s.first_comment()["status"], "resolved");
    assert_eq!(s.first_comment()["resolution"], "done");
    let forced = s.undo(UndoTarget::entry(&add), true);
    assert_eq!(forced["conflicts"], json!(["comment:c1"]));
    assert_eq!(s.first_comment()["id"], "c1");
    assert_eq!(s.first_comment()["status"], "resolved");
    assert_eq!(s.first_comment()["resolution"], "done");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_set_a_comment_then_resolved_by_someone_else_run_undo_leaves_the_resolution_alone()
 {
    let s = Setup::new().await;
    s.ok(vec![s.comment("c1")], &human(), None);
    let run = s.svc.begin_run(&agent(), "triage").unwrap();
    s.ok(
        vec![s.set_comment("c1", json!({ "status": "sent" }))],
        &agent(),
        Some(&run.id),
    );
    s.svc.end_run(&run.id).unwrap();
    s.ok(
        vec![s.set_comment(
            "c1",
            json!({ "status": "resolved", "resolution": "by hand" }),
        )],
        &human(),
        None,
    );
    assert_eq!(
        s.undo(UndoTarget::run(&run.id), false),
        json!({ "undone": 0, "conflicts": ["comment:c1"] })
    );
    assert!(
        s.svc
            .undo(&UndoTarget::run(&run.id), true, &default_actor())
            .is_ok()
    );
    assert_eq!(s.first_comment()["status"], "resolved");
    assert_eq!(s.first_comment()["resolution"], "by hand");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_human_item_on_a_run_created_track_undo_reports_the_track_force_removes_the_run_items_and_keeps_the_track()
 {
    let s = Setup::new().await;
    let run = s.svc.begin_run(&agent(), "b-roll").unwrap();
    let seq = s.seq.clone();
    s.ok(
        vec![
            json!({ "op": "addTrack", "sequence": seq, "kind": "video", "name": "B", "id": "tB" }),
        ],
        &agent(),
        Some(&run.id),
    );
    s.ok(vec![s.clip(&seq, "tB", "a1", 0)], &agent(), Some(&run.id));
    s.svc.end_run(&run.id).unwrap();
    s.ok(vec![s.clip(&seq, "tB", "h1", 100)], &human(), None);
    assert_eq!(
        s.undo(UndoTarget::run(&run.id), false),
        json!({ "undone": 0, "conflicts": ["track:tB"] })
    );
    assert_eq!(s.track_items("tB").unwrap(), vec!["a1", "h1"]);
    assert_eq!(
        s.undo(UndoTarget::run(&run.id), true),
        json!({ "undone": 1, "conflicts": ["track:tB"] })
    );
    assert_eq!(s.track_items("tB").unwrap(), vec!["h1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_later_edits_the_run_created_track_goes_away_as_before() {
    let s = Setup::new().await;
    let run = s.svc.begin_run(&agent(), "b-roll").unwrap();
    let seq = s.seq.clone();
    s.ok(
        vec![
            json!({ "op": "addTrack", "sequence": seq, "kind": "video", "name": "B", "id": "tB" }),
            s.clip(&seq, "tB", "a1", 0),
        ],
        &agent(),
        Some(&run.id),
    );
    // People edit and undo once the agent is done (spec: agent chains).
    s.svc.end_run(&run.id).unwrap();
    // The clip and the track: two effects undone.
    assert_eq!(
        s.undo(UndoTarget::run(&run.id), false),
        json!({ "undone": 2, "conflicts": [] })
    );
    assert!(s.track_items("tB").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sequence_edited_by_someone_else_after_the_run_added_it_is_a_conflict() {
    let s = Setup::new().await;
    let run = s.svc.begin_run(&agent(), "nest").unwrap();
    s.ok(
        vec![json!({ "op": "addSequence", "sequence": {
            "id": "q2", "name": "Sub", "tracks": [{ "id": "tq", "kind": "video", "name": "V", "muted": false, "items": [] }],
            "markers": [], "comments": []
        } })],
        &agent(),
        Some(&run.id),
    );
    s.svc.end_run(&run.id).unwrap();
    s.ok(vec![s.clip("q2", "tq", "h2", 0)], &human(), None);
    assert_eq!(
        s.undo(UndoTarget::run(&run.id), false)["conflicts"],
        json!(["sequence:q2"])
    );
    s.undo(UndoTarget::run(&run.id), true);
    let (_, st) = s.svc.require().unwrap();
    assert!(st.sequences.contains_key("q2"));
    assert!(st.sequences.contains_key(&s.seq));
}

#[tokio::test(flavor = "multi_thread")]
async fn send_to_agent_is_recorded_as_the_system_actor_so_the_humans_latest_undoable_entry_is_still_their_own_edit_ctrl_z()
 {
    let s = Setup::new().await;
    let add = s.ok(vec![s.comment("c1")], &human(), None);
    let registry = AgentRegistry::new(None);
    registry.register(AgentInfo {
        id: "a".into(),
        client: "claude-code".into(),
        connected_at: "now".into(),
        in_app: false,
    });
    let home = Tmp::new("ovs-home-");
    let deps = AgentDeps {
        registry,
        home: home.path().to_path_buf(),
        chat: None,
    };
    let sent = send_to_agent(&s.svc, &deps, &s.seq, SendMode::Connected)
        .await
        .unwrap();
    assert_eq!(sent.via, "connected");
    let h = s.svc.history_json().unwrap();
    let entries = h["entries"].as_array().unwrap();
    let send = entries.last().unwrap();
    assert_eq!(send["description"], "Send 1 comment to agent");
    assert_eq!(send["actor"], json!(system_actor()));
    // The studio's Ctrl+Z picks the human's newest not-undone entry: the comment, not the send.
    let human_latest = entries
        .iter()
        .rev()
        .find(|e| e["actor"] == json!(human()) && e["undone"] != true)
        .unwrap();
    assert_eq!(human_latest["id"], add.as_str());
    // Undoing it would delete a comment that was sent since: a conflict, the comment stays.
    assert_eq!(
        s.undo(UndoTarget::entry(&add), false),
        json!({ "undone": 0, "conflicts": ["comment:c1"] })
    );
    assert_eq!(s.first_comment()["status"], "sent");
}
