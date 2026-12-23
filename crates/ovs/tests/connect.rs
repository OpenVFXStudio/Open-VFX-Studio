//! Port of `packages/cli/test/connect.test.ts` (10 cases) plus Review Focus 3 (a fake `claude.cmd` in a dir with a
//! space receiving args with spaces and quotes).
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ovs::connect::{ConnectDeps, real_exec, run_connect, upsert_codex_block};
use ovs_core::agent_link::program::{Program, Source};
use ovs_core::{McpLaunch, mcp_launch_command};

struct Tmp(PathBuf);

impl Tmp {
    fn new(prefix: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!(
            "{prefix}{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Execs = Rc<RefCell<Vec<(String, Vec<String>)>>>;

struct World {
    home: Tmp,
    out: Rc<RefCell<Vec<String>>>,
    execs: Execs,
    answers: Rc<RefCell<Vec<bool>>>,
    /// Where the `claude` CLI is (`None`: not installed).
    cli: Option<PathBuf>,
}

impl World {
    fn new() -> World {
        World {
            home: Tmp::new("ovs-home-"),
            out: Rc::default(),
            execs: Rc::default(),
            answers: Rc::default(),
            cli: Some(PathBuf::from("claude")),
        }
    }

    fn deps(&self, exit_code: i32) -> ConnectDeps<'static> {
        let (out, execs, answers) = (self.out.clone(), self.execs.clone(), self.answers.clone());
        ConnectDeps {
            exec: Box::new(move |c, a| {
                execs.borrow_mut().push((c.to_string(), a.to_vec()));
                Ok(exit_code)
            }),
            confirm: Box::new(move |_| {
                let mut a = answers.borrow_mut();
                if a.is_empty() { false } else { a.remove(0) }
            }),
            print: Box::new(move |s| out.borrow_mut().push(s.to_string())),
            launch: None,
            playbook_dir: None,
            home: Some(self.home.path().to_path_buf()),
            find_claude: {
                let cli = self.cli.clone();
                Box::new(move |_| cli.clone().map(program))
            },
        }
    }

    fn read(&self, rel: &[&str]) -> String {
        let mut p = self.home.path().to_path_buf();
        for r in rel {
            p.push(r);
        }
        std::fs::read_to_string(p).unwrap()
    }
}

fn count(s: &str, needle: &str) -> usize {
    s.matches(needle).count()
}

fn q(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

#[test]
fn yes_twice_leaves_exactly_one_mcp_servers_ovs_block_and_writes_ovs_agents_md() {
    let w = World::new();
    run_connect("codex", true, &mut w.deps(0)).unwrap();
    run_connect("codex", true, &mut w.deps(0)).unwrap();
    let toml = w.read(&[".codex", "config.toml"]);
    assert_eq!(count(&toml, "[mcp_servers.ovs]"), 1);
    let l = mcp_launch_command().unwrap();
    assert!(
        toml.contains(&format!("command = {}", q(&l.command))),
        "{toml}"
    );
    let args = l.args.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ");
    assert!(toml.contains(&format!("args = [{args}]")), "{toml}");
    assert!(w.read(&[".codex", "ovs-AGENTS.md"]).contains("begin_run"));
}

#[test]
fn preserves_the_rest_of_an_existing_config_byte_for_byte_replacing_only_the_ovs_block() {
    let w = World::new();
    let before = "model = \"x\"\r\n\r\n[mcp_servers.other]\r\ncommand = \"o\"\r\n";
    let old = "\r\n[mcp_servers.ovs]\r\ncommand = \"old\"\r\nargs = [\"old\"]\r\n";
    let after = "\r\n[mcp_servers.zzz]\r\ncommand = \"z\"";
    std::fs::create_dir_all(w.home.path().join(".codex")).unwrap();
    std::fs::write(
        w.home.path().join(".codex").join("config.toml"),
        format!("{before}{old}{after}"),
    )
    .unwrap();
    run_connect("codex", true, &mut w.deps(0)).unwrap();
    let toml = w.read(&[".codex", "config.toml"]);
    assert!(toml.starts_with(before), "{toml:?}");
    assert!(toml.ends_with(after), "{toml:?}");
    assert!(!toml.contains("\"old\""));
    assert_eq!(count(&toml, "[mcp_servers.ovs]"), 1);
}

#[test]
fn asks_first_and_changes_nothing_on_n_and_on_eof_default() {
    let w = World::new();
    w.answers.borrow_mut().push(false);
    run_connect("codex", false, &mut w.deps(0)).unwrap();
    assert!(!w.home.path().join(".codex").exists());
    assert!(w.out.borrow().join("\n").contains("config.toml"));
    // EOF: no answer left is "no" too.
    run_connect("codex", false, &mut w.deps(0)).unwrap();
    assert!(!w.home.path().join(".codex").exists());
    assert_eq!(
        w.out.borrow().last().unwrap(),
        "Cancelled; nothing changed."
    );
}

#[test]
fn upsert_codex_block_appends_with_a_separating_newline() {
    let l = McpLaunch {
        command: "ovs".into(),
        args: vec!["mcp".into()],
        env: None,
    };
    assert_eq!(
        upsert_codex_block("a = 1", &l),
        "a = 1\n\n[mcp_servers.ovs]\ncommand = \"ovs\"\nargs = [\"mcp\"]\ntool_timeout_sec = 600\n"
    );
    // Also: empty file, a quoted-key header with a comment, and env.
    assert_eq!(
        upsert_codex_block("", &l),
        "[mcp_servers.ovs]\ncommand = \"ovs\"\nargs = [\"mcp\"]\ntool_timeout_sec = 600\n"
    );
    let env = McpLaunch {
        env: Some(BTreeMap::from([("K".to_string(), "v w".to_string())])),
        ..l.clone()
    };
    assert_eq!(
        upsert_codex_block(
            "x = 1\n[ mcp_servers . \"ovs\" ] # mine\ncommand = \"old\"\n\n[z]\n",
            &env
        ),
        "x = 1\n[mcp_servers.ovs]\ncommand = \"ovs\"\nargs = [\"mcp\"]\nenv = { K = \"v w\" }\ntool_timeout_sec = 600\n\n[z]\n"
    );
}

#[test]
fn yes_runs_claude_mcp_add_scope_user_ovs_launch_command_and_installs_the_skill() {
    let w = World::new();
    run_connect("claude", true, &mut w.deps(0)).unwrap();
    let l = mcp_launch_command().unwrap();
    let env: Vec<String> = l
        .env
        .iter()
        .flatten()
        .map(|(k, v)| format!("--env={k}={v}"))
        .collect();
    let mut args: Vec<String> = ["mcp", "add", "--scope", "user"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    args.extend(env);
    args.extend(["ovs".to_string(), "--".to_string(), l.command.clone()]);
    args.extend(l.args.clone());
    assert_eq!(*w.execs.borrow(), vec![("claude".to_string(), args)]);
    let skill = w.read(&[".claude", "skills", "ovs-editor", "SKILL.md"]);
    assert!(
        skill.starts_with("---\nname: ovs-editor") || skill.starts_with("---\r\nname: ovs-editor")
    );
    let models = w.read(&[".claude", "skills", "ovs-models", "SKILL.md"]);
    assert!(
        models.starts_with("---\nname: ovs-models")
            || models.starts_with("---\r\nname: ovs-models")
    );
    let out = w.out.borrow().join("\n");
    for name in ["ovs-editor", "ovs-models"] {
        let p = w
            .home
            .path()
            .join(".claude")
            .join("skills")
            .join(name)
            .join("SKILL.md");
        assert!(
            out.contains(&format!("  write: {}", p.display())),
            "{name}: {out}"
        );
    }
}

#[test]
fn does_not_run_anything_when_the_user_declines() {
    let w = World::new();
    w.answers.borrow_mut().push(false);
    run_connect("claude", false, &mut w.deps(0)).unwrap();
    assert!(w.execs.borrow().is_empty());
    assert!(!w.home.path().join(".claude").exists());
}

/// The same rules as the desktop app's connect (ovs_core::claude_connect): when `claude mcp add` fails, OVS registers
/// itself in Claude Code's user config instead, and installs the skill.
#[test]
fn when_claude_fails_it_registers_in_claude_json_and_installs_the_skill() {
    let w = World::new();
    run_connect("claude", true, &mut w.deps(1)).unwrap();
    assert_eq!(w.execs.borrow().len(), 1);
    let cfg: serde_json::Value = serde_json::from_str(&w.read(&[".claude.json"])).unwrap();
    assert!(cfg["mcpServers"]["ovs"]["command"].is_string(), "{cfg}");
    assert!(
        w.read(&[".claude", "skills", "ovs-editor", "SKILL.md"])
            .contains("name: ovs-editor")
    );
}

/// Windows found it: Claude Code's CLI is often not on PATH (the desktop app, or an npm or native install elsewhere).
#[test]
fn without_the_claude_cli_it_registers_in_claude_json_and_installs_the_skill() {
    let mut w = World::new();
    w.cli = None;
    run_connect("claude", true, &mut w.deps(0)).unwrap();
    assert!(w.execs.borrow().is_empty());
    let cfg: serde_json::Value = serde_json::from_str(&w.read(&[".claude.json"])).unwrap();
    assert!(cfg["mcpServers"]["ovs"]["command"].is_string(), "{cfg}");
    assert!(
        w.read(&[".claude", "skills", "ovs-editor", "SKILL.md"])
            .contains("name: ovs-editor")
    );
    assert!(
        w.out.borrow().iter().any(|l| l.contains(".claude.json")),
        "{:?}",
        w.out.borrow()
    );
}

/// Running it again after an update: OVS is registered already, so only the skill changes (an edited one is kept).
#[test]
fn when_already_registered_it_only_updates_the_skill_keeping_the_old_one() {
    let mut w = World::new();
    w.cli = None;
    run_connect("claude", true, &mut w.deps(0)).unwrap();
    let skill = w.home.path().join(".claude/skills/ovs-editor/SKILL.md");
    std::fs::write(
        &skill,
        "---
name: ovs-editor
---
an old guide
",
    )
    .unwrap();
    w.cli = Some(PathBuf::from("claude"));
    run_connect("claude", true, &mut w.deps(0)).unwrap();
    assert!(
        w.execs.borrow().is_empty(),
        "no claude mcp add when registered"
    );
    assert!(
        w.read(&[".claude", "skills", "ovs-editor", "SKILL.md"])
            .contains("## Guides")
    );
    assert!(
        w.read(&[".claude", "skills", "ovs-editor", "SKILL.md.bak"])
            .contains("an old guide")
    );
    // Only the edited skill was written again: the other one has no .bak.
    assert!(
        !w.home
            .path()
            .join(".claude/skills/ovs-models/SKILL.md.bak")
            .exists()
    );
    assert!(
        w.read(&[".claude", "skills", "ovs-models", "SKILL.md"])
            .contains("name: ovs-models")
    );
}

/// An OVS update that brings a new skill: connecting again installs only that one, and says so.
#[test]
fn a_new_skill_after_an_update_is_installed_alone() {
    let mut w = World::new();
    w.cli = None;
    run_connect("claude", true, &mut w.deps(0)).unwrap();
    let models = w.home.path().join(".claude/skills/ovs-models");
    std::fs::remove_dir_all(&models).unwrap();
    w.out.borrow_mut().clear();
    run_connect("claude", true, &mut w.deps(0)).unwrap();
    let out = w.out.borrow().join("\n");
    assert!(out.contains("ovs-models"), "{out}");
    assert!(
        !out.contains(&format!(
            "  write: {}",
            w.home
                .path()
                .join(".claude")
                .join("skills")
                .join("ovs-editor")
                .join("SKILL.md")
                .display()
        )),
        "{out}"
    );
    assert!(models.join("SKILL.md").is_file());
    // Now everything is up to date.
    w.out.borrow_mut().clear();
    run_connect("claude", true, &mut w.deps(0)).unwrap();
    assert!(
        w.out.borrow().join("\n").contains("Already set up"),
        "{:?}",
        w.out.borrow()
    );
}

#[test]
fn agents_md_is_the_skill_md_body() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("playbooks");
    let skill =
        std::fs::read_to_string(root.join("claude").join("ovs-editor").join("SKILL.md")).unwrap();
    let agents = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
    // Strip the `---\n...\n---\n\n` front matter.
    let nl = if skill.contains("\r\n") { "\r\n" } else { "\n" };
    let fm_end = skill[3..]
        .find(&format!("{nl}---{nl}{nl}"))
        .map(|i| i + 3 + 2 * nl.len() + 3 + nl.len())
        .unwrap();
    assert_eq!(&skill[fm_end..], agents);
}

/// A `claude` shim (`.cmd` on Windows) in `dir` that writes its argv as JSON to `log`.
fn fake_claude(dir: &Path, log: &Path, exit_code: i32) {
    std::fs::create_dir_all(dir).unwrap();
    let body = format!(
        "node -e \"require('fs').writeFileSync(process.argv[1], JSON.stringify(process.argv.slice(2)))\" \"{}\"",
        log.display()
    );
    if cfg!(windows) {
        std::fs::write(
            dir.join("claude.cmd"),
            format!("@echo off\r\n{body} %*\r\nexit /b {exit_code}\r\n"),
        )
        .unwrap();
    } else {
        let p = dir.join("claude");
        std::fs::write(&p, format!("#!/bin/sh\n{body} \"$@\"\nexit {exit_code}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

fn program(path: PathBuf) -> Program {
    Program {
        path,
        version: String::new(),
        source: Source::Installed,
        held: None,
    }
}

fn real_deps_with(home: &Path, path_env: PathBuf, launch: McpLaunch) -> ConnectDeps<'static> {
    ConnectDeps {
        exec: Box::new(move |c, a| real_exec(c, a, Some(path_env.as_os_str()))),
        confirm: Box::new(|_| false),
        print: Box::new(|_| {}),
        launch: Some(launch),
        playbook_dir: None,
        home: Some(home.to_path_buf()),
        find_claude: Box::new(|_| Some(program("claude".into()))),
    }
}

#[test]
fn claude_receives_exactly_mcp_add_scope_user_env_k_v_ovs_command_args() {
    let w = World::new();
    let shim = Tmp::new("ovs-shim-");
    let log = shim.path().join("argv.txt");
    fake_claude(shim.path(), &log, 0);
    let launch = McpLaunch {
        command: "C:\\Program Files\\nodejs\\node.exe".into(),
        args: vec!["C:\\x y\\ovs.mjs".into(), "mcp".into()],
        env: Some(BTreeMap::from([(
            "ELECTRON_RUN_AS_NODE".to_string(),
            "1".to_string(),
        )])),
    };
    run_connect(
        "claude",
        true,
        &mut real_deps_with(w.home.path(), shim.path().to_path_buf(), launch.clone()),
    )
    .unwrap();
    let got: Vec<String> = serde_json::from_str(&std::fs::read_to_string(&log).unwrap()).unwrap();
    let mut want: Vec<String> = [
        "mcp",
        "add",
        "--scope",
        "user",
        "--env=ELECTRON_RUN_AS_NODE=1",
        "ovs",
        "--",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    want.push(launch.command.clone());
    want.extend(launch.args.clone());
    assert_eq!(got, want);
}

/// Review Focus 3: the shim lives in a folder with a space (`Program Files (x86)\fake claude`), the home has a space,
/// and the launch arguments carry spaces, quotes and `&`. Each must arrive as one argv element, unchanged.
#[test]
fn review_focus_3_fake_claude_cmd_in_a_dir_with_a_space_gets_args_with_spaces_quotes_and_amp_intact()
 {
    let w = World::new();
    let root = Tmp::new("ovs-rf3-");
    let shim = root.path().join("Program Files (x86)").join("fake claude");
    let log = root.path().join("argv log.json");
    fake_claude(&shim, &log, 0);
    let launch = McpLaunch {
        command: root
            .path()
            .join("내 ovs")
            .join("ovs.exe")
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "say \"hi\" there".into(),
            "a&b".into(),
            "x & echo pwned".into(),
            "mcp".into(),
        ],
        env: None,
    };
    run_connect(
        "claude",
        true,
        &mut real_deps_with(w.home.path(), shim.clone(), launch.clone()),
    )
    .unwrap();
    let got: Vec<String> = serde_json::from_str(&std::fs::read_to_string(&log).unwrap()).unwrap();
    println!("recorded argv: {got:?}");
    let mut want: Vec<String> = ["mcp", "add", "--scope", "user", "ovs", "--"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    want.push(launch.command.clone());
    want.extend(launch.args.clone());
    assert_eq!(got, want);
    assert!(
        w.home
            .path()
            .join(".claude")
            .join("skills")
            .join("ovs-editor")
            .join("SKILL.md")
            .is_file()
    );
}

#[test]
fn reports_a_missing_playbooks_directory_clearly() {
    let w = World::new();
    let mut d = w.deps(0);
    d.playbook_dir = Some(w.home.path().join("nope"));
    let e = run_connect("codex", true, &mut d).unwrap_err();
    assert!(e.contains("playbook file not found"), "{e}");
}

#[test]
fn unknown_agents_are_refused() {
    let w = World::new();
    assert_eq!(
        run_connect("vim", true, &mut w.deps(0)).unwrap_err(),
        "unknown agent \"vim\" (use claude or codex)"
    );
}
