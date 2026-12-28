//! Claude Code, over `claude -p` with streaming JSON in and out (code.claude.com/docs: "Run Claude Code
//! programmatically", "CLI reference", and the message types of the Agent SDK reference).
//!
//! Permission questions come as `can_use_tool` control requests, asked for with `--permission-prompt-tool stdio`, the way
//! Anthropic's own SDK asks for them. A version without it would ask nobody, and then Claude Code itself says no.
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use super::{
    ALLOW_ALWAYS, ALLOW_ONCE, Ask, Event, Link, ModelChoice, Open, SignIn, SignedIn, Step,
    ToolStep, ask_title, one_line, options, ovs_tool,
};
use crate::chat::{AuthKind, AuthMethodInfo};

const PLAN: &str = "claude-ai-login";
const CONSOLE: &str = "console-login";
const KEY: &str = "api-key";

/// A tool that waits for a person at a terminal: without it the agent asks in its answer, which the chat can show.
const NEEDS_TERMINAL: &str = "AskUserQuestion";

/// The arguments Claude Code is started with. `guide`: the file holding what it is told about OVS (too long for an
/// argument on Windows).
///
/// `--setting-sources user`: the person's own settings, plugins and connections count, a project folder's do not. OVS
/// opens projects made by others, and without a terminal Claude Code would run such a folder's hooks and servers unasked.
pub fn args(o: &Open, guide: &Path) -> Vec<OsString> {
    let env: serde_json::Map<String, Value> = o
        .tools
        .env
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    let servers = json!({ "mcpServers": { "ovs": {
        "type": "stdio", "command": o.tools.command, "args": o.tools.args, "env": env,
    } } });
    let mut a: Vec<OsString> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-prompt-tool",
        "stdio",
        "--permission-mode",
        "default",
        "--setting-sources",
        "user",
        "--disallowedTools",
        NEEDS_TERMINAL,
        "--mcp-config",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    a.push(servers.to_string().into());
    a.push("--append-system-prompt-file".into());
    a.push(guide.into());
    if let Some(id) = &o.resume {
        a.push("--resume".into());
        a.push(id.into());
    }
    // Said always: the person's own settings would count otherwise. `default` is the account's; which one is the best shows
    // only in the list it answers with ([`recommended`]). A model that knows no effort takes none.
    a.push("--model".into());
    a.push(o.model.as_deref().unwrap_or("default").into());
    a.push("--effort".into());
    a.push(o.effort.as_deref().unwrap_or(super::EFFORT).into());
    a
}

/// The arguments of a Claude Code that is asked for its models and nothing else: none of the person's settings (their
/// hooks and plugins) and none of their connections start for it.
pub fn asking_args() -> Vec<OsString> {
    [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        r#"{"mcpServers":{}}"#,
    ]
    .iter()
    .map(OsString::from)
    .collect()
}

/// The best model of the account: Opus, which Claude Code itself calls `best`. Fable is not taken by itself: it has a limit
/// of its own, past which it is billed beside the plan (code.claude.com/docs, "Model configuration"). An Opus the plan does
/// not hold is not taken either, but the account's default.
fn recommended(answer: &Value) -> Option<&str> {
    let of = |id: &str| {
        answer["models"]
            .as_array()?
            .iter()
            .find(|m| m["value"] == id)
    };
    let paid = |m: &Value| {
        let says = m["description"].as_str().unwrap_or("");
        says.to_lowercase().contains("usage credits")
    };
    let best = of("opus").filter(|m| !paid(m)).or_else(|| of("default"))?;
    best["resolvedModel"].as_str()
}

