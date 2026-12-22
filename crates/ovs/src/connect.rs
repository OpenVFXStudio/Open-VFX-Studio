//! `ovs connect claude|codex` (port of `packages/cli/src/connect.ts`): registers the OVS MCP server with an agent and
//! installs the playbook. Blocking (file IO, runs `claude`).
use std::ffi::OsStr;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ovs_core::McpLaunch;

pub type ExecFn<'a> = Box<dyn FnMut(&str, &[String]) -> io::Result<i32> + 'a>;
/// Finds the `claude` CLI from the user's home.
pub type FindFn<'a> = Box<dyn FnMut(&Path) -> Option<PathBuf> + 'a>;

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

/// `JSON.stringify(s)`: a TOML basic string.
fn toml_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// The `[mcp_servers.ovs]` block text (no trailing newline) using the given line ending.
fn codex_block(l: &McpLaunch, eol: &str) -> String {
    let mut lines = vec![
        "[mcp_servers.ovs]".to_string(),
        format!("command = {}", toml_string(&l.command)),
        format!(
            "args = [{}]",
            l.args
                .iter()
                .map(|a| toml_string(a))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    ];
    let env: Vec<String> = l
        .env
        .iter()
        .flatten()
        .map(|(k, v)| format!("{k} = {}", toml_string(v)))
        .collect();
    if !env.is_empty() {
        lines.push(format!("env = {{ {} }}", env.join(", ")));
    }
    lines.join(eol)
}

/// `^[ \t]*\[[ \t]*mcp_servers[ \t]*\.[ \t]*(?:ovs|"ovs")[ \t]*\][ \t]*(?:#[^\r\n]*)?$` on one line's text.
fn is_ovs_header(line: &str) -> bool {
    let ws = |s: &str| s.trim_start_matches([' ', '\t']).to_string();
    let s = ws(line);
    let Some(s) = s.strip_prefix('[') else {
        return false;
    };
    let s = ws(s);
    let Some(s) = s.strip_prefix("mcp_servers") else {
        return false;
    };
    let s = ws(s);
    let Some(s) = s.strip_prefix('.') else {
        return false;
    };
    let s = ws(s);
    let Some(s) = s.strip_prefix("\"ovs\"").or_else(|| s.strip_prefix("ovs")) else {
        return false;
    };
    let s = ws(s);
    let Some(s) = s.strip_prefix(']') else {
        return false;
    };
    let s = ws(s);
    s.is_empty() || s.starts_with('#')
}

/// The first `[mcp_servers.ovs]` header line: (start, length). Lines end at `\r` or `\n`, as JS multiline `^`/`$`.
fn find_header(toml: &str) -> Option<(usize, usize)> {
    let mut start = 0;
    loop {
        let rest = &toml[start..];
        let len = rest.find(['\r', '\n']).unwrap_or(rest.len());
        if is_ovs_header(&rest[..len]) {
            return Some((start, len));
        }
        if len == rest.len() {
            return None;
        }
        start += len + 1;
    }
}

/// Index of the first `\r?\n[ \t]*\[` in `s`.
fn next_table(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    for (i, _) in s.match_indices('\n') {
        let after = s[i + 1..].trim_start_matches([' ', '\t']);
        if after.starts_with('[') {
            return Some(if i > 0 && b[i - 1] == b'\r' { i - 1 } else { i });
        }
    }
    None
}

/// The trailing `(?:\r?\n)*` of `s`.
fn trailing_newlines(s: &str) -> &str {
    let mut end = s.len();
    loop {
        let head = &s[..end];
        if head.ends_with("\r\n") {
            end -= 2;
        } else if head.ends_with('\n') {
            end -= 1;
        } else {
            break;
        }
    }
    &s[end..]
}

/// Adds or replaces the `[mcp_servers.ovs]` table in a config.toml text; everything else is left untouched.
pub fn upsert_codex_block(toml: &str, l: &McpLaunch) -> String {
    let eol = if toml.contains("\r\n") { "\r\n" } else { "\n" };
    if let Some((start, len)) = find_header(toml) {
        let after = start + len;
        // Keep the blank-line/newline separation that follows the old block.
        let end = next_table(&toml[after..]).map_or(toml.len(), |i| after + i);
        let trailing = trailing_newlines(&toml[start..end]);
        return format!(
            "{}{}{}{}",
            &toml[..start],
            codex_block(l, eol),
            trailing,
            &toml[end..]
        );
    }
    let sep = if toml.is_empty() {
        String::new()
    } else if toml.ends_with('\n') {
        eol.to_string()
    } else {
        format!("{eol}{eol}")
    };
    format!("{toml}{sep}{}{eol}", codex_block(l, eol))
}

/// Runs `ovs connect <agent>`; `Err` is the message the CLI prints after `error: ` (exit 1).
pub fn run_connect(agent: &str, yes: bool, d: &mut ConnectDeps) -> Result<(), String> {
    if agent != "claude" && agent != "codex" {
        return Err(format!("unknown agent \"{agent}\" (use claude or codex)"));
    }
    let home = match d.home.clone().or_else(std::env::home_dir) {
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
        let cli = (d.find_claude)(&home);
        let setup = ovs_core::claude_connect::ClaudeSetup {
            home: home.clone(),
            launch: launch.clone(),
            skills,
        };
        let st = ovs_core::claude_connect::state(&setup, cli.as_deref());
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
            match &cli {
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
        let how = ovs_core::claude_connect::connect(&setup, cli.as_deref(), &mut |c, a| {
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

    let dir = home.join(".codex");
    let config_path = dir.join("config.toml");
    let guide_path = ovs_core::claude_connect::codex_guide_path(&home);
    (d.print)("This will:");
    (d.print)(&format!(
        "  add or update the [mcp_servers.ovs] block in {}:",
        config_path.display()
    ));
    for line in codex_block(&launch, "\n").split('\n') {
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
    let guide = ovs_core::claude_connect::read_playbook(&playbooks, Path::new("AGENTS.md"))?;
    let current = match std::fs::read_to_string(&config_path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    // A link stays a link: what it leads to is written.
    let config_path = std::fs::canonicalize(&config_path).unwrap_or(config_path);
    ovs_disk::write_whole(&config_path, upsert_codex_block(&current, &launch))
        .map_err(|e| e.to_string())?;
    ovs_disk::write_whole(&guide_path, guide).map_err(|e| e.to_string())?;
    (d.print)(&format!(
        "Updated {} and wrote {}",
        config_path.display(),
        guide_path.display()
    ));
    Ok(())
}
