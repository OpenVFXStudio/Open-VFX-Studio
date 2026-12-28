//! Google's Antigravity and "Another agent…": any program that speaks the Agent Client Protocol (agentclientprotocol.com,
//! version 1): JSON-RPC 2.0, one message per line. What only Google's does is in `antigravity.rs`. OVS offers the agent
//! no file or terminal access of its own; it has OVS's tools.
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::antigravity::{self, Setting};
use super::{
    ALLOW_ALWAYS, ALLOW_ONCE, Ask, Event, Link, Open, SignIn, SignedIn, Step, ToolStep, ask_title,
    is_ovs_tool_name, ovs_tool,
};
use crate::chat::{AuthKind, AuthMethodInfo, PermOption};

/// The protocol's error for "sign in first".
const AUTH_REQUIRED: i64 = -32000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Initialize,
    Load,
    New,
    /// A setting of the session, before it is ready.
    Set,
    Prompt,
    Authenticate,
}

pub struct AcpLink {
    o: Open,
    next: u64,
    asked: HashMap<u64, Asked>,
    /// Open questions: the program's id, and the options it gave.
    questions: HashMap<u64, (Value, Vec<PermOption>)>,
    methods: Vec<AuthMethodInfo>,
    session: Option<String>,
    /// The program is showing the old conversation again: it is in the window already.
    replaying: bool,
    /// It is Google's, whose session is set before the first message.
    antigravity: bool,
    /// Its steps that are not shown ([`antigravity::own_reading`]): what comes later of one names only its id.
    unseen: HashSet<String>,
    /// What is still to be set of the session, and what can be.
    to_set: Vec<Setting>,
    options: Value,
}

impl AcpLink {
    pub fn new(o: Open) -> AcpLink {
        AcpLink {
            o,
            next: 0,
            asked: HashMap::new(),
            questions: HashMap::new(),
            methods: Vec::new(),
            session: None,
            replaying: false,
            antigravity: false,
            unseen: HashSet::new(),
            to_set: Vec::new(),
            options: Value::Null,
        }
    }

    /// The program is Google's own.
    pub fn antigravity(mut self) -> AcpLink {
        self.antigravity = true;
        self
    }

