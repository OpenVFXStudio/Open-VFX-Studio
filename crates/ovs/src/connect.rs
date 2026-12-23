//! `ovs connect claude|codex` (port of `packages/cli/src/connect.ts`): registers the OVS MCP server with an agent and
//! installs the playbook. Blocking (file IO, runs `claude`).
use std::ffi::OsStr;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ovs_core::McpLaunch;
use ovs_core::agent_link::program::Program;
pub use ovs_core::codex_connect::upsert_codex_block;
use ovs_core::codex_connect::{CodexSetup, codex_block, own_timeout};

pub type ExecFn<'a> = Box<dyn FnMut(&str, &[String]) -> io::Result<i32> + 'a>;
/// Finds the `claude` CLI from the user's home.
pub type FindFn<'a> = Box<dyn FnMut(&Path) -> Option<Program> + 'a>;

pub struct ConnectDeps<'a> {
    /// Runs a command with inherited stdio; its exit code.
    pub exec: ExecFn<'a>,
    /// Asks a yes/no question (default no).
    pub confirm: Box<dyn FnMut(&str) -> bool + 'a>,
    pub print: Box<dyn FnMut(&str) + 'a>,
    /// Overrides the launch command (tests); default [`ovs_core::mcp_launch_command`].
    pub launch: Option<McpLaunch>,
    /// Overrides the playbooks directory (tests); default [`default_playbooks`].
    pub playbook_dir: Option<PathBuf>,
    /// Overrides the user's home (tests); default `std::env::home_dir` (USERPROFILE / HOME).
    pub home: Option<PathBuf>,
    /// Where the `claude` CLI is, given the home; default [`ovs_core::claude_connect::find_cli`] (PATH, then where
    /// its installers put it; only one signed by Anthropic). `None`: OVS registers itself in `~/.claude.json`.
    pub find_claude: FindFn<'a>,
}

/// Runs `command` (found on `path_env` or PATH with PATHEXT, so `claude` finds `claude.cmd`) with separate args and
/// inherited stdio; std quotes each argument for a `.cmd` shim. Its exit code (1 when killed).
pub fn real_exec(command: &str, args: &[String], path_env: Option<&OsStr>) -> io::Result<i32> {
    let exe = ovs_core::process::resolve_program(OsStr::new(command), path_env, None)
        .map_err(|e| io::Error::new(e.kind(), format!("spawn {command} ENOENT")))?;
    let status = Command::new(exe)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()?;
    Ok(status.code().unwrap_or(1))
}

/// Reads one line from stdin after printing `q`; yes only for `y` / `yes` (any case). EOF is no.
fn real_confirm(q: &str) -> bool {
    print!("{q}");
    let _ = io::stdout().flush();
    let mut line = String::new();
    match io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => false,
        Ok(_) => {
            let a = line.trim();
            a.eq_ignore_ascii_case("y") || a.eq_ignore_ascii_case("yes")
        }
    }
}

pub fn real_deps() -> ConnectDeps<'static> {
    ConnectDeps {
        exec: Box::new(|c, a| real_exec(c, a, None)),
        confirm: Box::new(real_confirm),
        print: Box::new(|s| println!("{s}")),
        launch: None,
        playbook_dir: None,
        home: None,
        find_claude: Box::new(ovs_core::claude_connect::find_cli),
    }
}

/// `<exe dir>/playbooks` when shipped, else the repo's `playbooks/` (walking up from the exe dir), like P6.
// TODO(Plan 5 packaging): ship playbooks/ next to the installed binary.
pub fn default_playbooks() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    ovs_core::resolve_resource(
        None,
        exe_dir.as_deref(),
        "playbooks",
        "playbooks",
        |p| p.is_dir(),
        ovs_media::platform::workspace_root_from,
    )
}

