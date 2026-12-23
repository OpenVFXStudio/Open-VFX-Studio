//! Connecting Codex: only its `[mcp_servers.ovs]` table and OVS's guide are written. Always on a temporary home.
use crate::common;

use common::*;
use ovs_core::McpLaunch;
use ovs_core::codex_connect::{CodexSetup, config_path, connect, own_timeout, state};

fn setup(home: &std::path::Path, command: &str) -> CodexSetup {
    CodexSetup {
        home: home.to_path_buf(),
        launch: McpLaunch {
            command: command.into(),
            args: vec!["mcp".into()],
            env: None,
        },
        guide: "# OVS\n".into(),
    }
}

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn it_adds_only_its_own_table_and_says_so_afterwards() {
    let tmp = Tmp::new("ovs-codex-home-");
    let home = tmp.path().join("내 홈");
    let s = setup(&home, r"C:\Program Files\OVS\ovs.exe");
    let st = state(&s);
    assert_eq!((st.mcp, st.skill, st.found), ("missing", "missing", false));

    let cfg = config_path(&home);
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    let mine = "model = \"gpt\"\n\n[mcp_servers.other]\ncommand = 'other.exe'\n";
    std::fs::write(&cfg, mine).unwrap();
    assert_eq!(connect(&s).unwrap().len(), 2);
    assert!(read(&cfg).starts_with(mine), "{}", read(&cfg));
    let st = state(&s);
    assert_eq!((st.mcp, st.skill, st.found), ("ok", "ok", true));
    assert!(st.done());
    // Again: nothing to do, nothing written.
    assert!(connect(&s).unwrap().is_empty());
}

/// A table of another OVS (the app moved, or a second copy) is out of date; what the user added to theirs is not.
#[test]
fn another_ovs_is_stale_and_the_users_own_lines_are_not() {
    let tmp = Tmp::new("ovs-codex-home-");
    let home = tmp.path();
    connect(&setup(home, r"C:\Old\ovs.exe")).unwrap();
    let s = setup(home, r"C:\Program Files\OVS\ovs.exe");
    assert_eq!(state(&s).mcp, "stale");
    connect(&s).unwrap();
    assert_eq!(state(&s).mcp, "ok");
    std::fs::write(
        config_path(home),
        "[mcp_servers.ovs]\r\ncommand = 'c:/program files/ovs/OVS.exe' # mine\r\nargs = [\"mcp\"] # as is\r\ntool_timeout_sec = 600\r\n\r\n[tui]\r\nargs = [\"x\"]\r\n",
    )
    .unwrap();
    assert_eq!(state(&s).mcp, if cfg!(windows) { "ok" } else { "stale" });
    std::fs::write(config_path(home), "[mcp_servers.ovs]\ncommand = [broken\n").unwrap();
    assert_eq!(state(&s).mcp, "stale");
}

/// Codex gives a tool call 60 seconds, a wait for a render or a model takes longer: the table says 600. One an older OVS
/// wrote, without it, is out of date and gets that line only; a time the user set stays, also when the table is renewed.
#[test]
fn a_tool_call_gets_ten_minutes_unless_the_user_said_otherwise() {
    let tmp = Tmp::new("ovs-codex-home-");
    let home = tmp.path();
    let s = setup(home, "ovs");
    connect(&s).unwrap();
    assert!(read(&config_path(home)).ends_with("args = [\"mcp\"]\ntool_timeout_sec = 600\n"));

    let old = "a = 1\r\n[mcp_servers.ovs] # mine\r\ncommand = \"ovs\"\r\nargs = [\"mcp\"]\r\nstartup_timeout_sec = 30\r\n\r\n[tui]\r\ntool_timeout_sec = 5\r\n";
    std::fs::write(config_path(home), old).unwrap();
    let st = state(&s);
    assert_eq!(st.mcp, "outdated");
    assert!(!st.done());
    assert_eq!(connect(&s).unwrap().len(), 1);
    assert_eq!(
        read(&config_path(home)),
        old.replace("# mine\r\n", "# mine\r\ntool_timeout_sec = 600\r\n")
    );
    assert!(state(&s).done());

    let theirs = "[mcp_servers.ovs]\ncommand = \"ovs\"\nargs = [\"mcp\"]\n tool_timeout_sec = 1_200 # slow PC\n";
    std::fs::write(config_path(home), theirs).unwrap();
    assert!(state(&s).done());
    assert_eq!(own_timeout(theirs), Some("1_200 # slow PC"));
    assert!(connect(&s).unwrap().is_empty());
    assert_eq!(read(&config_path(home)), theirs);
    connect(&setup(home, "ovs-moved")).unwrap();
    let renewed = read(&config_path(home));
    assert!(renewed.contains("command = \"ovs-moved\""), "{renewed}");
    assert!(
        renewed.contains("tool_timeout_sec = 1_200 # slow PC\n"),
        "{renewed}"
    );
    assert_eq!(renewed.matches("tool_timeout_sec").count(), 1);
}

/// An older guide is brought up to date, the old one kept beside it.
#[test]
fn an_older_guide_is_kept_as_bak() {
    let tmp = Tmp::new("ovs-codex-home-");
    let mut s = setup(tmp.path(), "ovs");
    connect(&s).unwrap();
    s.guide = "# OVS, newer\n".into();
    assert_eq!(state(&s).skill, "outdated");
    assert_eq!(connect(&s).unwrap().len(), 1);
    let dir = tmp.path().join(".codex");
    assert_eq!(read(&dir.join("ovs-AGENTS.md")), "# OVS, newer\n");
    assert_eq!(read(&dir.join("ovs-AGENTS.md.bak")), "# OVS\n");
}
