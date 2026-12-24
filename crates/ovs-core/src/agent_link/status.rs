//! `GET /api/chat/programs`: the Claude Code and Codex on this computer, whether they are signed in and who pays, for the
//! window to show before the first message.
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use super::lines::JsonLines;
use super::program::{Maker, Problem, Program, Reason, Source};
use super::{ModelChoice, claude, codex};
use crate::chat::ChatDeps;
use crate::process::{Ended, SpawnSpec, Spawner, Stream, run_to_end, spawn_with};
use crate::settings::{ClaudeAuth, Settings};

/// How long a program may take to say whether it is signed in.
const WAIT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SignInState {
    SignedIn,
    SignedOut,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramState {
    /// `ready`, `missing`, `refused` or `tooOld`.
    pub state: &'static str,
    pub reason: Option<Reason>,
    pub version: Option<String>,
    pub source: Option<Source>,
    pub sign_in: SignInState,
    /// `plan`, `key` or `other` (a cloud provider the person set up).
    pub pays: Option<&'static str>,
    pub install_url: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProgramStates {
    pub claude: ProgramState,
    pub codex: ProgramState,
}

pub async fn programs(deps: &ChatDeps, settings: &Settings) -> ProgramStates {
    let (claude, codex) = tokio::join!(
        state(deps, Maker::Claude, settings),
        state(deps, Maker::Codex, settings)
    );
    ProgramStates { claude, codex }
}

async fn state(deps: &ChatDeps, maker: Maker, settings: &Settings) -> ProgramState {
    let programs = deps.programs.clone();
    let found = tokio::task::spawn_blocking(move || programs.find(maker))
        .await
        .unwrap_or(Err(Problem::Missing));
    let mut s = ProgramState {
        state: "ready",
        reason: None,
        version: None,
        source: None,
        sign_in: SignInState::Unknown,
        pays: None,
        install_url: maker.install_url(),
    };
    let program = match found {
        Ok(p) => p,
        Err(p) => {
            (s.state, s.reason, s.version) = match p {
                Problem::Missing => ("missing", None, None),
                Problem::Refused { reason, .. } => ("refused", Some(reason), None),
                Problem::TooOld { version } => ("tooOld", None, Some(version)),
            };
            return s;
        }
    };
    s.version = Some(program.version.clone());
    s.source = Some(program.source);
    let secrets = deps.secrets.clone();
    let provider = match maker {
        Maker::Claude => "anthropic",
        Maker::Codex => "openai",
    };
    let stored = tokio::task::spawn_blocking(move || secrets.get(provider).is_some())
        .await
        .unwrap_or(false);
    // The key OVS would pass decides; the program's own sign-in does not count then.
    let by_key = match maker {
        Maker::Claude => settings.claude_auth == ClaudeAuth::ApiKey,
        Maker::Codex => stored,
    };
    if by_key {
        s.sign_in = match stored {
            true => SignInState::SignedIn,
            false => SignInState::SignedOut,
        };
        s.pays = Some("key");
        return s;
    }
    (s.sign_in, s.pays) = own_sign_in(&deps.spawner, maker, program, &deps.home).await;
    s
}

/// The models a program offers this person, asked of the program itself: it is started for the one question and ended.
/// Empty when it is not there or does not say in [`WAIT`].
pub async fn models(deps: &ChatDeps, settings: &Settings, maker: Maker) -> Vec<ModelChoice> {
    tokio::time::timeout(WAIT, ask_models(deps, settings, maker))
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

async fn ask_models(
    deps: &ChatDeps,
    settings: &Settings,
    maker: Maker,
) -> Option<Vec<ModelChoice>> {
    let (programs, secrets) = (deps.programs.clone(), deps.secrets.clone());
    let by_key = maker == Maker::Claude && settings.claude_auth == ClaudeAuth::ApiKey;
    let (program, key) = tokio::task::spawn_blocking(move || {
        let key = by_key.then(|| secrets.get("anthropic")).flatten();
        (programs.find(maker).ok(), key)
    })
    .await
    .ok()?;
    let program = program?;
    let (args, (set, lose)) = match maker {
        Maker::Claude => (claude::asking_args(), claude::env(key.as_deref())),
        Maker::Codex => (codex::args(&deps.home), codex::env(None)),
    };
    let mut spec = SpawnSpec::new(program.path.clone())
        .args(args)
        .cwd(&deps.home)
        .stdin_piped();
    spec.env = set;
    spec.env_remove = lose;
    let started = spawn_with(deps.spawner.clone(), spec).await;
    drop(program);
    // Ended with this function, also when the time is up: a child that is dropped is killed.
    let mut sp = started.ok()?;
    let (mut to, from) = (sp.stdin.take()?, sp.stdout.take()?);
    let first = match maker {
        Maker::Claude => json!({ "type": "control_request", "request_id": "ovs-1",
            "request": { "subtype": "initialize" } }),
        Maker::Codex => codex::initialize(1),
    };
    to.write_all(format!("{first}\n").as_bytes()).await.ok()?;
    to.flush().await.ok()?;
    let mut lines = JsonLines::new(from);
    let mut found = None;
    while let Some(m) = lines.next().await {
        match maker {
            Maker::Claude if m["response"]["request_id"] == "ovs-1" => {
                found = Some(claude::models(&m["response"]["response"]));
                break;
            }
            Maker::Codex if m["id"] == 1 => {
                let next = [
                    json!({ "method": "initialized" }),
                    codex::list_models(2, false),
                ];
                for n in next {
                    to.write_all(format!("{n}\n").as_bytes()).await.ok()?;
                }
                to.flush().await.ok()?;
            }
            Maker::Codex if m["id"] == 2 => {
                found = Some(codex::models(&m["result"]));
                break;
            }
            _ => {}
        }
    }
    let _ = sp.child.kill_tree().await;
    found
}

/// What the program says about its own sign-in. OVS only asks it; it never looks at where the sign-in is kept.
async fn own_sign_in(
    spawner: &Arc<dyn Spawner>,
    maker: Maker,
    program: Program,
    home: &Path,
) -> (SignInState, Option<&'static str>) {
    let (args, (set, lose)): (&[&str], _) = match maker {
        Maker::Claude => (&["auth", "status"], claude::env(None)),
        Maker::Codex => (&["login", "status"], codex::env(None)),
    };
    let mut spec = SpawnSpec::new(program.path.clone())
        .args(args.iter().copied())
        .cwd(home);
    spec.env = set;
    spec.env_remove = lose;
    let started = spawn_with(spawner.clone(), spec).await;
    drop(program);
    let Ok(sp) = started else {
        return (SignInState::Unknown, None);
    };
    let kill = CancellationToken::new();
    let timer = kill.clone();
    let alarm = tokio::spawn(async move {
        tokio::time::sleep(WAIT).await;
        timer.cancel();
    });
    let (mut out, mut err) = (String::new(), String::new());
    let ended = run_to_end(sp, &kill, |kind, line| {
        let to = match kind {
            Stream::Stdout => &mut out,
            Stream::Stderr => &mut err,
        };
        if to.len() < 64 * 1024 {
            to.push_str(&line);
            to.push('\n');
        }
    })
    .await;
    alarm.abort();
    let Ok(Ended::Exited(code)) = ended else {
        return (SignInState::Unknown, None);
    };
    match maker {
        Maker::Claude => claude_sign_in(&out),
        Maker::Codex => codex_sign_in(code == Some(0), &format!("{out}{err}")),
    }
}

/// `claude auth status` prints `{"loggedIn": …, "authMethod": …}`.
pub fn claude_sign_in(out: &str) -> (SignInState, Option<&'static str>) {
    let Ok(v) = serde_json::from_str::<Value>(out) else {
        return (SignInState::Unknown, None);
    };
    match v["loggedIn"].as_bool() {
        Some(true) => {}
        Some(false) => return (SignInState::SignedOut, None),
        None => return (SignInState::Unknown, None),
    }
    let pays = match v["authMethod"].as_str() {
        Some("claude.ai" | "oauth_token") => Some("plan"),
        Some("api_key" | "api_key_helper") => Some("key"),
        Some("third_party") => Some("other"),
        _ => None,
    };
    (SignInState::SignedIn, pays)
}

/// `codex login status`: success and `Logged in using ChatGPT` (or `an API key`), else `Not logged in`.
pub fn codex_sign_in(ok: bool, said: &str) -> (SignInState, Option<&'static str>) {
    // All of it: a warning may come first.
    let said = said.to_lowercase();
    if said.contains("not logged in") {
        return (SignInState::SignedOut, None);
    }
    if !ok || !said.contains("logged in") {
        return (SignInState::Unknown, None);
    }
    let pays = if said.contains("chatgpt") {
        Some("plan")
    } else if said.contains("api key") {
        Some("key")
    } else {
        None
    };
    (SignInState::SignedIn, pays)
}
