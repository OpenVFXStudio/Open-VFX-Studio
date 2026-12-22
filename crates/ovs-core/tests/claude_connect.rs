//! Picking the Claude Code desktop app connects it (spec: Open-VFX-Studio-dev specs/2026-12-08-desktop-app-connect-design.md):
//! OVS registers itself with Claude Code (the `claude` CLI when there is one, else only `mcpServers.ovs` in
//! `~/.claude.json`) and installs its skills (ovs-editor, ovs-models, ovs-styles). Always on a temporary home, never the real one.
use crate::common;

use std::path::{Path, PathBuf};

use common::*;
use ovs_core::McpLaunch;
use ovs_core::claude_connect::{self, ClaudeSetup};
use serde_json::{Value, json};

const SKILL: &str = "---\nname: ovs-editor\n---\n# Operating OVS\n";
const MODELS: &str = "---\nname: ovs-models\n---\n# Bringing a model in\n";

fn setup(home: &Path) -> ClaudeSetup {
    ClaudeSetup {
        home: home.to_path_buf(),
        launch: McpLaunch {
            command: "C:/Program Files/Open VFX Studio/resources/ovs.exe".into(),
            args: vec!["mcp".into()],
            env: None,
        },
        skills: vec![
            ("ovs-editor".into(), SKILL.into()),
            ("ovs-models".into(), MODELS.into()),
        ],
    }
}

/// The user's Claude Code config: account details, projects, another MCP server.
fn user_config(home: &Path, ovs: Option<Value>) {
    let mut servers = json!({ "other": { "type": "stdio", "command": "other.exe", "args": [] } });
    if let Some(o) = ovs {
        servers["ovs"] = o;
    }
    let v = json!({
        "numStartups": 12,
        "oauthAccount": { "emailAddress": "someone@example.com", "organizationUuid": "org-1" },
        "projects": { "C:/work": { "allowedTools": [] } },
        "mcpServers": servers,
    });
    std::fs::write(
        home.join(".claude.json"),
        serde_json::to_string_pretty(&v).unwrap(),
    )
    .unwrap();
}

fn read_config(home: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap()
}

fn skill_path(home: &Path) -> PathBuf {
    named_skill(home, "ovs-editor")
}

fn named_skill(home: &Path, name: &str) -> PathBuf {
    home.join(".claude")
        .join("skills")
        .join(name)
        .join("SKILL.md")
}

fn no_cli(_: &Path, _: &[String]) -> std::io::Result<i32> {
    panic!("no CLI here: nothing may run")
}

/// Without the CLI: only mcpServers.ovs is added; everything else in the file stays as it was, in its order.
#[test]
fn without_the_cli_it_adds_only_the_ovs_entry_and_the_skill() {
    let tmp = Tmp::new("ovs-claude-home-");
    let home = tmp.path().join("내 홈");
    std::fs::create_dir_all(&home).unwrap();
    user_config(&home, None);
    let before = read_config(&home);
    let s = setup(&home);
    let st = claude_connect::state(&s, None);
    assert_eq!((st.mcp, st.skill, st.cli), ("missing", "missing", false));

    let how = claude_connect::connect(&s, None, &mut no_cli).unwrap();
    assert!(how.contains("config"), "{how}");
    let after = read_config(&home);
    for k in ["numStartups", "oauthAccount", "projects"] {
        assert_eq!(after[k], before[k], "{k} changed");
    }
    assert_eq!(after["mcpServers"]["other"], before["mcpServers"]["other"]);
    assert_eq!(
        after["mcpServers"]["ovs"],
        json!({ "type": "stdio", "command": "C:/Program Files/Open VFX Studio/resources/ovs.exe", "args": ["mcp"], "env": {} })
    );
    let keys: Vec<&String> = after.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["numStartups", "oauthAccount", "projects", "mcpServers"],
        "key order kept"
    );
    assert_eq!(std::fs::read_to_string(skill_path(&home)).unwrap(), SKILL);
    assert_eq!(
        std::fs::read_to_string(named_skill(&home, "ovs-models")).unwrap(),
        MODELS
    );
    let st = claude_connect::state(&s, None);
    assert_eq!((st.mcp, st.skill), ("ok", "ok"));
}

