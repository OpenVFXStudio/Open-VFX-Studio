//! How the core starts the in-app agent: the ACP adapter for Claude or Codex (a Node package installed in
//! `<OVS home>/agents` on first use, never shipped with the app: the Claude one is built on the Claude Agent SDK,
//! which is under Anthropic's own terms), or the user's custom ACP agent command. The agent's API key, when the user
//! stored one, comes from the keychain into the agent's environment only.
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use axum::http::StatusCode;

use crate::agents::split_command;
use crate::errors::{ApiError, ApiResult};
use crate::secrets::Secrets;
use crate::settings::{AgentChoice, ClaudeAuth, Settings};

pub const CLAUDE_ADAPTER: &str = "@agentclientprotocol/claude-agent-acp";
pub const CODEX_ADAPTER: &str = "@agentclientprotocol/codex-acp";

/// What starts the agent: program, args, extra env, and the name the studio shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpLaunch {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub label: String,
}

/// Where the agent Node and the installed adapters are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcpRuntime {
    /// The Node that runs adapters (`None`: `node` on PATH). The installer sets it to the Node it found or fetched.
    pub node: Option<PathBuf>,
    /// The folder whose `node_modules` holds the adapters.
    pub agents_dir: PathBuf,
}

impl AcpRuntime {
    /// `node` from `OVS_NODE`, `agents_dir` from `OVS_ACP_AGENTS`, else `<home>/agents`. Empty values count as unset.
    pub fn resolve(home: &Path, node: Option<OsString>, agents: Option<OsString>) -> AcpRuntime {
        let set = |v: Option<OsString>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
        AcpRuntime {
            node: set(node),
            agents_dir: set(agents).unwrap_or_else(|| home.join("agents")),
        }
    }

    /// [`resolve`](Self::resolve) with the process environment.
    pub fn from_env(home: &Path) -> AcpRuntime {
        Self::resolve(
            home,
            std::env::var_os("OVS_NODE"),
            std::env::var_os("OVS_ACP_AGENTS"),
        )
    }
}

/// `<agents>/node_modules/<package>/dist/index.js`.
pub fn adapter_entry(agents_dir: &Path, package: &str) -> PathBuf {
    let mut p = agents_dir.join("node_modules");
    for part in package.split('/') {
        p = p.join(part);
    }
    p.join("dist").join("index.js")
}

/// The adapter package for a built-in agent choice (`None` for custom and external).
pub fn adapter_package(agent: AgentChoice) -> Option<&'static str> {
    match agent {
        AgentChoice::Claude => Some(CLAUDE_ADAPTER),
        AgentChoice::Codex => Some(CODEX_ADAPTER),
        AgentChoice::Custom | AgentChoice::External => None,
    }
}

fn adapter_launch(
    rt: &AcpRuntime,
    package: &str,
    label: &str,
    keys: Vec<(&str, Option<String>)>,
) -> ApiResult<AcpLaunch> {
    let entry = adapter_entry(&rt.agents_dir, package);
    if !entry.is_file() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "AgentNotInstalled",
            format!(
                "{label} is not installed yet ({} is missing).",
                entry.display()
            ),
        ));
    }
    let mut env = Vec::new();
    for (var, value) in keys {
        if let Some(v) = value {
            env.push((var.into(), v.into()));
        }
    }
    Ok(AcpLaunch {
        program: rt
            .node
            .clone()
            .map_or_else(|| OsString::from("node"), PathBuf::into_os_string),
        args: vec![entry.into_os_string()],
        env,
        label: label.to_string(),
    })
}

/// The launch for the configured agent. `external` has none (400): its agent is the user's own connected session.
pub fn acp_launch(
    settings: &Settings,
    rt: &AcpRuntime,
    secrets: &dyn Secrets,
) -> ApiResult<AcpLaunch> {
    match settings.agent {
        AgentChoice::Claude => adapter_launch(
            rt,
            CLAUDE_ADAPTER,
            "Claude Code",
            // On the Claude plan a stored key stays unused: passing it would move the billing to the API.
            match settings.claude_auth {
                ClaudeAuth::ApiKey => vec![("ANTHROPIC_API_KEY", secrets.get("anthropic"))],
                ClaudeAuth::Plan => Vec::new(),
            },
        ),
        AgentChoice::Codex => {
            let key = secrets.get("openai");
            adapter_launch(
                rt,
                CODEX_ADAPTER,
                "Codex",
                vec![("OPENAI_API_KEY", key.clone()), ("CODEX_API_KEY", key)],
            )
        }
        AgentChoice::Custom => {
            let parts = split_command(settings.custom_command.as_deref().unwrap_or(""));
            let Some((program, args)) = parts.split_first() else {
                return Err(ApiError::invalid(
                    "agent is \"custom\" but no custom command is set",
                ));
            };
            let label = Path::new(program)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| program.clone());
            Ok(AcpLaunch {
                program: program.into(),
                args: args.iter().map(OsString::from).collect(),
                env: Vec::new(),
                label,
            })
        }
        AgentChoice::External => Err(ApiError::invalid(
            "the agent is external (your own connected session); there is nothing to start",
        )),
    }
}
