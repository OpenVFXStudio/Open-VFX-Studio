//! Agent conversations kept as files (spec: 2026-12-08-agent-conversations-design.md): one file per conversation and
//! an index per project (or the welcome screen's desk), in OVS's home. Pure file functions, no core.
use crate::common;

use common::Tmp;
use ovs_core::chat::conversations::{self, Kept, Scope, UNTITLED};
use ovs_core::chat::{ChatEntry, EntryRole};

fn entry(id: &str, role: EntryRole, text: &str) -> ChatEntry {
    ChatEntry {
        id: id.into(),
        role,
        text: text.into(),
        tool: None,
        permission: None,
        parent: None,
        at: "2026-12-08T01:00:00Z".into(),
    }
}

fn talk(first: &str) -> Kept {
    Kept {
        session_id: Some("s1".into()),
        entries: vec![
            entry("e1", EntryRole::User, first),
            entry("e2", EntryRole::Agent, "Done."),
        ],
    }
}

/// A home whose path has a space and Korean in it.
fn home() -> Tmp {
    Tmp::new("ovs-conv 내 홈-")
}

fn p1() -> Scope {
    Scope::Project("p1".into())
}

#[test]
fn a_saved_conversation_is_listed_with_its_title_and_count() {
    let h = home();
    let id = conversations::new_id();
    conversations::save(h.path(), &p1(), &id, &talk("Add a title"), Some("claude")).unwrap();
    let idx = conversations::load_index(h.path(), &p1());
    assert_eq!(idx.current.as_deref(), Some(id.as_str()));
    assert_eq!(idx.conversations.len(), 1);
    let c = &idx.conversations[0];
    assert_eq!(
        (c.title.as_str(), c.entries, c.agent.as_deref()),
        ("Add a title", 2, Some("claude"))
    );
    let kept = conversations::load(h.path(), &p1(), &id).unwrap();
    assert_eq!(kept.session_id.as_deref(), Some("s1"));
    assert_eq!(kept.entries.len(), 2);
    assert!(
        conversations::folder(h.path(), &p1())
            .join("index.json")
            .is_file()
    );
}

#[test]
fn an_empty_conversation_is_never_written() {
    let h = home();
    let id = conversations::new_id();
    conversations::save(
        h.path(),
        &p1(),
        &id,
        &Kept {
            session_id: None,
            entries: vec![],
        },
        None,
    )
    .unwrap();
    assert!(
        conversations::load_index(h.path(), &p1())
            .conversations
            .is_empty()
    );
    assert!(conversations::load(h.path(), &p1(), &id).is_none());
}

#[test]
fn the_list_is_newest_used_first() {
    let h = home();
    let a = conversations::new_id();
    let b = conversations::new_id();
    conversations::save(h.path(), &p1(), &a, &talk("first"), None).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(15));
    conversations::save(h.path(), &p1(), &b, &talk("second"), None).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(15));
    conversations::save(h.path(), &p1(), &a, &talk("first"), None).unwrap();
    let titles: Vec<String> = conversations::load_index(h.path(), &p1())
        .conversations
        .into_iter()
        .map(|c| c.title)
        .collect();
    assert_eq!(titles, ["first", "second"]);
}

#[test]
fn titles_are_one_line_and_cut_by_characters() {
    let t = |s: &str| conversations::title_of(&[entry("e1", EntryRole::User, s)]);
    assert_eq!(t("첫 줄\n둘째 줄"), "첫 줄 둘째 줄");
    let long = "가".repeat(70);
    let cut = t(&long);
    assert_eq!(cut.chars().count(), 61);
    assert!(cut.ends_with('…'));
    assert_eq!(
        t(&format!("{}🎬🎬", "a".repeat(59))),
        format!("{}🎬…", "a".repeat(59))
    );
    assert_eq!(
        conversations::title_of(&[entry("e1", EntryRole::Agent, "hi")]),
        UNTITLED
    );
}

#[test]
fn deleting_removes_file_and_entry_and_current() {
    let h = home();
    let id = conversations::new_id();
    conversations::save(h.path(), &p1(), &id, &talk("x"), None).unwrap();
    conversations::delete(h.path(), &p1(), &id).unwrap();
    let idx = conversations::load_index(h.path(), &p1());
    assert!(idx.conversations.is_empty());
    assert_eq!(idx.current, None);
    assert!(conversations::load(h.path(), &p1(), &id).is_none());
}

#[test]
fn migration_moves_the_single_file_into_the_folder() {
    let h = home();
    let chats = h.path().join("chats");
    std::fs::create_dir_all(&chats).unwrap();
    let old = chats.join("p1.json");
    std::fs::write(
        &old,
        serde_json::json!({ "sessionId": "s9", "entries": talk("old talk").entries }).to_string(),
    )
    .unwrap();
    let idx = conversations::load_index(h.path(), &p1());
    assert_eq!(idx.conversations.len(), 1);
    assert_eq!(idx.conversations[0].title, "old talk");
    assert_eq!(
        idx.current.as_deref(),
        Some(idx.conversations[0].id.as_str())
    );
    let kept = conversations::load(h.path(), &p1(), &idx.conversations[0].id).unwrap();
    assert_eq!(kept.session_id.as_deref(), Some("s9"));
    assert!(!old.exists());
}