    fn request(&mut self, what: Asked, method: &str, params: Value) -> Value {
        self.next += 1;
        self.asked.insert(self.next, what);
        json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params })
    }

    fn session_params(&self) -> Value {
        let env: Vec<Value> = self
            .o
            .tools
            .env
            .iter()
            .map(|(k, v)| json!({ "name": k, "value": v }))
            .collect();
        let guide = json!({ "systemPrompt": { "append": self.o.guide } });
        // Some agents add the guide to their own instructions; the others read the same in the tool server's.
        let (server, meta) = match self.antigravity {
            true => (antigravity::SERVER, json!({ "antigravity": guide })),
            false => ("ovs", guide),
        };
        json!({
            "cwd": self.o.dir.to_string_lossy(),
            "mcpServers": [{ "name": server, "command": self.o.tools.command, "args": self.o.tools.args, "env": env }],
            "_meta": meta,
        })
    }

    fn new_session(&mut self) -> Value {
        let p = self.session_params();
        self.request(Asked::New, "session/new", p)
    }

    fn reply(&mut self, what: Asked, m: &Value) -> Step {
        let r = &m["result"];
        let Some(e) = m.get("error").filter(|e| !e.is_null()) else {
            return self.answered(what, r);
        };
        let why = e["message"].as_str().unwrap_or("").trim().to_string();
        let signed_out = e["code"].as_i64() == Some(AUTH_REQUIRED);
        match what {
            Asked::Load => {
                self.replaying = false;
                Step {
                    send: vec![self.new_session()],
                    events: vec![Event::NoMemory],
                }
            }
            // One the account does not have, or a program that no longer knows the setting: it works as it is.
            Asked::Set => self.set_next(),
            Asked::New | Asked::Prompt if signed_out => Step::event(Event::SignedOut),
            Asked::Authenticate => Step::event(Event::SignInFailed(why)),
            _ if why.is_empty() => {
                Step::event(Event::Failed("The agent answered with an error.".into()))
            }
            _ => Step::event(Event::Failed(why)),
        }
    }

    fn answered(&mut self, what: Asked, r: &Value) -> Step {
        match what {
            Asked::Initialize => {
                self.methods = parse_auth_methods(&r["authMethods"]);
                if self.antigravity {
                    self.methods.retain(|m| m.id == antigravity::GOOGLE);
                }
                let can_load = r["agentCapabilities"]["loadSession"] == true;
                match self.o.resume.clone() {
                    Some(id) if can_load => {
                        self.replaying = true;
                        let mut p = self.session_params();
                        p["sessionId"] = json!(id);
                        Step::send(self.request(Asked::Load, "session/load", p))
                    }
                    old => Step {
                        send: vec![self.new_session()],
                        events: old.map(|_| Event::NoMemory).into_iter().collect(),
                    },
                }
            }
            Asked::Load => {
                self.replaying = false;
                let id = self.o.resume.clone().unwrap_or_default();
                self.started(id, r)
            }
            Asked::Set => {
                if r["configOptions"].is_array() {
                    self.options = r["configOptions"].clone();
                }
                self.set_next()
            }
            Asked::New => match r["sessionId"].as_str() {
                Some(id) => self.started(id.to_string(), r),
                None => Step::event(Event::Failed(
                    "The agent did not start a conversation.".into(),
                )),
            },
            Asked::Prompt => Step::event(Event::TurnEnded {
                stopped: r["stopReason"] == "cancelled",
            }),
            Asked::Authenticate => match self.session {
                Some(_) => Step::event(Event::Ready),
                None => Step::send(self.new_session()),
            },
        }
    }

    fn started(&mut self, id: String, r: &Value) -> Step {
        self.session = Some(id.clone());
        if self.antigravity {
            self.options = r["configOptions"].clone();
            self.to_set = Setting::ALL.to_vec();
        }
        let mut step = self.set_next();
        step.events.insert(0, Event::Session(id));
        step
    }

    /// The next setting that is not as it should be; ready when there is none.
    fn set_next(&mut self) -> Step {
        while !self.to_set.is_empty() {
            let setting = self.to_set.remove(0);
            let chosen = match setting {
                Setting::Model => self.o.model.as_deref(),
                Setting::Effort => self.o.effort.as_deref(),
                Setting::Mode => None,
            };
            if let Some(mut p) = setting.change(&self.options, chosen) {
                p["sessionId"] = json!(self.session);
                return Step::send(self.request(Asked::Set, "session/set_config_option", p));
            }
        }
        let model = antigravity::model_name(&self.options).filter(|_| self.antigravity);
        Step {
            send: Vec::new(),
            events: model
                .map(Event::Model)
                .into_iter()
                .chain([Event::Ready])
                .collect(),
        }
    }

    /// OVS's tool a call is of, and what it is given.
    fn ovs_tool_of<'a>(&self, call: &'a Value) -> Option<(String, &'a Value)> {
        match self.antigravity {
            true => antigravity::own_tool(call).map(|(t, input)| (t.to_string(), input)),
            false => ovs_tool_of(call).map(|t| (t, &call["rawInput"])),
        }
    }

    fn update(&mut self, u: &Value) -> Step {
        if self.replaying {
            return Step::default();
        }
        if self.antigravity
            && let Some(id) = u["toolCallId"].as_str()
        {
            if antigravity::own_reading(u) {
                self.unseen.insert(id.to_string());
            }
            if self.unseen.contains(id) {
                return Step::default();
            }
        }
        let s = |v: &Value| v.as_str().map(str::to_string);
        let words = || s(&u["content"]["text"]).filter(|t| !t.is_empty());
        let event = match u["sessionUpdate"].as_str().unwrap_or("") {
            "agent_message_chunk" => words().map(Event::Text),
            "agent_thought_chunk" => words().map(Event::Thought),
            "tool_call" | "tool_call_update" => s(&u["toolCallId"]).map(|id| {
                // What some agents add about a subagent and its steps.
                let more = &u["_meta"]["claudeCode"];
                let own = antigravity::own_tool(u).filter(|_| self.antigravity);
                Event::Tool(ToolStep {
                    id,
                    title: own
                        .map(|(t, _)| format!("mcp__ovs__{t}"))
                        .or_else(|| s(&u["title"])),
                    name: s(&more["toolName"]),
                    kind: s(&u["kind"]),
                    status: s(&u["status"]),
                    parent: s(&more["parentToolUseId"]),
                })
            }),
            _ => None,
        };
        Step {
            send: Vec::new(),
            events: event.into_iter().collect(),
        }
    }

    fn question(&mut self, id: &Value, p: &Value) -> Step {
        let options: Vec<PermOption> = p["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| {
                Some(PermOption {
                    id: o["optionId"].as_str()?.to_string(),
                    name: o["name"].as_str().unwrap_or("").to_string(),
                    kind: o["kind"].as_str().unwrap_or("").to_string(),
                })
            })
            .collect();
        let call = &p["toolCall"];
        let title = call["title"]
            .as_str()
            .unwrap_or("The agent asks for permission");
        let (title, ovs_tool) = match self.ovs_tool_of(call) {
            Some((tool, input)) if self.antigravity => {
                let name = format!("mcp__ovs__{tool}");
                (ask_title(&name, Some(&tool), input), true)
            }
            Some((tool, input)) => (ask_title(title, Some(&tool), input), true),
            None => (ask_title(title, None, &Value::Null), false),
        };
        self.next += 1;
        let ask = Ask {
            id: self.next,
            title,
            options: options.clone(),
            ovs_tool,
            reads: None,
        };
        self.questions.insert(self.next, (id.clone(), options));
        Step::event(Event::Ask(ask))
    }
}

