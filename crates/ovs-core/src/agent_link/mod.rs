//! OVS's own link to the agent programs a person has installed: Claude Code over its streaming JSON input and output,
//! Codex over `codex app-server`, Google's Antigravity over `agy acp`, and any other agent that speaks the Agent Client
//! Protocol over a start command the person typed. Written from the makers' documents and from what the programs send.
//!
//! A [`Link`] is one program's language and nothing else: it turns a message from the program into [`Event`]s and
//! messages to send back. It starts no process and waits for nothing, so each is tested message by message.
//! [`session`] runs a link for the chat; [`program`] finds and checks the makers' programs; [`lines`] reads what they
//! print; [`status`] tells the window what is there.
//!
//! What a program sends is untrusted input: every field is optional, a message no link knows is skipped (a *request* no
//! link knows is refused, so the program does not wait), and a permission question ends in a yes only through
//! [`Link::answer`] with one of the options that allow.
pub mod acp;
pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod lines;
pub mod program;
pub mod session;
pub mod status;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::chat::{AuthMethodInfo, PermOption};

pub const ALLOW_ONCE: &str = "allow_once";
pub const ALLOW_ALWAYS: &str = "allow_always";
pub const REJECT_ONCE: &str = "reject_once";

/// What a session is started with.
#[derive(Debug, Clone)]
pub struct Open {
    /// The folder the agent works in.
    pub dir: PathBuf,
    /// The agent's own id of the conversation to go on with.
    pub resume: Option<String>,
    /// What the agent is told about OVS, added to its own instructions.
    pub guide: String,
    /// The model the person chose in OVS ([`ModelChoice::id`]). `None`: the recommended one, [`ModelChoice::recommended`].
    pub model: Option<String>,
    /// How much it is to think, one of [`ModelChoice::efforts`]. `None`: [`EFFORT`].
    pub effort: Option<String>,
    /// OVS's tools.
    pub tools: ToolServer,
}

/// A model an agent program offers to this person.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ModelChoice {
    /// What the program is given.
    pub id: String,
    /// What the person reads.
    pub name: String,
    /// The model's full name, by which the program reports it; Claude Code's ids are short ones (`opus`).
    pub model: String,
    /// How much it can be told to think, by the program's own words (`low` … `max`). Empty: that is not to be chosen.
    pub efforts: Vec<String>,
    /// How much it thinks without a choice: [`EFFORT`], or as its maker has it where it does not know that.
    pub effort: Option<String>,
    /// The one that answers without a choice: the best the account can use (the user's rule: OVS is there for the best
    /// result). Not the one of the person's own settings for the program: that was picked for other work, and would stay
    /// after the account got a better one.
    pub recommended: bool,
    /// The program lists it apart, after the current ones.
    pub older: bool,
}

/// How much an agent is to think when the person chose nothing.
pub const EFFORT: &str = "high";

/// `ovs mcp`: the program that gives an agent OVS's tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolServer {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// A step the agent takes: new, or a change to one with the same `id` (`None`: as it was).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolStep {
    pub id: String,
    pub title: Option<String>,
    /// The tool's own name (`Agent`: a subagent, whose steps name it as their `parent`).
    pub name: Option<String>,
    pub kind: Option<String>,
    /// `pending`, `in_progress`, `completed` or `failed`.
    pub status: Option<String>,
    pub parent: Option<String>,
}

/// A permission question. Its options have the kinds [`ALLOW_ONCE`], [`ALLOW_ALWAYS`] and [`REJECT_ONCE`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub id: u64,
    pub title: String,
    pub options: Vec<PermOption>,
    /// It is about one of OVS's own tools, which the person can let run without a question.
    pub ovs_tool: bool,
    /// All it wants is to read this file, or to look through this folder, and it asks only because that lies outside the
    /// folder it works in. In the open project that needs no question ([`in_project`]).
    pub reads: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The agent takes messages.
    Ready,
    /// The agent's id of this conversation.
    Session(String),
    /// The model that answers, by the name the program's list has for it.
    Model(String),
    /// The conversation to go on with is gone: a new one starts.
    NoMemory,
    /// This process cannot go on; a new one is to be started.
    Restart,
    /// The agent needs the person to sign in: before it is ready, or in the middle of a turn.
    SignedOut,
    SignInFailed(String),
    /// A page the person has to open to sign in.
    OpenPage(String),
    /// A code to enter on a page, on this device or another.
    Code {
        page: String,
        code: String,
    },
    Text(String),
    Thought(String),
    Tool(ToolStep),
    Ask(Ask),
    /// The program no longer waits for the answer.
    AskGone(u64),
    TurnEnded {
        stopped: bool,
    },
    /// The turn, or the start, failed: what the person is told.
    Failed(String),
}

/// What comes of one message: messages to send (in order) and events.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    pub send: Vec<Value>,
    pub events: Vec<Event>,
}

impl Step {
    pub fn event(e: Event) -> Step {
        Step {
            send: Vec::new(),
            events: vec![e],
        }
    }
    pub fn send(v: Value) -> Step {
        Step {
            send: vec![v],
            events: Vec::new(),
        }
    }
}

