//! Connecting OVS to Claude Code (the desktop app's Code tab and the CLI share `~/.claude.json`): register the `ovs`
//! MCP server for every project and install OVS's skills ([`SKILLS`]: ovs-editor, ovs-models, ovs-styles) (spec:
//! Open-VFX-Studio-dev specs/2026-12-08-desktop-app-connect-design.md). With the `claude` CLI when there is one, else by
//! adding only `mcpServers.ovs` to `~/.claude.json`. Credentials are never read: they are not in that file, and
//! nothing but that one key is changed.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::McpLaunch;
use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;

/// The Claude Code skills OVS ships (`playbooks/claude/<name>/SKILL.md`), installed as `~/.claude/skills/<name>/`.
pub const SKILLS: [&str; 3] = ["ovs-editor", "ovs-models", "ovs-styles"];

/// What to connect: the user's home, how Claude Code starts this OVS's MCP server, and each skill's name and text.
#[derive(Debug, Clone)]
pub struct ClaudeSetup {
    pub home: PathBuf,
    pub launch: McpLaunch,
    pub skills: Vec<(String, String)>,
}

/// Where it stands: `mcp` is `ok`, `missing` or `stale` (it points at another ovs); `skills` each skill's `ok`,
/// `missing` or `outdated`; `skill` all of them at once (`ok` when every one is, `missing` when none is installed,
/// else `outdated`); `cli` whether the `claude` CLI was found; `found` whether the agent seems to be on this computer at
/// all (its settings are there, or its CLI).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConnectState {
    pub mcp: &'static str,
    pub skill: &'static str,
    pub skills: BTreeMap<String, &'static str>,
    pub cli: bool,
    pub found: bool,
}

impl ConnectState {
    pub fn done(&self) -> bool {
        self.mcp == "ok" && self.skill == "ok"
    }
}

fn config_path(home: &Path) -> PathBuf {
    home.join(".claude.json")
}

/// `~/.claude/skills/<name>/SKILL.md`.
pub fn skill_path(home: &Path, name: &str) -> PathBuf {
    home.join(".claude")
        .join("skills")
        .join(name)
        .join("SKILL.md")
}

/// A file of the playbooks folder (`rel` inside `dir`); a missing one says the folder is missing from this install.
pub fn read_playbook(dir: &Path, rel: &Path) -> Result<String, String> {
    let p = dir.join(rel);
    std::fs::read_to_string(&p).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            format!(
                "playbook file not found: {} (the playbooks directory is missing from this install)",
                p.display()
            )
        } else {
            format!("{}: {e}", p.display())
        }
    })
}

/// The shipped skills ([`SKILLS`]) read from a playbooks folder: `(name, text)`.
pub fn read_skills(playbooks: &Path) -> Result<Vec<(String, String)>, String> {
    SKILLS
        .iter()
        .map(|name| {
            let rel = Path::new("claude").join(name).join("SKILL.md");
            read_playbook(playbooks, &rel).map(|text| (name.to_string(), text))
        })
        .collect()
}

/// The same path, as Windows compares paths (slashes and case).
pub(crate) fn same_path(a: &str, b: &str) -> bool {
    let n = |s: &str| {
        let s = s.replace('\\', "/");
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    n(a) == n(b)
}

fn mcp_state(s: &ClaudeSetup) -> &'static str {
    let Ok(text) = std::fs::read_to_string(config_path(&s.home)) else {
        return "missing";
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return "missing";
    };
    let entry = &v["mcpServers"]["ovs"];
    if entry.is_null() {
        return "missing";
    }
    let command = entry["command"].as_str().unwrap_or_default();
    let args: Vec<&str> = entry["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let want: Vec<&str> = s.launch.args.iter().map(String::as_str).collect();
    if same_path(command, &s.launch.command) && args == want {
        "ok"
    } else {
        "stale"
    }
}

/// One skill's state: `ok` (the same text, line endings aside), `missing` or `outdated`.
fn skill_state(home: &Path, name: &str, text: &str) -> &'static str {
    match std::fs::read_to_string(skill_path(home, name)) {
        Err(_) => "missing",
        Ok(t) if t.replace("\r\n", "\n") == text.replace("\r\n", "\n") => "ok",
        Ok(_) => "outdated",
    }
}