/// Runs `ovs connect <agent>`; `Err` is the message the CLI prints after `error: ` (exit 1).
pub fn run_connect(agent: &str, yes: bool, d: &mut ConnectDeps) -> Result<(), String> {
    if agent != "claude" && agent != "codex" {
        return Err(format!("unknown agent \"{agent}\" (use claude or codex)"));
    }
    let given = d
        .home
        .clone()
        .or_else(ovs_core::claude_connect::agents_home_from_env);
    let home = match given.or_else(std::env::home_dir) {
        Some(h) => h,
        None => return Err("cannot find the home directory".into()),
    };
    let launch = match d.launch.clone() {
        Some(l) => l,
        None => ovs_core::mcp_launch_command().map_err(|e| e.to_string())?,
    };
    let playbooks = d.playbook_dir.clone().unwrap_or_else(default_playbooks);

    if agent == "claude" {
        // The same rules as the desktop app's connect (ovs_core::claude_connect): register with the claude CLI when
        // there is one, else (or when it fails) in Claude Code's user config; skip what is set up already; keep an
        // edited skill as its SKILL.md.bak. Every shipped skill (ovs-editor, ovs-models, ovs-styles) on its own.
        let skills = ovs_core::claude_connect::read_skills(&playbooks)?;
        // Held until it has run: only then is it the file that was checked.
        let found = (d.find_claude)(&home);
        let cli = found.as_ref().map(|p| p.path.as_path());
        let setup = ovs_core::claude_connect::ClaudeSetup {
            home: home.clone(),
            launch: launch.clone(),
            skills,
        };
        let st = ovs_core::claude_connect::state(&setup, cli);
        if st.done() {
            (d.print)(&format!(
                "Already set up: the ovs MCP server and the {} skills are up to date.",
                ovs_core::claude_connect::SKILLS.join(", ")
            ));
            return Ok(());
        }
        // The skills to write, in the shipped order.
        let to_write: Vec<String> = setup
            .skills
            .iter()
            .filter(|(name, _)| st.skills.get(name).is_some_and(|v| *v != "ok"))
            .map(|(name, _)| {
                ovs_core::claude_connect::skill_path(&home, name)
                    .display()
                    .to_string()
            })
            .collect();
        let written = to_write.join(" and ");
        (d.print)("This will:");
        if st.mcp != "ok" {
            match cli {
                // I10: --scope user so the server is available in every project.
                Some(_) => {
                    let mut cmd = vec!["claude".to_string()];
                    cmd.extend(ovs_core::claude_connect::add_args(&launch));
                    (d.print)(&format!("  run: {}", cmd.join(" ")));
                }
                None => (d.print)(&format!(
                    "  add the ovs MCP server to {} (no claude CLI found that OVS can check)",
                    home.join(".claude.json").display()
                )),
            }
        }
        for p in &to_write {
            (d.print)(&format!("  write: {p}"));
        }
        if !yes && !(d.confirm)("Proceed? [y/N] ") {
            (d.print)("Cancelled; nothing changed.");
            return Ok(());
        }
        let exec = &mut d.exec;
        let how = ovs_core::claude_connect::connect(&setup, cli, &mut |c, a| {
            exec(&c.to_string_lossy(), a)
        })?;
        if st.mcp != "ok" && st.skill != "ok" {
            (d.print)(&format!(
                "Registered the ovs MCP server with Claude Code and installed {written}"
            ));
        } else if st.skill != "ok" {
            (d.print)(&format!(
                "Installed {written} (the ovs MCP server was registered already)"
            ));
        } else {
            (d.print)("Registered the ovs MCP server with Claude Code");
        }
        (d.print)(&format!("({how})"));
        return Ok(());
    }

    let config_path = ovs_core::codex_connect::config_path(&home);
    let guide_path = ovs_core::claude_connect::codex_guide_path(&home);
    (d.print)("This will:");
    (d.print)(&format!(
        "  add or update the [mcp_servers.ovs] block in {}:",
        config_path.display()
    ));
    let now = std::fs::read_to_string(&config_path).unwrap_or_default();
    for line in codex_block(&launch, own_timeout(&now), "\n").split('\n') {
        (d.print)(&format!("    {line}"));
    }
    (d.print)(&format!(
        "  write: {} (reference it from your AGENTS.md to use it)",
        guide_path.display()
    ));
    if !yes && !(d.confirm)("Proceed? [y/N] ") {
        (d.print)("Cancelled; nothing changed.");
        return Ok(());
    }
    let wrote = ovs_core::codex_connect::connect(&CodexSetup {
        guide: ovs_core::claude_connect::read_playbook(&playbooks, Path::new("AGENTS.md"))?,
        home,
        launch,
    })?;
    if wrote.is_empty() {
        (d.print)("Already set up: nothing to change.");
        return Ok(());
    }
    let files: Vec<String> = wrote.iter().map(|p| p.display().to_string()).collect();
    (d.print)(&format!("Wrote {}", files.join(" and ")));
    Ok(())
}
