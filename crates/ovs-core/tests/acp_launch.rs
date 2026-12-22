//! How the core starts the chosen ACP agent (the adapter installed in `<OVS home>/agents`, run by the agent Node, or
//! a custom ACP command), the keys it hands the agent from the keychain, the agent settings, and piped stdin for the
//! ACP connection.
use crate::common;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use common::*;
use ovs_core::acp_launch::{AcpLaunch, AcpRuntime, acp_launch};
use ovs_core::process::{RealSpawner, SpawnSpec, Spawner};
use ovs_core::secrets::{MemorySecrets, Secrets};
use ovs_core::settings::{AgentChoice, ClaudeAuth, Settings, Talk, load_settings, save_settings};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const CLAUDE_PKG: &str = "@agentclientprotocol/claude-agent-acp";
const CODEX_PKG: &str = "@agentclientprotocol/codex-acp";

fn adapter(agents: &Path, pkg: &str) -> PathBuf {
    let mut p = agents.join("node_modules");
    for part in pkg.split('/') {
        p = p.join(part);
    }
    p.join("dist").join("index.js")
}

/// An agents folder (with a space and Korean in its path) holding both adapters' entry files.
fn agents_dir(tmp: &Tmp) -> PathBuf {
    let d = tmp.path().join("acp agents 홈");
    for pkg in [CLAUDE_PKG, CODEX_PKG] {
        let f = adapter(&d, pkg);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "// adapter").unwrap();
    }
    d
}

fn node_rt(tmp: &Tmp) -> AcpRuntime {
    AcpRuntime {
        node: Some(PathBuf::from("C:/x 홈/node.exe")),
        agents_dir: agents_dir(tmp),
    }
}

fn settings(agent: AgentChoice, custom: Option<&str>) -> Settings {
    Settings {
        agent,
        custom_command: custom.map(str::to_string),
        ..Settings::default()
    }
}

fn env_of(l: &AcpLaunch, key: &str) -> Option<String> {
    l.env
        .iter()
        .find(|(k, _)| k == &OsString::from(key))
        .map(|(_, v)| v.to_string_lossy().into_owned())
}

#[test]
fn claude_runs_the_installed_adapter_with_the_agent_node() {
    let tmp = Tmp::new("ovs-acp-");
    let rt = node_rt(&tmp);
    let l = acp_launch(
        &settings(AgentChoice::Claude, None),
        &rt,
        &MemorySecrets::default(),
    )
    .unwrap();
    assert_eq!(l.program, OsString::from("C:/x 홈/node.exe"));
    assert_eq!(
        l.args,
        vec![adapter(&rt.agents_dir, CLAUDE_PKG).into_os_string()]
    );
    assert!(l.env.is_empty(), "{:?}", l.env);
    assert_eq!(l.label, "Claude Code");
}

#[test]
fn without_a_node_path_the_adapter_runs_on_node_from_path() {
    let tmp = Tmp::new("ovs-acp-");
    let rt = AcpRuntime {
        node: None,
        agents_dir: agents_dir(&tmp),
    };
    let l = acp_launch(
        &settings(AgentChoice::Claude, None),
        &rt,
        &MemorySecrets::default(),
    )
    .unwrap();
    assert_eq!(l.program, OsString::from("node"));
}

#[test]
fn the_runtime_lives_in_the_ovs_home_unless_the_env_says_otherwise() {
    let home = Path::new("C:/u/.ovs 홈");
    let d = AcpRuntime::resolve(home, None, None);
    assert_eq!(d.agents_dir, home.join("agents"));
    assert_eq!(d.node, None);
    let e = AcpRuntime::resolve(
        home,
        Some(OsString::from("C:/n/node.exe")),
        Some(OsString::from("C:/dev agents")),
    );
    assert_eq!(e.agents_dir, PathBuf::from("C:/dev agents"));
    assert_eq!(e.node, Some(PathBuf::from("C:/n/node.exe")));
    let empty = AcpRuntime::resolve(home, Some(OsString::new()), Some(OsString::new()));
    assert_eq!(empty, d, "empty values count as unset");
}