pub fn state(s: &ClaudeSetup, cli: Option<&Path>) -> ConnectState {
    let skills: BTreeMap<String, &'static str> = s
        .skills
        .iter()
        .map(|(name, text)| (name.clone(), skill_state(&s.home, name, text)))
        .collect();
    let skill = if skills.values().all(|v| *v == "ok") {
        "ok"
    } else if skills.values().all(|v| *v == "missing") {
        "missing"
    } else {
        "outdated"
    };
    ConnectState {
        mcp: mcp_state(s),
        skill,
        skills,
        cli: cli.is_some(),
        found: cli.is_some() || config_path(&s.home).is_file() || s.home.join(".claude").is_dir(),
    }
}

/// `mcp add --scope user [--env=K=V…] ovs -- <command> <args…>` (`--env=` form: `-e` would swallow the name).
pub fn add_args(l: &McpLaunch) -> Vec<String> {
    let mut a: Vec<String> = ["mcp", "add", "--scope", "user"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.extend(
        l.env
            .iter()
            .flatten()
            .map(|(k, v)| format!("--env={k}={v}")),
    );
    a.extend(["ovs".to_string(), "--".to_string(), l.command.clone()]);
    a.extend(l.args.iter().cloned());
    a
}

/// `text` (a `~/.claude.json`) with `mcpServers.ovs` set to `l`, and nothing else changed (keys keep their order).
pub fn upsert_mcp(text: &str, l: &McpLaunch) -> Result<String, String> {
    let mut v: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text)
            .map_err(|e| format!("~/.claude.json could not be read ({e}); OVS left it as it is"))?
    };
    let obj = v
        .as_object_mut()
        .ok_or("~/.claude.json is not a JSON object; OVS left it as it is")?;
    let servers = obj
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()));
    let servers = servers
        .as_object_mut()
        .ok_or("mcpServers in ~/.claude.json is not an object; OVS left it as it is")?;
    let env: Map<String, Value> = l
        .env
        .iter()
        .flatten()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    servers.insert(
        "ovs".into(),
        json!({ "type": "stdio", "command": l.command, "args": l.args, "env": env }),
    );
    let mut out = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    out.push('\n');
    Ok(out)
}

/// Runs the CLI: its exit code. Tests pass their own.
pub type Exec<'a> = dyn FnMut(&Path, &[String]) -> io::Result<i32> + 'a;

/// Connects: registers the MCP server (CLI, or the config file without one or when the CLI fails) and installs each
/// skill that is not up to date (an edited one is kept as its `SKILL.md.bak`). Says how it did it.
pub fn connect(s: &ClaudeSetup, cli: Option<&Path>, exec: &mut Exec) -> Result<String, String> {
    let mut how = String::new();
    let mcp = mcp_state(s);
    if mcp != "ok" {
        let mut by_cli = false;
        if let Some(c) = cli {
            if mcp == "stale" {
                let rm: Vec<String> = ["mcp", "remove", "--scope", "user", "ovs"]
                    .iter()
                    .map(|x| x.to_string())
                    .collect();
                let _ = exec(c, &rm);
            }
            by_cli = exec(c, &add_args(&s.launch)).is_ok_and(|code| code == 0);
        }
        if by_cli {
            how.push_str("registered with the claude CLI");
        } else {
            let path = config_path(&s.home);
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(format!("~/.claude.json: {e}")),
            };
            let new = upsert_mcp(&text, &s.launch)?;
            ovs_disk::write_whole(&path, &new).map_err(|e| format!("~/.claude.json: {e}"))?;
            how.push_str("added to Claude Code's user config (~/.claude.json)");
        }
    }
    let installed = install_skills(s)?;
    if let Some((last, rest)) = installed.split_last() {
        if !how.is_empty() {
            how.push_str("; ");
        }
        how.push_str(&if rest.is_empty() {
            format!("installed the {last} skill")
        } else {
            format!("installed the {} and {last} skills", rest.join(", "))
        });
    }
    Ok(how)
}

/// Writes each shipped skill that is not up to date (an edited or old copy kept as its `SKILL.md.bak`): their names.
fn install_skills(s: &ClaudeSetup) -> Result<Vec<String>, String> {
    let mut installed = Vec::new();
    for (name, text) in &s.skills {
        if skill_state(&s.home, name, text) == "ok" {
            continue;
        }
        let p = skill_path(&s.home, name);
        if p.is_file() {
            let _ = std::fs::copy(&p, p.with_file_name("SKILL.md.bak"));
        }
        ovs_disk::write_whole(&p, text).map_err(|e| e.to_string())?;
        installed.push(name.clone());
    }
    Ok(installed)
}