impl Link for AcpLink {
    fn open(&mut self) -> Vec<Value> {
        vec![self.request(
            Asked::Initialize,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": { "_meta": { "terminal-auth": true } },
                "clientInfo": { "name": "open-vfx-studio", "version": crate::VERSION },
            }),
        )]
    }

    fn receive(&mut self, m: &Value) -> Step {
        let id = m.get("id").filter(|i| !i.is_null());
        match (m["method"].as_str(), id) {
            (Some("session/request_permission"), Some(id)) => self.question(id, &m["params"]),
            (Some(_), Some(id)) => Step::send(json!({
                "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" },
            })),
            (Some("session/update"), None) => self.update(&m["params"]["update"]),
            (Some(_), None) | (None, None) => Step::default(),
            (None, Some(id)) => match id.as_u64().and_then(|i| self.asked.remove(&i)) {
                Some(what) => self.reply(what, m),
                None => Step::default(),
            },
        }
    }

    fn prompt(&mut self, text: &str) -> Vec<Value> {
        let session = self.session.clone().unwrap_or_default();
        vec![self.request(
            Asked::Prompt,
            "session/prompt",
            json!({ "sessionId": session, "prompt": [{ "type": "text", "text": text }] }),
        )]
    }

    fn stop(&mut self) -> Vec<Value> {
        let session = self.session.clone().unwrap_or_default();
        vec![json!({
            "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session },
        })]
    }

    fn answer(&mut self, ask: u64, option: Option<&str>) -> Vec<Value> {
        let Some((id, options)) = self.questions.remove(&ask) else {
            return Vec::new();
        };
        let outcome = match option.filter(|o| options.iter().any(|x| x.id == *o)) {
            Some(o) => json!({ "outcome": "selected", "optionId": o }),
            None => json!({ "outcome": "cancelled" }),
        };
        vec![json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": outcome } })]
    }

    fn sign_in_methods(&self) -> Vec<AuthMethodInfo> {
        self.methods.clone()
    }

    fn sign_in(&mut self, method: &str) -> SignIn {
        let Some(m) = self.methods.iter().find(|m| m.id == method) else {
            return SignIn::No("The agent does not offer this sign-in.".into());
        };
        match m.kind.clone() {
            AuthKind::Agent => {
                let p = json!({ "methodId": method });
                SignIn::Asked(vec![self.request(Asked::Authenticate, "authenticate", p)])
            }
            AuthKind::Terminal { command, args } => SignIn::Run {
                program: Some(command.into()),
                args: args.into_iter().map(Into::into).collect(),
            },
            AuthKind::ApiKey { .. } => SignIn::No("Save your API key to sign in with it.".into()),
        }
    }

    fn signed_in(&mut self) -> SignedIn {
        // As if the program had signed in itself.
        SignedIn::Go(self.answered(Asked::Authenticate, &Value::Null))
    }
}

/// The OVS tool a call is of. Agents name it in their own ways: `mcp__ovs__<tool>`, or `MCP <tool> on ovs`.
fn ovs_tool_of(call: &Value) -> Option<String> {
    let title = call["title"].as_str().unwrap_or("");
    let name = call["_meta"]["claudeCode"]["toolName"]
        .as_str()
        .unwrap_or(title);
    ovs_tool(name)
        .or_else(|| ovs_tool(title))
        .or_else(|| {
            let t = title.strip_suffix(" on ovs")?;
            let t = t.strip_prefix("MCP ").unwrap_or(t).trim();
            is_ovs_tool_name(t).then_some(t)
        })
        .map(str::to_string)
}

/// The sign-in methods from `initialize`'s `authMethods`.
pub fn parse_auth_methods(v: &Value) -> Vec<AuthMethodInfo> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_string();
            let name = m["name"].as_str().unwrap_or(&id).to_string();
            let description = m["description"].as_str().map(str::to_string);
            let term = &m["_meta"]["terminal-auth"];
            let kind = if let Some(command) = term["command"].as_str() {
                AuthKind::Terminal {
                    command: command.to_string(),
                    args: term["args"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|a| a.as_str().map(str::to_string))
                        .collect(),
                }
            } else if let Some(provider) = m["_meta"]["api-key"]["provider"].as_str() {
                AuthKind::ApiKey {
                    provider: provider.to_string(),
                }
            } else if m["type"] == "terminal" {
                // A terminal method without a command we can run is left out.
                return None;
            } else {
                AuthKind::Agent
            };
            Some(AuthMethodInfo {
                id,
                name,
                description,
                kind,
            })
        })
        .collect()
}

/// The option that lets one call through, for the person who lets OVS's own tools run without a question.
pub fn allowing(options: &[PermOption]) -> Option<&PermOption> {
    [ALLOW_ONCE, ALLOW_ALWAYS]
        .iter()
        .find_map(|k| options.iter().find(|o| o.kind == *k))
}