/// An entry that points at another ovs (an old build, a moved install) is stale and is replaced.
#[test]
fn a_stale_entry_is_replaced() {
    let tmp = Tmp::new("ovs-claude-home-");
    user_config(
        tmp.path(),
        Some(json!({ "type": "stdio", "command": "D:/old/ovs.exe", "args": ["mcp"] })),
    );
    let s = setup(tmp.path());
    assert_eq!(claude_connect::state(&s, None).mcp, "stale");
    claude_connect::connect(&s, None, &mut no_cli).unwrap();
    assert_eq!(
        read_config(tmp.path())["mcpServers"]["ovs"]["command"],
        json!(s.launch.command)
    );
    assert_eq!(claude_connect::state(&s, None).mcp, "ok");
}

/// A config file that does not parse is left alone, and the user is told.
#[test]
fn a_config_that_does_not_parse_is_not_touched() {
    let tmp = Tmp::new("ovs-claude-home-");
    std::fs::write(tmp.path().join(".claude.json"), "{ not json").unwrap();
    let s = setup(tmp.path());
    let e = claude_connect::connect(&s, None, &mut no_cli).unwrap_err();
    assert!(e.contains(".claude.json"), "{e}");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(".claude.json")).unwrap(),
        "{ not json"
    );
}

/// With the CLI: `claude mcp add --scope user ovs -- <ovs> mcp`, after `claude mcp remove` for a stale entry.
#[test]
fn with_the_cli_it_uses_claude_mcp() {
    let tmp = Tmp::new("ovs-claude-home-");
    user_config(
        tmp.path(),
        Some(json!({ "type": "stdio", "command": "D:/old/ovs.exe", "args": ["mcp"] })),
    );
    let s = setup(tmp.path());
    let cli = tmp.path().join("bin").join("claude.exe");
    let mut runs: Vec<Vec<String>> = Vec::new();
    let mut exec = |p: &Path, a: &[String]| {
        assert_eq!(p, cli.as_path());
        runs.push(a.to_vec());
        Ok(0)
    };
    claude_connect::connect(&s, Some(&cli), &mut exec).unwrap();
    assert_eq!(
        runs,
        vec![
            vec!["mcp", "remove", "--scope", "user", "ovs"],
            vec![
                "mcp",
                "add",
                "--scope",
                "user",
                "ovs",
                "--",
                "C:/Program Files/Open VFX Studio/resources/ovs.exe",
                "mcp"
            ],
        ]
        .into_iter()
        .map(|v| v.into_iter().map(String::from).collect::<Vec<_>>())
        .collect::<Vec<_>>()
    );
}

/// A skill the user changed is replaced, and their copy kept beside it, per skill.
#[test]
fn an_edited_skill_is_kept_as_bak() {
    let tmp = Tmp::new("ovs-claude-home-");
    user_config(tmp.path(), None);
    let p = skill_path(tmp.path());
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "my own notes").unwrap();
    let m = named_skill(tmp.path(), "ovs-models");
    std::fs::create_dir_all(m.parent().unwrap()).unwrap();
    std::fs::write(&m, "my model notes").unwrap();
    let s = setup(tmp.path());
    let st = claude_connect::state(&s, None);
    assert_eq!(st.skill, "outdated");
    assert_eq!(st.skills["ovs-editor"], "outdated");
    assert_eq!(st.skills["ovs-models"], "outdated");
    claude_connect::connect(&s, None, &mut no_cli).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), SKILL);
    assert_eq!(
        std::fs::read_to_string(p.with_file_name("SKILL.md.bak")).unwrap(),
        "my own notes"
    );
    assert_eq!(std::fs::read_to_string(&m).unwrap(), MODELS);
    assert_eq!(
        std::fs::read_to_string(m.with_file_name("SKILL.md.bak")).unwrap(),
        "my model notes"
    );
}