#[test]
fn codex_uses_codex_acp() {
    let tmp = Tmp::new("ovs-acp-");
    let rt = node_rt(&tmp);
    let l = acp_launch(
        &settings(AgentChoice::Codex, None),
        &rt,
        &MemorySecrets::default(),
    )
    .unwrap();
    assert_eq!(
        l.args,
        vec![adapter(&rt.agents_dir, CODEX_PKG).into_os_string()]
    );
    assert_eq!(l.label, "Codex");
}

#[test]
fn a_stored_key_becomes_the_agents_env_and_nothing_else() {
    let tmp = Tmp::new("ovs-acp-");
    let rt = node_rt(&tmp);
    let none = MemorySecrets::default();
    let keys = MemorySecrets::default();
    keys.set("anthropic", "sk-a").unwrap();
    keys.set("openai", "sk-o").unwrap();

    // On the Claude plan (the default), a stored key is never used: it would silently bill the API instead.
    let plan = acp_launch(&settings(AgentChoice::Claude, None), &rt, &keys).unwrap();
    assert_eq!(env_of(&plan, "ANTHROPIC_API_KEY"), None);

    let claude = acp_launch(
        &Settings {
            claude_auth: ClaudeAuth::ApiKey,
            ..settings(AgentChoice::Claude, None)
        },
        &rt,
        &keys,
    )
    .unwrap();
    assert_eq!(
        env_of(&claude, "ANTHROPIC_API_KEY").as_deref(),
        Some("sk-a")
    );
    assert_eq!(env_of(&claude, "OPENAI_API_KEY"), None);
    assert_eq!(env_of(&claude, "CODEX_API_KEY"), None);

    let codex = acp_launch(&settings(AgentChoice::Codex, None), &rt, &keys).unwrap();
    assert_eq!(env_of(&codex, "OPENAI_API_KEY").as_deref(), Some("sk-o"));
    assert_eq!(env_of(&codex, "CODEX_API_KEY").as_deref(), Some("sk-o"));
    assert_eq!(env_of(&codex, "ANTHROPIC_API_KEY"), None);

    let bare = acp_launch(&settings(AgentChoice::Claude, None), &rt, &none).unwrap();
    assert_eq!(env_of(&bare, "ANTHROPIC_API_KEY"), None);
}

#[test]
fn custom_is_split_without_a_shell() {
    let tmp = Tmp::new("ovs-acp-");
    let rt = node_rt(&tmp);
    let l = acp_launch(
        &settings(
            AgentChoice::Custom,
            Some("\"C:/my agent/gemini.exe\" --experimental-acp"),
        ),
        &rt,
        &MemorySecrets::default(),
    )
    .unwrap();
    assert_eq!(l.program, OsString::from("C:/my agent/gemini.exe"));
    assert_eq!(l.args, vec![OsString::from("--experimental-acp")]);
    assert_eq!(l.label, "gemini.exe");

    for empty in [None, Some(""), Some("   ")] {
        let e = acp_launch(
            &settings(AgentChoice::Custom, empty),
            &rt,
            &MemorySecrets::default(),
        )
        .unwrap_err();
        assert_eq!(e.code, "Invalid");
    }
}

/// Not installed yet (first use): 409 `AgentNotInstalled`, which the chat answers by installing the adapter.
#[test]
fn missing_adapter_is_agent_not_installed() {
    let tmp = Tmp::new("ovs-acp-");
    let empty = tmp.path().join("no adapters");
    std::fs::create_dir_all(&empty).unwrap();
    let rt = AcpRuntime {
        node: None,
        agents_dir: empty.clone(),
    };
    let e = acp_launch(
        &settings(AgentChoice::Codex, None),
        &rt,
        &MemorySecrets::default(),
    )
    .unwrap_err();
    assert_eq!(e.status.as_u16(), 409);
    assert_eq!(e.code, "AgentNotInstalled");
    let want = adapter(&empty, CODEX_PKG);
    assert!(
        e.message.contains(&*want.to_string_lossy()),
        "{}",
        e.message
    );
}