#[test]
fn migration_keeps_the_old_file_until_done() {
    let h = home();
    let chats = h.path().join("chats");
    std::fs::create_dir_all(&chats).unwrap();
    let old = chats.join("p1.json");
    std::fs::write(
        &old,
        serde_json::json!({ "sessionId": "s9", "entries": talk("old talk").entries }).to_string(),
    )
    .unwrap();
    // A file where the folder must go: the folder cannot be made, so nothing is moved.
    std::fs::write(chats.join("p1"), "in the way").unwrap();
    let _ = conversations::load_index(h.path(), &p1());
    assert!(
        old.exists(),
        "the old conversation stays until it is copied"
    );
    std::fs::remove_file(chats.join("p1")).unwrap();
    let idx = conversations::load_index(h.path(), &p1());
    let again = conversations::load_index(h.path(), &p1());
    assert_eq!(idx.conversations.len(), 1);
    assert_eq!(again.conversations.len(), 1, "migrated once");
    assert!(!old.exists());
}

#[test]
fn a_broken_index_loses_nothing() {
    let h = home();
    let id = conversations::new_id();
    conversations::save(h.path(), &p1(), &id, &talk("kept"), None).unwrap();
    std::fs::write(
        conversations::folder(h.path(), &p1()).join("index.json"),
        "{",
    )
    .unwrap();
    let idx = conversations::load_index(h.path(), &p1());
    assert_eq!(idx.conversations.len(), 1);
    assert_eq!(idx.conversations[0].title, "kept");
    assert!(conversations::load(h.path(), &p1(), &id).is_some());
}

#[test]
fn the_desk_has_its_own_folder() {
    let h = home();
    let id = conversations::new_id();
    conversations::save(h.path(), &Scope::Desk, &id, &talk("hello"), None).unwrap();
    assert!(conversations::folder(h.path(), &Scope::Desk).ends_with("desk"));
    assert_eq!(
        conversations::load_index(h.path(), &Scope::Desk)
            .conversations
            .len(),
        1
    );
    assert!(
        conversations::load_index(h.path(), &p1())
            .conversations
            .is_empty()
    );
}

#[test]
fn migration_never_overwrites_a_conversation_already_moved() {
    let h = home();
    let chats = h.path().join("chats");
    std::fs::create_dir_all(&chats).unwrap();
    let old = chats.join("p1.json");
    let write_old = || {
        std::fs::write(
            &old,
            serde_json::json!({ "sessionId": "s9", "entries": talk("old talk").entries })
                .to_string(),
        )
        .unwrap()
    };
    write_old();
    let id = conversations::load_index(h.path(), &p1()).conversations[0]
        .id
        .clone();
    // Continued since the migration.
    let mut more = talk("old talk");
    more.entries.push(entry("e3", EntryRole::User, "and more"));
    conversations::save(h.path(), &p1(), &id, &more, None).unwrap();
    // The old file comes back (it could not be removed, or an older build wrote it again).
    write_old();
    let _ = conversations::load_index(h.path(), &p1());
    assert_eq!(
        conversations::load(h.path(), &p1(), &id)
            .unwrap()
            .entries
            .len(),
        3,
        "not overwritten"
    );
    assert!(!old.exists());
}

#[test]
fn an_unreadable_conversation_is_never_loaded_as_empty() {
    let h = home();
    let dir = conversations::folder(h.path(), &p1());
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("c-newer.json");
    let text =
        serde_json::json!({ "sessionId": "s1", "entries": "written by a newer OVS" }).to_string();
    std::fs::write(&f, &text).unwrap();
    assert!(conversations::load(h.path(), &p1(), "c-newer").is_none());
    let id = conversations::new_id();
    conversations::save(h.path(), &p1(), &id, &talk("another"), None).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), text, "left as it was");
}

#[test]
fn a_repaired_index_is_written_back() {
    let h = home();
    let id = conversations::new_id();
    conversations::save(h.path(), &p1(), &id, &talk("kept"), None).unwrap();
    let index = conversations::folder(h.path(), &p1()).join("index.json");
    std::fs::write(&index, "{").unwrap();
    let _ = conversations::load_index(h.path(), &p1());
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&index).unwrap()).unwrap();
    assert_eq!(
        written["conversations"][0]["title"], "kept",
        "the next load does not parse every file again"
    );
}

#[test]
fn the_index_file_is_never_deleted_as_a_conversation() {
    let h = home();
    let id = conversations::new_id();
    conversations::save(h.path(), &p1(), &id, &talk("kept"), Some("claude")).unwrap();
    conversations::delete(h.path(), &p1(), "index").unwrap();
    let idx = conversations::load_index(h.path(), &p1());
    assert_eq!(idx.conversations.len(), 1);
    assert_eq!(
        idx.current.as_deref(),
        Some(id.as_str()),
        "which one is open is kept"
    );
    assert_eq!(
        idx.conversations[0].agent.as_deref(),
        Some("claude"),
        "its agent is kept"
    );
}