/// At start: on a PC where Claude Code was connected before (OVS's MCP entry or any of its skills is there), brings
/// every skill up to date, so an agent never reads an older OVS's skill (one that knew nothing of sound models made
/// agents tell users OVS cannot make music or sound effects). Claude Code's config is left alone; a PC never
/// connected gets nothing. The names it wrote; a failure writes what it can and is only logged.
pub fn refresh_skills(s: &ClaudeSetup) -> Vec<String> {
    let connected = mcp_state(s) != "missing"
        || s.skills
            .iter()
            .any(|(name, _)| skill_path(&s.home, name).is_file());
    if !connected {
        return Vec::new();
    }
    match install_skills(s) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ovs core: could not bring the Claude Code skills up to date: {e}");
            Vec::new()
        }
    }
}

/// Where Codex reads OVS's guide: `~/.codex/ovs-AGENTS.md` (`ovs connect codex` writes it; the user's AGENTS.md
/// references it).
pub fn codex_guide_path(home: &Path) -> PathBuf {
    home.join(".codex").join("ovs-AGENTS.md")
}

/// At start: on a PC where Codex was connected (its `ovs-AGENTS.md` is there), brings that guide up to date with
/// `guide` (the shipped `playbooks/AGENTS.md`), an older or edited copy kept as `ovs-AGENTS.md.bak`, so Codex never
/// works from an older OVS's guide. Codex's config is left alone; a PC never connected gets nothing. Whether it wrote;
/// a failure is only logged.
pub fn refresh_codex_guide(home: &Path, guide: &str) -> bool {
    let p = codex_guide_path(home);
    let Ok(old) = std::fs::read_to_string(&p) else {
        return false;
    };
    if old.replace("\r\n", "\n") == guide.replace("\r\n", "\n") {
        return false;
    }
    let _ = std::fs::copy(&p, p.with_file_name("ovs-AGENTS.md.bak"));
    match ovs_disk::write_whole(&p, guide) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("ovs core: could not bring Codex's ovs-AGENTS.md up to date: {e}");
            false
        }
    }
}

/// [`refresh_skills`] and [`refresh_codex_guide`] for this OVS (its home, binary and playbooks): what it wrote.
pub fn refresh_this_pc() -> Vec<String> {
    let given = agents_home_from_env();
    let mut done = match this_setup(given.as_deref()) {
        Ok(s) => refresh_skills(&s),
        Err(_) => Vec::new(),
    };
    if let Some(home) = given.or_else(std::env::home_dir)
        && let Ok(guide) = read_playbook(&this_playbooks(), Path::new("AGENTS.md"))
        && refresh_codex_guide(&home, &guide)
    {
        done.push("ovs-AGENTS.md".into());
    }
    done
}

/// The `claude` CLI: on PATH, else where its installers put it.
pub fn find_cli(home: &Path) -> Option<PathBuf> {
    if let Ok(p) = crate::process::resolve_program(std::ffi::OsStr::new("claude"), None, None) {
        return Some(p);
    }
    let mut cands = vec![
        home.join(".local").join("bin").join(if cfg!(windows) {
            "claude.exe"
        } else {
            "claude"
        }),
        home.join(".claude").join("local").join(if cfg!(windows) {
            "claude.exe"
        } else {
            "claude"
        }),
    ];
    if let Some(appdata) = std::env::var_os("APPDATA") {
        cands.push(PathBuf::from(appdata).join("npm").join("claude.cmd"));
    }
    cands.into_iter().find(|p| p.is_file())
}

/// Runs the CLI quietly (no window); its exit code.
fn real_exec(cli: &Path, args: &[String]) -> io::Result<i32> {
    let mut cmd = std::process::Command::new(cli);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    Ok(cmd.status()?.code().unwrap_or(1))
}