/// How a chosen sign-in goes on.
#[derive(Debug, PartialEq)]
pub enum SignIn {
    /// The agent's own sign-in command, run to its end by the core.
    Run {
        /// `None`: the agent's program itself.
        program: Option<OsString>,
        args: Vec<OsString>,
    },
    /// Over the running link; events tell how it went.
    Asked(Vec<Value>),
    /// It cannot start; what the person is told.
    No(String),
}

/// After a sign-in command ended well.
#[derive(Debug, PartialEq)]
pub enum SignedIn {
    /// The program reads the sign-in only when it starts.
    Restart,
    Go(Step),
}

/// One agent program's language. Every method returns what to send; [`Link::receive`] also what happened.
pub trait Link: Send {
    /// The first messages.
    fn open(&mut self) -> Vec<Value>;
    fn receive(&mut self, message: &Value) -> Step;
    /// The program closed its output. Events that explain it, if the link can.
    fn closed(&mut self) -> Vec<Event> {
        Vec::new()
    }
    fn prompt(&mut self, text: &str) -> Vec<Value>;
    /// Stops the running turn. Its end still comes as [`Event::TurnEnded`].
    fn stop(&mut self) -> Vec<Value>;
    /// Answers a question with the id of one of its options. `None`, an unknown option and an unknown question are a no.
    fn answer(&mut self, ask: u64, option: Option<&str>) -> Vec<Value>;
    fn sign_in_methods(&self) -> Vec<AuthMethodInfo>;
    fn sign_in(&mut self, method: &str) -> SignIn;
    fn signed_in(&mut self) -> SignedIn;
}

/// OVS's tool a name in the form `mcp__ovs__<tool>` stands for. Only the names OVS really has: `mcp__ovs__x__y` can also
/// be the tool `y` of somebody else's server called `ovs__x`.
pub fn ovs_tool(name: &str) -> Option<&str> {
    let tool = name.strip_prefix("mcp__ovs__")?;
    is_ovs_tool_name(tool).then_some(tool)
}

/// Whether OVS has a tool with this name.
pub fn is_ovs_tool_name(tool: &str) -> bool {
    static NAMES: std::sync::LazyLock<std::collections::HashSet<String>> =
        std::sync::LazyLock::new(|| {
            ovs_tools::tool_list()
                .into_iter()
                .map(|t| t.name.to_string())
                .collect()
        });
    NAMES.contains(tool)
}

/// What the person is asked to allow: the step's title, or for an OVS chain, its steps (one line each, with the step's
/// main argument), so one yes covers exactly those.
pub fn ask_title(title: &str, ovs_tool: Option<&str>, input: &Value) -> String {
    let Some(steps) = input["steps"]
        .as_array()
        .filter(|_| ovs_tool == Some("run_chain"))
    else {
        return title.to_string();
    };
    let mut lines = vec![format!(
        "Run {} steps: {}",
        steps.len(),
        input["label"].as_str().unwrap_or("")
    )];
    for (i, st) in steps.iter().enumerate() {
        let tool = st["tool"].as_str().unwrap_or("?");
        let a = &st["args"];
        let main = ["item", "query", "model", "outFile"]
            .iter()
            .find_map(|k| a[*k].as_str())
            .or_else(|| a["paths"][0].as_str());
        lines.push(match main {
            Some(m) => format!("{}. {tool} {m}", i + 1),
            None => format!("{}. {tool}", i + 1),
        });
    }
    lines.join("\n")
}

/// The three answers OVS offers when an agent leaves the choice to it.
pub fn options(always: bool) -> Vec<PermOption> {
    let o = |id: &str, name: &str| PermOption {
        id: id.into(),
        name: name.into(),
        kind: id.into(),
    };
    let mut v = vec![o(ALLOW_ONCE, "Allow")];
    if always {
        v.push(o(ALLOW_ALWAYS, "Always allow in this conversation"));
    }
    v.push(o(REJECT_ONCE, "Don't allow"));
    v
}

/// Whether a text can be a model's id: what the person chose goes to a program as an argument.
pub fn is_model_id(id: &str) -> bool {
    (1..=200).contains(&id.len())
        && !id.starts_with('-')
        && !id.contains(|c: char| c.is_whitespace() || c.is_control())
}

/// Whether a text can be one of a program's words for how much to think: it goes to it as an argument.
pub fn is_effort(word: &str) -> bool {
    (1..=30).contains(&word.len())
        && word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Those words in a program's answer.
fn efforts<'a>(said: impl Iterator<Item = &'a serde_json::Value>) -> Vec<String> {
    said.filter_map(|e| e.as_str())
        .filter(|e| is_effort(e))
        .map(str::to_string)
        .collect()
}

/// Whether a path the agent wants to read lies in the project, links and `..` followed. What is not there is not in it.
/// A path on another drive or computer is not even looked at: that alone would sign Windows in there.
pub fn in_project(path: &Path, project: &Path) -> bool {
    path.is_absolute()
        && path.components().next() == project.components().next()
        && match (path.canonicalize(), project.canonicalize()) {
            (Ok(p), Ok(root)) => p.starts_with(root),
            _ => false,
        }
}

/// One line of at most `max` characters, for a title.
pub fn one_line(s: &str, max: usize) -> String {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let cut: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}