#[test]
fn agent_settings_default_round_trip_and_an_old_external_choice() {
    let tmp = Tmp::new("ovs-settings-");
    let home = tmp.path();
    let d = load_settings(home);
    assert_eq!(d.agent, AgentChoice::Claude);
    assert!(d.auto_approve_ovs_tools);
    assert_eq!(
        d.claude_auth,
        ClaudeAuth::Plan,
        "Claude Code uses your Claude plan by default"
    );

    let s = Settings {
        agent: AgentChoice::Custom,
        talk: Talk::OwnApp,
        custom_command: Some("x".into()),
        auto_approve_ovs_tools: false,
        claude_auth: ClaudeAuth::ApiKey,
        developer_mode: true,
        ..Settings::default()
    };
    save_settings(home, &s).unwrap();
    assert_eq!(load_settings(home), s);
    let file = std::fs::read_to_string(home.join("settings.json")).unwrap();
    assert!(file.contains(r#""claudeAuth": "apiKey""#), "{file}");

    std::fs::write(
        home.join("settings.json"),
        r#"{"agent":"external","autoApproveOvsTools":"yes","claudeAuth":"bogus"}"#,
    )
    .unwrap();
    let parsed = load_settings(home);
    // One choice held both once; "external" meant an agent in its own app. The chat has Claude Code then, as at first.
    assert_eq!(parsed.agent, AgentChoice::Claude);
    assert_eq!(parsed.talk, Talk::OwnApp);
    assert!(
        parsed.auto_approve_ovs_tools,
        "a malformed value falls back to the default"
    );
    assert_eq!(parsed.claude_auth, ClaudeAuth::Plan);

    // Anything else that is saved today opens on the chat, with its agent and how it pays.
    for (file, agent, auth) in [
        (
            r#"{"agent":"claude","claudeAuth":"apiKey"}"#,
            AgentChoice::Claude,
            ClaudeAuth::ApiKey,
        ),
        (r#"{"agent":"codex"}"#, AgentChoice::Codex, ClaudeAuth::Plan),
        (
            r#"{"agent":"custom","customCommand":"gemini --acp"}"#,
            AgentChoice::Custom,
            ClaudeAuth::Plan,
        ),
    ] {
        std::fs::write(home.join("settings.json"), file).unwrap();
        let s = load_settings(home);
        assert_eq!(
            (s.agent, s.talk, s.claude_auth),
            (agent, Talk::Here, auth),
            "{file}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_piped_stdin_reaches_the_child() {
    let spec = SpawnSpec::new(node().into_os_string())
        .args(["-e", "process.stdin.pipe(process.stdout)"])
        .stdin_piped();
    let sp = tokio::task::spawn_blocking(move || RealSpawner.spawn(&spec))
        .await
        .unwrap()
        .unwrap();
    let mut stdin = sp.stdin.expect("piped stdin");
    stdin.write_all(b"hello acp\n").await.unwrap();
    stdin.flush().await.unwrap();
    let mut lines = BufReader::new(sp.stdout.unwrap()).lines();
    assert_eq!(
        lines.next_line().await.unwrap().as_deref(),
        Some("hello acp")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn stdin_stays_closed_by_default() {
    let spec = SpawnSpec::new(node().into_os_string()).args(["-e", "1"]);
    let sp = tokio::task::spawn_blocking(move || RealSpawner.spawn(&spec))
        .await
        .unwrap()
        .unwrap();
    assert!(sp.stdin.is_none());
}

/// The real OS keychain: set, read back, delete (a throwaway account, removed at the end). Ignored by default because
/// it touches the user's keychain; run with `--ignored`.
#[test]
#[ignore]
fn keychain_round_trip() {
    use ovs_core::secrets::KeychainSecrets;
    let account = format!("ovs-test-{}", std::process::id());
    let k = KeychainSecrets;
    k.set(&account, "sk-test-value").unwrap();
    assert_eq!(k.get(&account).as_deref(), Some("sk-test-value"));
    k.delete(&account).unwrap();
    assert_eq!(k.get(&account), None);
    k.delete(&account).unwrap();
}
