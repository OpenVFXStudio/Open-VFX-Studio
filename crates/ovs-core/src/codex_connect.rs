//! Connecting OVS to Codex (the app and the terminal share `~/.codex/config.toml`): the `[mcp_servers.ovs]` table, with
//! everything else in the file left byte for byte, and OVS's guide beside it (`ovs-AGENTS.md`). The agent window's
//! Connect and `ovs connect codex` do the same through here. Codex's sign-in (`auth.json`) is never read.
use std::io;
use std::path::{Path, PathBuf};

use crate::McpLaunch;
use crate::claude_connect::{ConnectState, codex_guide_path};

/// What to connect: the user's home, how Codex starts this OVS's MCP server, and the guide's text.
#[derive(Debug, Clone)]
pub struct CodexSetup {
    pub home: PathBuf,
    pub launch: McpLaunch,
    pub guide: String,
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join(".codex").join("config.toml")
}

/// `JSON.stringify(s)`: a TOML basic string.
fn toml_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// How long Codex waits for one of OVS's tools. Its own 60 seconds end a wait for a render, a model or a mask
/// (`get_job`'s waitSec goes up to 300) while the work goes on.
pub const TOOL_TIMEOUT_SEC: u32 = 600;

/// The `[mcp_servers.ovs]` block text (no trailing newline) using the given line ending. `own_timeout`: what the user set
/// for `tool_timeout_sec` ([`own_timeout`]).
pub fn codex_block(l: &McpLaunch, own_timeout: Option<&str>, eol: &str) -> String {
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
    lines.push(match own_timeout {
        Some(own) => format!("tool_timeout_sec = {own}"),
        None => timeout_line(),
    });
    lines.join(eol)
}

fn timeout_line() -> String {
    format!("tool_timeout_sec = {TOOL_TIMEOUT_SEC}")
}

/// What the `[mcp_servers.ovs]` table of a config.toml text says for `tool_timeout_sec`, as written there.
pub fn own_timeout(toml: &str) -> Option<&str> {
    let (start, len) = find_header(toml)?;
    line_of(table_body(&toml[start + len..]), "tool_timeout_sec").map(str::trim)
}

/// [`own_timeout`] of the user's Codex settings, in seconds.
pub fn own_timeout_sec(home: &Path) -> Option<f64> {
    let toml = std::fs::read_to_string(config_path(home)).ok()?;
    let own = own_timeout(&toml)?.split('#').next()?;
    let sec: f64 = own.trim().replace('_', "").parse().ok()?;
    (sec.is_finite() && sec > 0.0).then_some(sec)
}

/// What of `rest`, the text after a table's header, belongs to the table.
fn table_body(rest: &str) -> &str {
    &rest[..next_table(rest).unwrap_or(rest.len())]
}

/// What follows `key =` in a table's lines.
fn line_of<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    body.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then_some(v)
    })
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

/// Adds or replaces the `[mcp_servers.ovs]` table in a config.toml text; everything else is left untouched. A table that
/// starts this OVS and only lacks the time a tool may take gets that line; a time the user set stays in every case.
pub fn upsert_codex_block(toml: &str, l: &McpLaunch) -> String {
    let eol = if toml.contains("\r\n") { "\r\n" } else { "\n" };
    if let Some((start, len)) = find_header(toml) {
        let after = start + len;
        if mcp_state(toml, l) == "outdated" {
            return format!(
                "{}{eol}{}{}",
                &toml[..after],
                timeout_line(),
                &toml[after..]
            );
        }
        // Keep the blank-line/newline separation that follows the old block.
        let end = next_table(&toml[after..]).map_or(toml.len(), |i| after + i);
        let trailing = trailing_newlines(&toml[start..end]);
        return format!(
            "{}{}{}{}",
            &toml[..start],
            codex_block(l, own_timeout(toml), eol),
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
    format!("{toml}{sep}{}{eol}", codex_block(l, None, eol))
}

/// A TOML value of one line as JSON: a basic string or an array of them reads the same; a literal string ('…') is one
/// too. `None` for anything else.
fn toml_value(text: &str) -> Option<serde_json::Value> {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix('\'') {
        return rest
            .find('\'')
            .map(|end| serde_json::Value::String(rest[..end].to_string()));
    }
    // A comment may follow the value.
    serde_json::Deserializer::from_str(t)
        .into_iter::<serde_json::Value>()
        .next()?
        .ok()
}

/// `ok` when the `[mcp_servers.ovs]` table starts this OVS, `outdated` when it does but was written by an older one (no
/// `tool_timeout_sec`), `stale` when it starts another, `missing` without one.
fn mcp_state(toml: &str, l: &McpLaunch) -> &'static str {
    let Some((start, len)) = find_header(toml) else {
        return "missing";
    };
    let body = table_body(&toml[start + len..]);
    let value = |key: &str| line_of(body, key).and_then(toml_value);
    let same_command = value("command")
        .and_then(|v| {
            v.as_str()
                .map(|c| crate::claude_connect::same_path(c, &l.command))
        })
        .unwrap_or(false);
    let same_args = value("args").is_some_and(|v| v == serde_json::json!(l.args));
    if !(same_command && same_args) {
        "stale"
    } else if own_timeout(toml).is_none() {
        "outdated"
    } else {
        "ok"
    }
}

/// Where it stands, in the shape of Claude Code's: `mcp`, and `skill` for the guide.
pub fn state(s: &CodexSetup) -> ConnectState {
    let toml = std::fs::read_to_string(config_path(&s.home)).unwrap_or_default();
    let skill = match std::fs::read_to_string(codex_guide_path(&s.home)) {
        Err(_) => "missing",
        Ok(t) if t.replace("\r\n", "\n") == s.guide.replace("\r\n", "\n") => "ok",
        Ok(_) => "outdated",
    };
    ConnectState {
        mcp: mcp_state(&toml, &s.launch),
        skill,
        skills: Default::default(),
        cli: false,
        found: s.home.join(".codex").is_dir(),
    }
}

/// Connects: adds or updates the table and writes the guide (an edited or older one is kept as `ovs-AGENTS.md.bak`).
/// The files it wrote.
pub fn connect(s: &CodexSetup) -> Result<Vec<PathBuf>, String> {
    let path = config_path(&s.home);
    let current = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let st = state(s);
    let mut wrote = Vec::new();
    if st.mcp != "ok" {
        // A link stays a link: what it leads to is written.
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        ovs_disk::write_whole(&path, upsert_codex_block(&current, &s.launch))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        wrote.push(path);
    }
    if st.skill != "ok" {
        let p = codex_guide_path(&s.home);
        if st.skill == "outdated" {
            let _ = std::fs::copy(&p, p.with_file_name("ovs-AGENTS.md.bak"));
        }
        ovs_disk::write_whole(&p, &s.guide).map_err(|e| format!("{}: {e}", p.display()))?;
        wrote.push(p);
    }
    Ok(wrote)
}