/// The models in the answer to `initialize`. `default` is left out: it is what Claude Code takes without a choice.
pub fn models(answer: &Value) -> Vec<ModelChoice> {
    let list = || answer["models"].as_array().into_iter().flatten();
    let best = recommended(answer);
    let mut found = false;
    list()
        .filter_map(|m| {
            let id = m["value"].as_str().filter(|v| super::is_model_id(v))?;
            let short = m["displayName"].as_str().unwrap_or(id);
            // "Opus", described as "Opus 5.6 · For complex work": the version tells the person more.
            let long = m["description"]
                .as_str()
                .and_then(|d| d.split(" · ").next());
            let name = long.filter(|l| l.starts_with(short)).unwrap_or(short);
            let model = m["resolvedModel"].as_str().unwrap_or(id);
            let efforts =
                super::efforts(m["supportedEffortLevels"].as_array().into_iter().flatten());
            (id != "default").then(|| ModelChoice {
                id: id.into(),
                name: one_line(name, 60),
                model: model.into(),
                effort: (efforts.iter().any(|e| e == super::EFFORT)).then(|| super::EFFORT.into()),
                efforts,
                recommended: best == Some(model) && !std::mem::replace(&mut found, true),
                older: m["overflow"] == true,
            })
        })
        .collect()
}