/// Every shipped skill is installed and reported on its own: one up to date and one missing (an OVS update brought a
/// new skill) reads outdated as a whole; connecting writes only what is not up to date, and says which.
#[test]
fn each_skill_is_installed_and_reported_on_its_own() {
    let tmp = Tmp::new("ovs-claude-home-");
    let home = tmp.path().join("내 홈");
    std::fs::create_dir_all(&home).unwrap();
    user_config(&home, None);
    let s = setup(&home);
    let st = claude_connect::state(&s, None);
    assert_eq!(st.skills["ovs-editor"], "missing");
    assert_eq!(st.skills["ovs-models"], "missing");
    assert_eq!(st.skill, "missing");

    let p = skill_path(&home);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, SKILL.replace('\n', "\r\n")).unwrap();
    let st = claude_connect::state(&s, None);
    assert_eq!(st.skills["ovs-editor"], "ok", "CRLF is the same text");
    assert_eq!(st.skills["ovs-models"], "missing");
    assert_eq!(st.skill, "outdated");
    assert!(!st.done());

    let how = claude_connect::connect(&s, None, &mut no_cli).unwrap();
    assert!(how.contains("installed the ovs-models skill"), "{how}");
    assert!(!how.contains("ovs-editor"), "{how}");
    assert!(
        !p.with_file_name("SKILL.md.bak").exists(),
        "an up-to-date skill is left alone"
    );
    assert_eq!(
        std::fs::read_to_string(named_skill(&home, "ovs-models")).unwrap(),
        MODELS
    );
    let st = claude_connect::state(&s, None);
    assert_eq!(st.skills["ovs-models"], "ok");
    assert_eq!(st.skill, "ok");
    assert!(st.done());
}

/// The shipped skills, read from the real playbooks folder, include ovs-styles: connecting installs it beside the others.
#[test]
fn connecting_installs_the_shipped_skills_with_ovs_styles() {
    assert!(claude_connect::SKILLS.contains(&"ovs-styles"));
    let playbooks = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("playbooks");
    let tmp = Tmp::new("ovs-claude-home-");
    let home = tmp.path().join("내 홈 dir");
    std::fs::create_dir_all(&home).unwrap();
    user_config(&home, None);
    let mut s = setup(&home);
    s.skills = claude_connect::read_skills(&playbooks).unwrap();
    let how = claude_connect::connect(&s, None, &mut no_cli).unwrap();
    assert!(how.contains("ovs-styles"), "{how}");
    let text = std::fs::read_to_string(named_skill(&home, "ovs-styles")).unwrap();
    assert!(
        text.replace("\r\n", "\n")
            .starts_with("---\nname: ovs-styles\n"),
        "{text}"
    );
    let st = claude_connect::state(&s, None);
    assert_eq!(st.skills["ovs-styles"], "ok");
    assert_eq!(st.skill, "ok");
}

/// The studio asks the core and connects through it; an agent may not connect itself. Both apps' settings are the
/// test's own folder.
#[tokio::test(flavor = "multi_thread")]
async fn the_routes_report_the_state_connect_and_refuse_agents() {
    let core = Core::boot().await;
    let home = agents_home(&core);
    let st = core.get("/api/connect/claude").await.json();
    assert_eq!(st["mcp"], "missing", "{st}");
    assert_eq!(st["found"], false, "{st}");
    for name in ["ovs-editor", "ovs-models", "ovs-styles"] {
        assert_eq!(st["skills"][name], "missing", "{name}: {st}");
    }
    for app in ["claude", "codex"] {
        let path = format!("/api/connect/{app}");
        let r = core.post(&path, json!({ "actor": agent() })).await;
        assert_eq!(r.status, 403, "{}", r.text());
        assert!(!home.exists(), "an agent wrote something");
    }
    for app in ["claude", "codex"] {
        let path = format!("/api/connect/{app}");
        let r = core.post(&path, json!({})).await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(r.json()["state"]["mcp"], "ok", "{}", r.text());
        let st = core.get(&path).await.json();
        assert_eq!(
            (&st["mcp"], &st["skill"], &st["found"]),
            (&json!("ok"), &json!("ok"), &json!(true))
        );
    }
    assert!(home.join(".claude.json").is_file());
    let toml = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(toml.contains("[mcp_servers.ovs]"), "{toml}");
    assert!(home.join(".codex/ovs-AGENTS.md").is_file());

    // What any other app's settings need.
    let other = core.get("/api/connect/other").await.json();
    assert_eq!(other["args"], json!(["mcp"]));
    assert!(
        Path::new(other["command"].as_str().unwrap()).is_absolute(),
        "{other}"
    );
}