/// Env `OVS_AGENT_HOME`: another folder in place of the user's home for what OVS writes into the agents' settings
/// (`.claude.json`, `.claude`, `.codex`), so a check of OVS never touches the user's own. `None`: the user's home.
pub fn agents_home_from_env() -> Option<PathBuf> {
    std::env::var_os("OVS_AGENT_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// This OVS's playbooks folder: shipped next to the binary, else the repository's.
fn this_playbooks() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    crate::resolve_resource(
        None,
        exe_dir.as_deref(),
        "playbooks",
        "playbooks",
        |p| p.is_dir(),
        ovs_media::platform::workspace_root_from,
    )
}

/// The home whose agent settings OVS reads and writes: `given` (a check's own), else the user's.
fn home_of(given: Option<&Path>) -> Result<PathBuf, ApiError> {
    given
        .map(Path::to_path_buf)
        .or_else(std::env::home_dir)
        .ok_or_else(|| ApiError::internal("cannot find the home directory"))
}

/// This OVS's setup: the home, `ovs mcp` with this binary, and the shipped skills.
fn this_setup(given: Option<&Path>) -> Result<ClaudeSetup, ApiError> {
    let home = home_of(given)?;
    let launch = crate::mcp_launch_command().map_err(|e| ApiError::internal(e.to_string()))?;
    let skills = read_skills(&this_playbooks()).map_err(ApiError::internal)?;
    Ok(ClaudeSetup {
        home,
        launch,
        skills,
    })
}

fn this_codex(given: Option<&Path>) -> Result<crate::codex_connect::CodexSetup, ApiError> {
    Ok(crate::codex_connect::CodexSetup {
        home: home_of(given)?,
        launch: crate::mcp_launch_command().map_err(|e| ApiError::internal(e.to_string()))?,
        guide: read_playbook(&this_playbooks(), Path::new("AGENTS.md"))
            .map_err(ApiError::internal)?,
    })
}

/// The CLI writes to the user's own settings, so with another home it is not used.
fn cli_of(given: Option<&Path>, home: &Path) -> Option<PathBuf> {
    match given {
        Some(_) => None,
        None => find_cli(home),
    }
}

/// - `GET`/`POST /api/connect/claude`, `GET`/`POST /api/connect/codex`: [`ConnectState`], and connecting.
/// - `GET /api/connect/other`: `{command, args}`, what any other app's settings need to start OVS's tools.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/connect/claude", get(get_state).post(post_connect))
        .route("/api/connect/codex", get(get_codex).post(post_codex))
        .route("/api/connect/other", get(get_other))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}

async fn get_state(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let given = app.agents_home.clone();
    let st = blocking(move || {
        let s = this_setup(given.as_deref())?;
        let cli = cli_of(given.as_deref(), &s.home);
        Ok(state(&s, cli.as_deref()))
    })
    .await?;
    Ok(Json(json!(st)))
}

async fn get_codex(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let given = app.agents_home.clone();
    let st = blocking(move || Ok(crate::codex_connect::state(&this_codex(given.as_deref())?)));
    Ok(Json(json!(st.await?)))
}

async fn get_other() -> ApiResult<Json<Value>> {
    let l = crate::mcp_launch_command().map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!(l)))
}

/// Only the user connects: an agent may not register itself.
fn only_the_user(b: &Value) -> ApiResult<()> {
    let actor = Fields::of(b)?.opt_actor("actor")?;
    if actor.is_some_and(|a| a.kind == ovs_project::ActorKind::Agent) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Forbidden",
            "Only the user connects an app to OVS (in the agent window).",
        ));
    }
    Ok(())
}

async fn post_codex(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    only_the_user(&b)?;
    let given = app.agents_home.clone();
    let (wrote, st) = blocking(move || {
        let s = this_codex(given.as_deref())?;
        let wrote = crate::codex_connect::connect(&s).map_err(ApiError::invalid)?;
        Ok((wrote, crate::codex_connect::state(&s)))
    })
    .await?;
    let how: Vec<String> = wrote.iter().map(|p| p.display().to_string()).collect();
    Ok(Json(json!({ "how": how.join("; "), "state": st })))
}

/// `{actor?}` → `{how, state}`.
async fn post_connect(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    only_the_user(&b)?;
    let given = app.agents_home.clone();
    let (how, st) = blocking(move || {
        let s = this_setup(given.as_deref())?;
        let cli = cli_of(given.as_deref(), &s.home);
        let how = connect(&s, cli.as_deref(), &mut real_exec).map_err(ApiError::invalid)?;
        Ok((how, state(&s, cli.as_deref())))
    })
    .await?;
    Ok(Json(json!({ "how": how, "state": st })))
}