/// What the program's environment gets and loses. On the plan no key reaches it, neither OVS's stored one nor one in the
/// person's shell: Claude Code would use it and the API would be billed. With a key, the key is the only one.
pub fn env(key: Option<&str>) -> (Vec<(OsString, OsString)>, Vec<OsString>) {
    let lose = [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        // What a Claude Code session sets for its children: OVS may have been started from one, and this is not its child.
        "CLAUDECODE",
        "CLAUDE_CODE_CHILD_SESSION",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_SSE_PORT",
        "CLAUDE_CODE_MESSAGING_TOKEN",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    let set = key
        .map(|k| vec![("ANTHROPIC_API_KEY".into(), k.into())])
        .unwrap_or_default();
    (set, lose)
}

/// The first answer waits for the tool servers the person has set up: up to 30 s for each still connecting, once OVS adds its
/// own to them. Five seconds are enough for OVS's; a slower one goes on connecting and is there when it is needed. More of
/// them start at the same time than the usual three, so that OVS's does not stand in line behind slow ones.
/// (code.claude.com/docs: "Connection timing". Versions before 2.1.274 do not know the first and wait as before.)
pub const WAITS: [(&str, &str); 2] = [
    ("CLAUDE_CODE_MCP_STARTUP_WAIT_MS", "5000"),
    ("MCP_SERVER_CONNECTION_BATCH_SIZE", "12"),
];

/// Claude Code asks Git about the folder it starts in, and Git runs what the folder's own Git settings name: not in a
/// project somebody else made. Nothing else is lost with it than Git's state and advice on commits, of no use in OVS.
/// (code.claude.com/docs: "Environment variables".)
pub const NO_GIT: (&str, &str) = ("CLAUDE_CODE_DISABLE_GIT_INSTRUCTIONS", "1");

/// The sign-ins offered. With the API key chosen, only the key.
pub fn methods(by_key: bool) -> Vec<AuthMethodInfo> {
    let m = |id: &str, name: &str, kind| AuthMethodInfo {
        id: id.into(),
        name: name.into(),
        description: None,
        kind,
    };
    if by_key {
        let provider = "anthropic".to_string();
        return vec![m(KEY, "API key", AuthKind::ApiKey { provider })];
    }
    vec![
        m(PLAN, "Claude plan", AuthKind::Agent),
        m(CONSOLE, "Anthropic Console", AuthKind::Agent),
    ]
}

struct Question {
    request: String,
    input: Value,
    /// What "always" adds, as Claude Code suggested it, for this session only.
    always: Vec<Value>,
}

#[derive(Default)]
pub struct ClaudeLink {
    by_key: bool,
    resuming: bool,
    /// Nobody chose a model: the best one is to answer.
    recommend: bool,
    ready: bool,
    session: Option<String>,
    /// The model it said it answers with.
    model: Option<String>,
    /// The account's models, for their names.
    models: Vec<ModelChoice>,
    next: u64,
    questions: HashMap<u64, Question>,
    /// The messages whose text came piece by piece: not taken again from the whole message.
    streamed: HashSet<String>,
    /// Text came right before: a new block starts a new paragraph.
    after_text: bool,
    in_turn: bool,
    stopping: bool,
    /// The turn ended for want of a sign-in.
    signed_out: bool,
    /// The error Claude Code answered with.
    error: Option<String>,
}

impl ClaudeLink {
    pub fn new(resuming: bool, by_key: bool) -> ClaudeLink {
        ClaudeLink {
            by_key,
            resuming,
            ..Default::default()
        }
    }

    pub fn recommend(mut self, yes: bool) -> ClaudeLink {
        self.recommend = yes;
        self
    }

    fn control(&mut self, request: Value) -> Value {
        self.next += 1;
        json!({ "type": "control_request", "request_id": format!("ovs-{}", self.next), "request": request })
    }

    fn control_response(&mut self, r: &Value) -> Step {
        // Only the answer to `initialize` matters; what an interrupt did shows in the turn's end.
        if self.ready || r["request_id"] != "ovs-1" {
            return Step::default();
        }
        if r["subtype"] != "success" {
            let why = r["error"].as_str().unwrap_or("it did not start");
            return Step::event(Event::Failed(format!("Claude Code: {why}")));
        }
        self.models = models(&r["response"]);
        let account = &r["response"]["account"];
        let own_api = account["apiProvider"].as_str().unwrap_or("firstParty") == "firstParty";
        let no_key = matches!(account["apiKeySource"].as_str(), None | Some("none"));
        // Signed out shows as a token source of "none"; a signed-in account names no source.
        if own_api && account["tokenSource"] == "none" && no_key {
            return Step::event(Event::SignedOut);
        }
        self.ready = true;
        let mut step = Step::event(Event::Ready);
        let started = r["response"]["models"].as_array().and_then(|all| {
            let d = all.iter().find(|m| m["value"] == "default")?;
            d["resolvedModel"].as_str()
        });
        let best = self.models.iter().find(|m| m.recommended);
        if let Some(to) = best.filter(|b| self.recommend && started != Some(&b.model)) {
            let set = json!({ "subtype": "set_model", "model": to.id });
            step.send.push(self.control(set));
        }
        step
    }

    /// A model by the name its list has for it. "[1m]" after it: the same one with room for more.
    fn name_of(&self, id: &str) -> String {
        let plain = id.split('[').next().unwrap_or(id);
        let known = self.models.iter().find(|m| m.model == id);
        let known = known.or_else(|| self.models.iter().find(|m| m.model == plain));
        known.map_or_else(|| one_line(id, 60), |m| m.name.clone())
    }

    fn question(&mut self, id: &str, r: &Value) -> Step {
        if r["subtype"] != "can_use_tool" {
            // Nothing else is offered to Claude Code; it goes on without.
            return Step::send(json!({ "type": "control_response", "response": {
                "subtype": "error", "request_id": id, "error": "not supported by Open VFX Studio",
            } }));
        }
        let name = r["tool_name"].as_str().unwrap_or("");
        let input = r["input"].clone();
        let always: Vec<Value> = r["permission_suggestions"]
            .as_array()
            .filter(|_| r["suppress_always_allow_rule"] != true)
            .into_iter()
            .flatten()
            .filter(|s| s["type"] == "addRules" && s["behavior"] == "allow")
            .map(|s| {
                let mut s = s.clone();
                s["destination"] = json!("session");
                s
            })
            .collect();
        let tool = ovs_tool(name);
        self.next += 1;
        let ask = Ask {
            id: self.next,
            title: ask_title(&whole(name, &input), tool, &input),
            options: options(!always.is_empty()),
            ovs_tool: tool.is_some(),
            reads: only_reads(r).map(PathBuf::from),
        };
        self.after_text = false;
        let request = id.to_string();
        self.questions.insert(
            self.next,
            Question {
                request,
                input,
                always,
            },
        );
        Step::event(Event::Ask(ask))
    }

    fn stream(&mut self, m: &Value) -> Step {
        // A subagent's words stay in the subagent.
        if m["parent_tool_use_id"].is_string() {
            return Step::default();
        }
        let e = &m["event"];
        let text = |t: &Value| {
            t.as_str()
                .filter(|t| !t.is_empty())
                .map(|t| Event::Text(t.into()))
        };
        let mut events = Vec::new();
        match e["type"].as_str().unwrap_or("") {
            "message_start" => {
                if let Some(id) = e["message"]["id"].as_str() {
                    self.streamed.insert(id.to_string());
                }
            }
            "content_block_start" => {
                let b = &e["content_block"];
                match b["type"].as_str().unwrap_or("") {
                    "text" => {
                        if std::mem::replace(&mut self.after_text, true) {
                            events.push(Event::Text("\n\n".into()));
                        }
                        events.extend(text(&b["text"]));
                    }
                    // Its input is still being written, which can take a while for a scene: the step shows already.
                    "tool_use" => {
                        self.after_text = false;
                        if let Some(id) = b["id"].as_str() {
                            let name = b["name"].as_str().unwrap_or("Tool");
                            let (title, kind) = describe(name, &Value::Null);
                            events.push(Event::Tool(ToolStep {
                                id: id.into(),
                                title: Some(title),
                                name: Some(name.into()),
                                kind: Some(kind.into()),
                                status: Some("pending".into()),
                                parent: None,
                            }));
                        }
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let d = &e["delta"];
                match d["type"].as_str().unwrap_or("") {
                    "text_delta" => events.extend(text(&d["text"])),
                    "thinking_delta" => events.extend(
                        d["thinking"]
                            .as_str()
                            .filter(|t| !t.is_empty())
                            .map(|t| Event::Thought(t.into())),
                    ),
                    _ => {}
                }
            }
            _ => {}
        }
        Step {
            send: Vec::new(),
            events,
        }
    }

    fn assistant(&mut self, m: &Value) -> Step {
        let parent = m["parent_tool_use_id"].as_str();
        let content = &m["message"]["content"];
        if let Some(why) = m["error"].as_str().filter(|_| parent.is_none()) {
            self.signed_out |= matches!(why, "authentication_failed" | "oauth_org_not_allowed");
            // Its text is the reason in words; the end of the turn says it once.
            self.error = text_of(content);
            return Step::default();
        }
        let whole = m["message"]["id"]
            .as_str()
            .is_none_or(|id| !self.streamed.contains(id));
        let mut events = Vec::new();
        for b in content.as_array().into_iter().flatten() {
            match b["type"].as_str().unwrap_or("") {
                "text" if whole && parent.is_none() => {
                    let t = b["text"].as_str().unwrap_or("");
                    if !t.is_empty() {
                        let gap = std::mem::replace(&mut self.after_text, true);
                        events.push(Event::Text(if gap { format!("\n\n{t}") } else { t.into() }));
                    }
                }
                "tool_use" => {
                    let Some(id) = b["id"].as_str() else { continue };
                    let name = b["name"].as_str().unwrap_or("Tool");
                    let (title, kind) = describe(name, &b["input"]);
                    self.after_text &= parent.is_some();
                    events.push(Event::Tool(ToolStep {
                        id: id.into(),
                        title: Some(title),
                        name: Some(name.into()),
                        kind: Some(kind.into()),
                        status: Some("in_progress".into()),
                        parent: parent.map(str::to_string),
                    }));
                }
                _ => {}
            }
        }
        Step {
            send: Vec::new(),
            events,
        }
    }

    fn tool_results(&mut self, m: &Value) -> Step {
        let parent = m["parent_tool_use_id"].as_str();
        let events = m["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "tool_result")
            .filter_map(|b| {
                let failed = b["is_error"] == true;
                Some(Event::Tool(ToolStep {
                    id: b["tool_use_id"].as_str()?.into(),
                    status: Some(if failed { "failed" } else { "completed" }.into()),
                    parent: parent.map(str::to_string),
                    ..Default::default()
                }))
            })
            .collect();
        Step {
            send: Vec::new(),
            events,
        }
    }

    fn result(&mut self, m: &Value) -> Step {
        let errors: Vec<&str> = m["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let said = match errors.is_empty() {
            true => m["result"].as_str().map(str::to_string),
            false => Some(errors.join(" ")),
        };
        if !self.ready {
            // It ends before it began. With a conversation to go on with, that is what it could not do.
            if self.resuming && m["is_error"] == true {
                return Step {
                    send: Vec::new(),
                    events: vec![Event::NoMemory, Event::Restart],
                };
            }
            self.error = said;
            return Step::default();
        }
        // Work Claude Code goes on with by itself (a command it left running has ended) has its own end, not this turn's.
        let ours = matches!(
            m["origin"]["kind"].as_str(),
            None | Some("human" | "unclassified")
        );
        if !self.in_turn || !ours {
            return Step::default();
        }
        self.in_turn = false;
        self.after_text = false;
        self.streamed.clear();
        let error = self.error.take();
        if std::mem::take(&mut self.signed_out) {
            return Step::event(Event::SignedOut);
        }
        if std::mem::take(&mut self.stopping) {
            return Step::event(Event::TurnEnded { stopped: true });
        }
        let failed = m["is_error"] == true || m["subtype"] != "success";
        Step::event(if failed {
            Event::Failed(
                error
                    .or(said)
                    .unwrap_or_else(|| "Claude Code stopped with an error.".into()),
            )
        } else {
            Event::TurnEnded { stopped: false }
        })
    }
}

impl Link for ClaudeLink {
    fn open(&mut self) -> Vec<Value> {
        vec![self.control(json!({ "subtype": "initialize" }))]
    }

    fn receive(&mut self, m: &Value) -> Step {
        match m["type"].as_str().unwrap_or("") {
            "control_response" => self.control_response(&m["response"]),
            "control_request" => match m["request_id"].as_str() {
                Some(id) => self.question(id, &m["request"]),
                None => Step::default(),
            },
            "control_cancel_request" => {
                let gone = self
                    .questions
                    .iter()
                    .find(|(_, q)| m["request_id"] == q.request.as_str())
                    .map(|(k, _)| *k);
                gone.map_or_else(Step::default, |k| {
                    self.questions.remove(&k);
                    Step::event(Event::AskGone(k))
                })
            }
            "stream_event" => self.stream(m),
            "assistant" => self.assistant(m),
            "user" => self.tool_results(m),
            "result" => self.result(m),
            // The conversation's id: said when the first turn starts, and anew when it changes.
            "system" if m["subtype"] == "init" => {
                let mut events = Vec::new();
                let new = |now: &mut Option<String>, said: &Value| {
                    let said = said.as_str().filter(|s| now.as_deref() != Some(*s))?;
                    *now = Some(said.to_string());
                    now.clone()
                };
                events.extend(new(&mut self.session, &m["session_id"]).map(Event::Session));
                let model = new(&mut self.model, &m["model"]);
                events.extend(model.map(|id| Event::Model(self.name_of(&id))));
                Step {
                    send: Vec::new(),
                    events,
                }
            }
            _ => Step::default(),
        }
    }

    fn closed(&mut self) -> Vec<Event> {
        self.error.take().map(Event::Failed).into_iter().collect()
    }

    fn prompt(&mut self, text: &str) -> Vec<Value> {
        self.in_turn = true;
        self.stopping = false;
        self.signed_out = false;
        self.error = None;
        self.after_text = false;
        vec![json!({
            "type": "user",
            "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
            "parent_tool_use_id": null,
            "origin": { "kind": "human" },
        })]
    }

    fn stop(&mut self) -> Vec<Value> {
        if !self.in_turn {
            return Vec::new();
        }
        self.stopping = true;
        vec![self.control(json!({ "subtype": "interrupt" }))]
    }

    fn answer(&mut self, ask: u64, option: Option<&str>) -> Vec<Value> {
        let Some(q) = self.questions.remove(&ask) else {
            return Vec::new();
        };
        // A yes runs the call with the input the person was shown.
        let answer = match option {
            Some(ALLOW_ONCE) if q.input.is_object() => {
                json!({ "behavior": "allow", "updatedInput": q.input })
            }
            Some(ALLOW_ALWAYS) if q.input.is_object() && !q.always.is_empty() => {
                json!({ "behavior": "allow", "updatedInput": q.input, "updatedPermissions": q.always })
            }
            _ => json!({ "behavior": "deny", "message": "The user did not allow this." }),
        };
        vec![json!({ "type": "control_response", "response": {
            "subtype": "success", "request_id": q.request, "response": answer,
        } })]
    }

    fn sign_in_methods(&self) -> Vec<AuthMethodInfo> {
        methods(self.by_key)
    }

    fn sign_in(&mut self, method: &str) -> SignIn {
        let how = match method {
            PLAN => "--claudeai",
            CONSOLE => "--console",
            _ => return SignIn::No("Save your API key to sign in with it.".into()),
        };
        SignIn::Run {
            program: None,
            args: ["auth", "login", how].iter().map(OsString::from).collect(),
        }
    }

    fn signed_in(&mut self) -> SignedIn {
        SignedIn::Restart
    }
}

fn text_of(content: &Value) -> Option<String> {
    let t: Vec<&str> = content
        .as_array()?
        .iter()
        .filter_map(|b| b["text"].as_str())
        .collect();
    Some(t.join("\n")).filter(|t| !t.trim().is_empty())
}

/// A step's title and kind, from the tool's name and what is known of its input.
fn describe(name: &str, input: &Value) -> (String, &'static str) {
    let s = |k: &str| {
        input[k]
            .as_str()
            .map(|v| one_line(v, 300))
            .filter(|v| !v.is_empty())
    };
    let file = |k: &str| {
        input[k].as_str().map(|p| {
            Path::new(p)
                .file_name()
                .map_or_else(|| p.to_string(), |n| n.to_string_lossy().into_owned())
        })
    };
    let with = |verb: &str, what: Option<String>| what.map(|w| format!("{verb} {w}"));
    let (title, kind) = match name {
        "Bash" | "PowerShell" => (s("command"), "execute"),
        "Read" => (with("Read", file("file_path")), "read"),
        "Write" => (with("Write", file("file_path")), "edit"),
        "Edit" | "MultiEdit" => (with("Edit", file("file_path")), "edit"),
        "NotebookEdit" => (with("Edit", file("notebook_path")), "edit"),
        "Glob" => (with("Find", s("pattern")), "search"),
        "Grep" => (with("Search for", s("pattern")), "search"),
        "WebFetch" => (with("Open", s("url")), "fetch"),
        "WebSearch" => (with("Search the web for", s("query")), "fetch"),
        "Agent" | "Task" => (s("description"), "think"),
        "Skill" => (with("Skill", s("skill")), "other"),
        _ => (None, "other"),
    };
    (title.unwrap_or_else(|| name.to_string()), kind)
}

/// What a question is only about reading: Claude Code reads freely in the folder it works in and asks for the rest. Asked
/// for another reason (a rule of the person's own), it is a question like any other.
fn only_reads(r: &Value) -> Option<&str> {
    if r["decision_reason_type"] != "workingDir" {
        return None;
    }
    let input = &r["input"];
    match r["tool_name"].as_str()? {
        "Read" => input["file_path"].as_str(),
        "Grep" => input["path"].as_str(),
        // A pattern can lead out of its folder.
        "Glob" => {
            let within = |c| matches!(c, Component::Normal(_) | Component::CurDir);
            let pattern = Path::new(input["pattern"].as_str()?);
            input["path"]
                .as_str()
                .filter(|_| pattern.components().all(within))
        }
        _ => None,
    }
}

/// What a question is about, in full: nothing is cut or left out, so a yes covers only what was shown.
fn whole(name: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().filter(|v| !v.trim().is_empty());
    let known = match name {
        "Bash" | "PowerShell" => s("command").map(str::to_string),
        "Read" => s("file_path").map(|p| format!("Read {p}")),
        "Write" => s("file_path").map(|p| format!("Write {p}")),
        "Edit" | "MultiEdit" => s("file_path").map(|p| format!("Edit {p}")),
        "NotebookEdit" => s("notebook_path").map(|p| format!("Edit {p}")),
        "WebFetch" => s("url").map(|u| format!("Open {u}")),
        "WebSearch" => s("query").map(|q| format!("Search the web for {q}")),
        // OVS's own tools have names the window knows.
        _ if ovs_tool(name).is_some() => Some(name.to_string()),
        _ => None,
    };
    known.unwrap_or_else(|| match input.as_object() {
        Some(o) if !o.is_empty() => format!("{name} {input}"),
        _ => name.to_string(),
    })
}