/// An OVS update brings new skill text, but the installed copy stayed old until the user pressed Connect again: an
/// agent then read a skill with no word of music or sound effects and told the user OVS cannot make them (2026-12-14).
/// When OVS starts on a PC connected before, it brings every skill up to date by itself (old copies kept as .bak),
/// without touching Claude Code's config.
#[test]
fn starting_ovs_brings_the_installed_skills_up_to_date() {
    let tmp = Tmp::new("ovs-claude-home-");
    let launch = setup(tmp.path()).launch;
    user_config(
        tmp.path(),
        Some(json!({ "type": "stdio", "command": launch.command, "args": launch.args })),
    );
    let config_before = std::fs::read_to_string(tmp.path().join(".claude.json")).unwrap();
    let p = skill_path(tmp.path());
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "an old ovs-editor skill").unwrap();
    let s = setup(tmp.path());
    let done = claude_connect::refresh_skills(&s);
    assert_eq!(
        done,
        vec!["ovs-editor".to_string(), "ovs-models".to_string()]
    );
    assert_eq!(std::fs::read_to_string(&p).unwrap(), SKILL);
    assert_eq!(
        std::fs::read_to_string(p.with_file_name("SKILL.md.bak")).unwrap(),
        "an old ovs-editor skill"
    );
    assert_eq!(
        std::fs::read_to_string(named_skill(tmp.path(), "ovs-models")).unwrap(),
        MODELS
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(".claude.json")).unwrap(),
        config_before
    );
    assert!(claude_connect::refresh_skills(&s).is_empty());
}

/// A PC that never connected Claude Code gets nothing: connecting stays the user's choice.
#[test]
fn starting_ovs_installs_nothing_where_claude_code_was_never_connected() {
    let tmp = Tmp::new("ovs-claude-home-");
    user_config(tmp.path(), None);
    let s = setup(tmp.path());
    assert!(claude_connect::refresh_skills(&s).is_empty());
    assert!(!skill_path(tmp.path()).exists());
    assert!(!named_skill(tmp.path(), "ovs-models").exists());
}

const GUIDE: &str = "# Operating OVS\n\nset_keys, set_speed, write_effect\n";

/// Codex reads OVS's guide from `~/.codex/ovs-AGENTS.md`, written once by `ovs connect codex`: starting OVS brings it up
/// to date (an older or edited copy kept as `ovs-AGENTS.md.bak`), and leaves Codex's own config alone.
#[test]
fn starting_ovs_brings_the_codex_guide_up_to_date() {
    let tmp = Tmp::new("ovs-codex-home-");
    let dir = tmp.path().join(".codex");
    std::fs::create_dir_all(&dir).unwrap();
    let config = "model = \"x\"\n\n[mcp_servers.ovs]\ncommand = \"ovs.exe\"\nargs = [\"mcp\"]\n";
    std::fs::write(dir.join("config.toml"), config).unwrap();
    let p = claude_connect::codex_guide_path(tmp.path());
    assert_eq!(p, dir.join("ovs-AGENTS.md"));
    std::fs::write(&p, "an old guide").unwrap();
    assert!(claude_connect::refresh_codex_guide(tmp.path(), GUIDE));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), GUIDE);
    assert_eq!(
        std::fs::read_to_string(p.with_file_name("ovs-AGENTS.md.bak")).unwrap(),
        "an old guide"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("config.toml")).unwrap(),
        config
    );
    // Up to date (line endings aside): nothing to write.
    std::fs::write(&p, GUIDE.replace('\n', "\r\n")).unwrap();
    assert!(!claude_connect::refresh_codex_guide(tmp.path(), GUIDE));
}

/// A PC that never connected Codex gets nothing, even with Codex installed.
#[test]
fn starting_ovs_writes_no_codex_guide_where_codex_was_never_connected() {
    let tmp = Tmp::new("ovs-codex-home-");
    assert!(!claude_connect::refresh_codex_guide(tmp.path(), GUIDE));
    std::fs::create_dir_all(tmp.path().join(".codex")).unwrap();
    std::fs::write(
        tmp.path().join(".codex").join("config.toml"),
        "model = \"x\"\n",
    )
    .unwrap();
    assert!(!claude_connect::refresh_codex_guide(tmp.path(), GUIDE));
    assert!(!claude_connect::codex_guide_path(tmp.path()).exists());
}
