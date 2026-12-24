//! Codex, over `codex app-server`: JSON-RPC, one message per line, without the `jsonrpc` field (the documents call it
//! "app-server"; the shapes are those `codex app-server generate-ts` prints).
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{
    ALLOW_ALWAYS, ALLOW_ONCE, Ask, Event, Link, ModelChoice, Open, SignIn, SignedIn, Step,
    ToolStep, ask_title, is_ovs_tool_name, one_line, options,
};
use crate::chat::{AuthKind, AuthMethodInfo};

const CHATGPT: &str = "chat-gpt";
const DEVICE: &str = "chat-gpt-device-code";

/// Where a stored key goes: a variable of our own, named to Codex as the key of a provider of our own. Giving Codex the
/// key by its own sign-in would replace the person's ChatGPT sign-in for every Codex on this computer.
pub const KEY_VARIABLE: &str = "OVS_OPENAI_API_KEY";
const KEY_PROVIDER: &str = "ovs_openai";

/// The arguments Codex is started with. `dir`: the folder it is going to work in, which it is told not to trust here
/// too: what a request says does not count when Codex reads its settings again in the middle of a session.
///
/// Its process does not start in that folder (the session gives it OVS's own): Codex reads the settings of the folder it
/// is started in before anyone has said a word to it.
pub fn args(dir: &Path) -> Vec<OsString> {
    let folders: Vec<String> = untrusted(dir)
        .iter()
        // A name in JSON's quotes is one in TOML's.
        .map(|(name, _)| format!("{}={{trust_level=\"untrusted\"}}", json!(name)))
        .collect();
    vec![
        "-c".into(),
        format!("projects={{{}}}", folders.join(",")).into(),
        "app-server".into(),
    ]
}

/// `dir` and every folder above it as Codex's `projects` setting: none is trusted.
///
/// Codex can come to trust a folder it is asked to work in by itself: it writes that into the person's own settings and
/// starts what the folder's `.codex` names (servers, hooks, rules), and so for the folders above, up to the project's
/// root. OVS opens projects made by others. A folder that has an answer is left as it is, and an answer for this session
/// goes before the person's: nothing of the project runs, and nothing is written.
///
/// Codex looks a folder up by its name as given and by its real one (behind a link), on Windows in small letters. A
/// spelling missed would be a folder it may trust, so all of them are here.
fn untrusted(dir: &Path) -> serde_json::Map<String, Value> {
    let given = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let real = std::fs::canonicalize(dir).ok();
    let mut folders = serde_json::Map::new();
    for path in [Some(given), real].into_iter().flatten() {
        // One kind of slash, none at the end.
        let path: PathBuf = path.components().collect();
        for folder in path.ancestors().filter(|f| !f.as_os_str().is_empty()) {
            let name = folder.to_string_lossy();
            for name in [without_prefix(&name), name.into_owned()] {
                let name = match cfg!(windows) {
                    true => name.to_ascii_lowercase(),
                    false => name,
                };
                folders.insert(name, json!({ "trust_level": "untrusted" }));
            }
        }
    }
    folders
}

/// The usual name of a Windows path in its long spelling (\\?\C:\a, \\?\UNC\server\share).
fn without_prefix(path: &str) -> String {
    if let Some(share) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    path.strip_prefix(r"\\?\").unwrap_or(path).to_string()
}

/// What the program's environment gets and loses: OVS's stored key when there is one; never one of the person's shell, so
/// who pays is what the window says.
pub fn env(key: Option<&str>) -> (Vec<(OsString, OsString)>, Vec<OsString>) {
    let lose = ["OPENAI_API_KEY", "CODEX_API_KEY", KEY_VARIABLE]
        .iter()
        .map(OsString::from)
        .collect();
    let set = key
        .map(|k| vec![(KEY_VARIABLE.into(), k.into())])
        .unwrap_or_default();
    (set, lose)
}

/// The first message: who is calling. The programs route asks with it too.
pub fn initialize(id: u64) -> Value {
    json!({ "id": id, "method": "initialize", "params": {
        "clientInfo": { "name": "open_vfx_studio", "title": "Open VFX Studio", "version": crate::VERSION },
        "capabilities": { "experimentalApi": false, "requestAttestation": false },
    } })
}

/// The question for the models of the person's account. `hidden`: with those Codex no longer offers but still takes.
pub fn list_models(id: u64, hidden: bool) -> Value {
    json!({ "id": id, "method": "model/list", "params": { "includeHidden": hidden, "limit": 100 } })
}

/// The models offered in an answer to [`list_models`].
pub fn models(answer: &Value) -> Vec<ModelChoice> {
    let list = answer["data"].as_array().into_iter().flatten();
    list.filter(|m| m["hidden"] != true)
        .filter_map(|m| {
            let id = m["model"].as_str().filter(|v| super::is_model_id(v))?;
            Some(ModelChoice {
                id: id.into(),
                name: one_line(m["displayName"].as_str().unwrap_or(id), 60),
                model: id.into(),
                efforts: super::efforts(
                    (m["supportedReasoningEfforts"]
                        .as_array()
                        .into_iter()
                        .flatten())
                    .map(|e| &e["reasoningEffort"]),
                ),
                usual: m["isDefault"] == true,
                older: false,
            })
        })
        .collect()
}

/// Whether an `account/read` answer says that the person has to sign in.
pub fn signed_out(result: &Value) -> bool {
    result["account"].is_null() && result["requiresOpenaiAuth"] == true
}

/// A request of ours whose answer is awaited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Initialize,
    Account,
    Resume,
    Start,
    Models,
    Settings,
    Turn,
    Login,
    /// Its answer changes nothing.
    Other,
}

/// The kind of question, which decides how an answer is written.
enum Question {
    /// `decision`: a command or a file change.
    Decision,
    /// `mcpServer/elicitation/request` about running a tool.
    Tool { always: bool },
    /// `item/permissions/requestApproval`: the permissions asked for.
    Permissions(Value),
}

pub struct CodexLink {
    o: Open,
    by_key: bool,
    /// How long one of OVS's tools may take, in seconds.
    tool_timeout: f64,
    next: u64,
    asked: HashMap<u64, Asked>,
    questions: HashMap<u64, (Value, Question)>,
    thread: Option<String>,
    /// What Codex answered when it began the thread, until the models are known too.
    begun: Option<Value>,
    /// The models of the account; empty when this Codex does not say.
    models: Option<Vec<Value>>,
    /// The person's own settings as Codex reads them: asked when a conversation goes on, which keeps the model it had.
    /// `Null`: not to be had.
    own: Option<Value>,
    /// The model and way of thinking the next turn sets, for itself and those after it.
    change: serde_json::Map<String, Value>,
    turn: Option<String>,
    in_turn: bool,
    stopping: bool,
    ready: bool,
    /// A sign-in waiting for the browser.
    login: Option<String>,
    /// The answers whose words came piece by piece.
    streamed: HashSet<String>,
    after_text: bool,
    /// The threads of subagents, by the step that started them.
    children: HashMap<String, String>,
    error: Option<(String, bool)>,
}

impl CodexLink {
    pub fn new(o: Open, by_key: bool) -> CodexLink {
        CodexLink {
            o,
            by_key,
            tool_timeout: f64::from(crate::codex_connect::TOOL_TIMEOUT_SEC),
            next: 0,
            asked: HashMap::new(),
            questions: HashMap::new(),
            thread: None,
            begun: None,
            models: None,
            own: None,
            change: serde_json::Map::new(),
            turn: None,
            in_turn: false,
            stopping: false,
            ready: false,
            login: None,
            streamed: HashSet::new(),
            after_text: false,
            children: HashMap::new(),
            error: None,
        }
    }

    /// The time the person set for OVS's tools in Codex's own settings, which goes before OVS's.
    pub fn tool_timeout(mut self, own: Option<f64>) -> CodexLink {
        self.tool_timeout = own.unwrap_or(self.tool_timeout);
        self
    }

    fn request(&mut self, what: Asked, method: &str, params: Value) -> Value {
        self.next += 1;
        self.asked.insert(self.next, what);
        json!({ "id": self.next, "method": method, "params": params })
    }

    /// Starts the thread, or goes on with the one kept.
    fn thread_message(&mut self) -> Value {
        let env: serde_json::Map<String, Value> = self
            .o
            .tools
            .env
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        let mut config = json!({
            "mcp_servers.ovs": {
                "command": self.o.tools.command, "args": self.o.tools.args, "env": env,
                "tool_timeout_sec": self.tool_timeout,
            },
            "projects": untrusted(&self.o.dir),
        });
        let mut p = json!({
            "cwd": self.o.dir.to_string_lossy(),
            "approvalPolicy": "on-request",
            // The person answers, not a reviewing model their own settings may name.
            "approvalsReviewer": "user",
            "sandbox": "workspace-write",
            "developerInstructions": self.o.guide,
        });
        if self.by_key {
            config["model_providers"] = json!({ KEY_PROVIDER: {
                "name": "OpenAI", "base_url": "https://api.openai.com/v1", "env_key": KEY_VARIABLE, "wire_api": "responses",
            } });
            p["modelProvider"] = json!(KEY_PROVIDER);
        }
        p["config"] = config;
        match self.o.resume.clone() {
            Some(id) => {
                p["threadId"] = json!(id);
                p["excludeTurns"] = json!(true);
                self.request(Asked::Resume, "thread/resume", p)
            }
            None => self.request(Asked::Start, "thread/start", p),
        }
    }

    /// Asks for a thread, and beside it for what decides on the model ([`CodexLink::settle`]).
    fn begin(&mut self) -> Vec<Value> {
        let mut send = vec![self.thread_message()];
        if self.models.is_none() {
            self.next += 1;
            self.asked.insert(self.next, Asked::Models);
            send.push(list_models(self.next, true));
        }
        self.own = Some(Value::Null);
        let all_chosen = self.o.model.is_some() && self.o.effort.is_some();
        if self.o.resume.is_some() && !all_chosen && !self.by_key {
            self.own = None;
            let p = json!({ "includeLayers": false });
            send.push(self.request(Asked::Settings, "config/read", p));
        }
        send
    }

    /// Ready once every answer is there.
    fn begun(&mut self) -> Step {
        let (Some(models), Some(own), Some(thread)) = (&self.models, &self.own, &self.begun) else {
            return Step::default();
        };
        let id = thread["thread"]["id"].as_str().unwrap_or("").to_string();
        let model = self.settle(models, own, thread);
        self.begun = None;
        self.ready = true;
        let mut events = vec![Event::Session(id)];
        if let Some((model, change)) = model {
            self.change = change;
            let known = self.models.iter().flatten().find(|m| m["model"] == model);
            let name = known.and_then(|m| m["displayName"].as_str());
            events.push(Event::Model(one_line(name.unwrap_or(&model), 60)));
        }
        events.push(Event::Ready);
        Step {
            send: Vec::new(),
            events,
        }
    }

    /// The model that is to answer, and what the first turn has to change for it.
    ///
    /// The model and the effort chosen in OVS; without a choice the one of the person's own settings, which is what a new thread begins
    /// with. Those may name a model the account cannot use, and then every turn fails: Codex's own default for the
    /// account takes its place. Only where the list can tell: it is about OpenAI's models on a ChatGPT plan, not about a
    /// key's or those of a provider the person set up.
    fn settle(
        &self,
        models: &[Value],
        own: &Value,
        thread: &Value,
    ) -> Option<(String, serde_json::Map<String, Value>)> {
        let of = |id: &str| models.iter().find(|m| m["model"] == id);
        let can_tell = !self.by_key && !models.is_empty();
        let openai = |provider: &Value| provider == "openai";
        // A conversation that goes on has the model it had, chosen or not: the settings say it instead.
        let theirs = own.is_object() && can_tell && openai(&thread["modelProvider"]);
        let theirs = theirs && (own["model_provider"].is_null() || openai(&own["model_provider"]));
        let (set, effort) = match theirs {
            true => (own["model"].as_str(), &own["model_reasoning_effort"]),
            false => (thread["model"].as_str(), &thread["reasoningEffort"]),
        };
        let chosen = (self.o.model.as_deref()).filter(|c| !can_tell || of(c).is_some());
        let default = || {
            let usable =
                !can_tell || !openai(&thread["modelProvider"]) || set.and_then(of).is_some();
            let default = models.iter().find(|m| m["isDefault"] == true);
            default.filter(|_| !usable)?["model"].as_str()
        };
        let model = chosen.or_else(default).or(set)?;
        let mut change = serde_json::Map::new();
        if thread["model"] != model {
            change.insert("model".into(), json!(model));
        }
        // Not every model knows every way of thinking.
        let knows = |m: &Value, effort: &Value| {
            let all = m["supportedReasoningEfforts"].as_array();
            all.is_none_or(|all| all.iter().any(|e| e["reasoningEffort"] == *effort))
        };
        let picked = self.o.effort.as_ref().map(|e| json!(e));
        let picked = picked.filter(|e| of(model).is_none_or(|m| knows(m, e)));
        let effort = match (&picked, of(model)) {
            (Some(picked), _) => picked,
            (None, Some(m)) if (effort.is_string() || theirs) && !knows(m, effort) => {
                &m["defaultReasoningEffort"]
            }
            _ => effort,
        };
        if effort.is_string() && thread["reasoningEffort"] != *effort {
            change.insert("effort".into(), effort.clone());
        }
        Some((model.to_string(), change))
    }

    fn reply(&mut self, what: Asked, m: &Value) -> Step {
        let error = m.get("error").filter(|e| !e.is_null());
        let why = error.map(|e| {
            e["message"]
                .as_str()
                .unwrap_or("it answered with an error")
                .to_string()
        });
        let r = &m["result"];
        match (what, why) {
            (Asked::Initialize, None) => {
                let mut send = vec![json!({ "method": "initialized" })];
                if self.by_key {
                    send.extend(self.begin());
                } else {
                    send.push(self.request(
                        Asked::Account,
                        "account/read",
                        json!({ "refreshToken": false }),
                    ));
                }
                Step {
                    send,
                    events: Vec::new(),
                }
            }
            (Asked::Account, None) if signed_out(r) => Step::event(Event::SignedOut),
            // An account it cannot read is not a reason to stop: the first turn tells.
            (Asked::Account, _) => Step {
                send: self.begin(),
                events: Vec::new(),
            },
            (Asked::Models, why) => {
                let list = r["data"].as_array().filter(|_| why.is_none());
                self.models = Some(list.cloned().unwrap_or_default());
                self.begun()
            }
            (Asked::Settings, why) => {
                let config = &r["config"];
                self.own = Some(if why.is_none() {
                    config.clone()
                } else {
                    Value::Null
                });
                self.begun()
            }
            (Asked::Resume, Some(_)) => {
                self.o.resume = None;
                Step {
                    send: vec![self.thread_message()],
                    events: vec![Event::NoMemory],
                }
            }
            (Asked::Resume | Asked::Start, None) => {
                let Some(id) = r["thread"]["id"].as_str() else {
                    return Step::event(Event::Failed(
                        "Codex did not start a conversation.".into(),
                    ));
                };
                self.thread = Some(id.to_string());
                self.o.resume = Some(id.to_string());
                self.begun = Some(r.clone());
                self.begun()
            }
            (Asked::Turn, None) => {
                if let Some(id) = r["turn"]["id"].as_str().filter(|_| self.in_turn) {
                    return self.turn_started(id);
                }
                Step::default()
            }
            (Asked::Login, None) => self.login_started(r),
            (Asked::Login, Some(e)) => Step::event(Event::SignInFailed(e)),
            (Asked::Other, _) => Step::default(),
            (_, Some(e)) => {
                self.in_turn = false;
                Step::event(Event::Failed(format!("Codex: {e}")))
            }
        }
    }

    /// The running turn's id is known now: a stop asked before goes out.
    fn turn_started(&mut self, id: &str) -> Step {
        let known = self.turn.replace(id.to_string()).is_some();
        if self.stopping && !known {
            return Step {
                send: self.interrupt(),
                events: Vec::new(),
            };
        }
        Step::default()
    }

    fn interrupt(&mut self) -> Vec<Value> {
        let (Some(thread), Some(turn)) = (self.thread.clone(), self.turn.clone()) else {
            return Vec::new();
        };
        vec![self.request(
            Asked::Other,
            "turn/interrupt",
            json!({ "threadId": thread, "turnId": turn }),
        )]
    }

    fn login_started(&mut self, r: &Value) -> Step {
        self.login = r["loginId"].as_str().map(str::to_string);
        // Only OpenAI's own pages are opened, whatever the program sends.
        let page = |k: &str| {
            r[k].as_str()
                .filter(|u| is_openai_page(u))
                .map(str::to_string)
        };
        Step::event(match r["type"].as_str().unwrap_or("") {
            "chatgpt" => match page("authUrl") {
                Some(u) => Event::OpenPage(u),
                None => Event::SignInFailed("Codex named no page to sign in on.".into()),
            },
            "chatgptDeviceCode" => match (page("verificationUrl"), r["userCode"].as_str()) {
                (Some(page), Some(code)) => Event::Code {
                    page,
                    code: one_line(code, 40),
                },
                _ => Event::SignInFailed("Codex named no code to sign in with.".into()),
            },
            _ => return Step::default(),
        })
    }

    fn question(&mut self, id: &Value, method: &str, p: &Value) -> Step {
        let ask = |title: String, always: bool, ovs_tool: bool| Ask {
            id: 0,
            title,
            options: options(always),
            ovs_tool,
        };
        let reason = p["reason"].as_str().filter(|r| !r.trim().is_empty());
        let with_reason = |what: String| match reason {
            Some(r) => format!("{what}\n{r}"),
            None => what,
        };
        let (q, mut a) = match method {
            "item/commandExecution/requestApproval" => {
                let what = match (p["command"].as_str(), &p["networkApprovalContext"]) {
                    (Some(c), Value::Null) => c.to_string(),
                    (c, net) => {
                        let host = net["host"].as_str().unwrap_or("the network");
                        match c {
                            Some(c) => format!("Reach {host}\n{c}"),
                            None => format!("Reach {host}"),
                        }
                    }
                };
                (Question::Decision, ask(with_reason(what), true, false))
            }
            "item/fileChange/requestApproval" => {
                let what = match p["grantRoot"].as_str() {
                    Some(root) => format!("Change files in {root}"),
                    None => "Change files".into(),
                };
                (Question::Decision, ask(with_reason(what), true, false))
            }
            "item/permissions/requestApproval" => {
                let what = format!("More permissions: {}", p["permissions"]);
                (
                    Question::Permissions(p["permissions"].clone()),
                    ask(with_reason(what), false, false),
                )
            }
            "mcpServer/elicitation/request"
                if p["_meta"]["codex_approval_kind"] == "mcp_tool_call" =>
            {
                let server = p["serverName"].as_str().unwrap_or("");
                let input = &p["_meta"]["tool_params"];
                let tool = tool_asked_about(p);
                let ovs = tool
                    .as_deref()
                    .filter(|t| server == "ovs" && is_ovs_tool_name(t));
                let title = match (&ovs, &tool) {
                    (Some(t), _) => format!("mcp__ovs__{t}"),
                    (None, Some(t)) if input.is_object() => format!("{server}: {t} {input}"),
                    (None, Some(t)) => format!("{server}: {t}"),
                    (None, None) => p["message"].as_str().unwrap_or("Run a tool").to_string(),
                };
                // Codex says how long a yes may last.
                let persist = &p["_meta"]["persist"];
                let always = persist == "session"
                    || persist
                        .as_array()
                        .is_some_and(|v| v.iter().any(|x| x == "session"));
                (
                    Question::Tool { always },
                    ask(ask_title(&title, ovs, input), always, ovs.is_some()),
                )
            }
            // A form or a page of a tool server: the chat has none to show.
            "mcpServer/elicitation/request" => {
                return Step::send(
                    json!({ "id": id, "result": { "action": "decline", "content": null, "_meta": null } }),
                );
            }
            "item/tool/requestUserInput" => {
                return Step::send(json!({ "id": id, "result": { "answers": {} } }));
            }
            _ => {
                return Step::send(
                    json!({ "id": id, "error": { "code": -32601, "message": "not supported by Open VFX Studio" } }),
                );
            }
        };
        self.next += 1;
        a.id = self.next;
        self.after_text = false;
        self.questions.insert(self.next, (id.clone(), q));
        Step::event(Event::Ask(a))
    }

    fn item(&mut self, p: &Value, done: bool) -> Option<Event> {
        let i = &p["item"];
        let id = i["id"].as_str()?;
        let thread = p["threadId"].as_str().unwrap_or("");
        let parent = self.children.get(thread).cloned();
        let main = self.thread.as_deref() == Some(thread);
        if !main && parent.is_none() {
            return None;
        }
        let kind = i["type"].as_str().unwrap_or("");
        if kind == "agentMessage" {
            if !main {
                return None;
            }
            // Words that came piece by piece are there already.
            if !done {
                return std::mem::take(&mut self.after_text).then(|| Event::Text("\n\n".into()));
            }
            let whole = i["text"].as_str().filter(|t| !t.is_empty());
            let seen = self.streamed.remove(id);
            self.after_text = true;
            return whole.filter(|_| !seen).map(|t| Event::Text(t.into()));
        }
        let name;
        let (title, name, sort) = match kind {
            "commandExecution" => (
                one_line(i["command"].as_str().unwrap_or("Command"), 300),
                None,
                "execute",
            ),
            "fileChange" => {
                let files: Vec<&str> = i["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c["path"].as_str())
                    .map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p))
                    .collect();
                (
                    one_line(&format!("Edit {}", files.join(", ")), 300),
                    None,
                    "edit",
                )
            }
            "mcpToolCall" => {
                let tool = i["tool"].as_str().unwrap_or("tool");
                let server = i["server"].as_str().unwrap_or("");
                name = match server {
                    "ovs" => format!("mcp__ovs__{tool}"),
                    s => format!("{s}: {tool}"),
                };
                (name.clone(), Some(name.as_str()), "other")
            }
            "dynamicToolCall" => (i["tool"].as_str().unwrap_or("Tool").into(), None, "other"),
            "webSearch" => (
                one_line(
                    &format!("Search the web for {}", i["query"].as_str().unwrap_or("")),
                    300,
                ),
                None,
                "fetch",
            ),
            "imageView" => ("Look at a picture".into(), None, "read"),
            "collabAgentToolCall" => {
                if i["tool"] != "spawnAgent" {
                    return None;
                }
                for t in i["receiverThreadIds"].as_array().into_iter().flatten() {
                    if let Some(t) = t.as_str() {
                        self.children.insert(t.to_string(), id.to_string());
                    }
                }
                let task = i["prompt"].as_str().unwrap_or("Subagent");
                (one_line(task, 120), Some("Agent"), "think")
            }
            _ => return None,
        };
        if main {
            self.after_text = false;
        }
        let status = match i["status"].as_str() {
            Some("failed" | "declined" | "interrupted") => "failed",
            Some("completed") => "completed",
            _ if done => "completed",
            _ => "in_progress",
        };
        Some(Event::Tool(ToolStep {
            id: id.into(),
            title: Some(title),
            name: name.map(str::to_string),
            kind: Some(sort.into()),
            status: Some(status.into()),
            parent,
        }))
    }

    fn turn_completed(&mut self, t: &Value) -> Step {
        if !self.in_turn {
            return Step::default();
        }
        self.in_turn = false;
        self.turn = None;
        self.after_text = false;
        self.streamed.clear();
        let stopping = std::mem::take(&mut self.stopping);
        let before = self.error.take();
        if t["status"] != "failed" {
            let stopped = stopping || t["status"] == "interrupted";
            return Step::event(Event::TurnEnded { stopped });
        }
        let (why, auth) = error_of(&t["error"])
            .or(before)
            .unwrap_or_else(|| ("Codex stopped with an error.".into(), false));
        Step::event(if auth {
            Event::SignedOut
        } else {
            Event::Failed(why)
        })
    }

    fn notification(&mut self, method: &str, p: &Value) -> Step {
        let main = self.thread.is_some() && p["threadId"].as_str() == self.thread.as_deref();
        let words = |k: &str| {
            p[k].as_str()
                .filter(|t| !t.is_empty() && main)
                .map(str::to_string)
        };
        let event = match method {
            "item/agentMessage/delta" => words("delta").map(|t| {
                if let Some(id) = p["itemId"].as_str() {
                    self.streamed.insert(id.to_string());
                }
                Event::Text(t)
            }),
            "item/reasoning/summaryTextDelta" => words("delta").map(Event::Thought),
            "item/reasoning/summaryPartAdded" => (main && p["summaryIndex"].as_u64() > Some(0))
                .then(|| Event::Thought("\n\n".into())),
            "item/started" => self.item(p, false),
            "item/completed" => self.item(p, true),
            "turn/started" if main && self.in_turn => {
                return p["turn"]["id"]
                    .as_str()
                    .map_or_else(Step::default, |id| self.turn_started(id));
            }
            "turn/completed" if main => return self.turn_completed(&p["turn"]),
            "error" if main && p["willRetry"] != true => {
                self.error = error_of(&p["error"]);
                None
            }
            "serverRequest/resolved" => {
                let gone = self
                    .questions
                    .iter()
                    .find(|(_, (id, _))| *id == p["requestId"])
                    .map(|(k, _)| *k);
                gone.map(|k| {
                    self.questions.remove(&k);
                    Event::AskGone(k)
                })
            }
            "account/login/completed" => {
                let ours = p["loginId"].is_null() || p["loginId"].as_str() == self.login.as_deref();
                if self.login.is_none() || !ours {
                    return Step::default();
                }
                self.login = None;
                if p["success"] == true {
                    return Step {
                        send: self.go(),
                        events: Vec::new(),
                    };
                }
                let why = p["error"].as_str().unwrap_or("The sign-in did not finish.");
                Some(Event::SignInFailed(why.into()))
            }
            _ => None,
        };
        Step {
            send: Vec::new(),
            events: event.into_iter().collect(),
        }
    }

    /// Signed in: the thread starts, or (signed out in the middle) is taken up again, which says ready.
    fn go(&mut self) -> Vec<Value> {
        // Another account may have other models.
        self.models = None;
        self.begin()
    }
}

impl Link for CodexLink {
    fn open(&mut self) -> Vec<Value> {
        self.next += 1;
        self.asked.insert(self.next, Asked::Initialize);
        vec![initialize(self.next)]
    }

    fn receive(&mut self, m: &Value) -> Step {
        match (m["method"].as_str(), m.get("id").filter(|i| !i.is_null())) {
            (Some(method), Some(id)) => self.question(id, method, &m["params"]),
            (Some(method), None) => self.notification(method, &m["params"]),
            (None, Some(id)) => match id.as_u64().and_then(|i| self.asked.remove(&i)) {
                Some(what) => self.reply(what, m),
                None => Step::default(),
            },
            (None, None) => Step::default(),
        }
    }

    fn prompt(&mut self, text: &str) -> Vec<Value> {
        self.in_turn = true;
        self.stopping = false;
        self.turn = None;
        self.error = None;
        self.after_text = false;
        let mut p = std::mem::take(&mut self.change);
        p.insert(
            "threadId".into(),
            json!(self.thread.clone().unwrap_or_default()),
        );
        p.insert(
            "input".into(),
            json!([{ "type": "text", "text": text, "text_elements": [] }]),
        );
        vec![self.request(Asked::Turn, "turn/start", Value::Object(p))]
    }

    fn stop(&mut self) -> Vec<Value> {
        if !self.in_turn {
            return Vec::new();
        }
        self.stopping = true;
        self.interrupt()
    }

    fn answer(&mut self, ask: u64, option: Option<&str>) -> Vec<Value> {
        let Some((id, q)) = self.questions.remove(&ask) else {
            return Vec::new();
        };
        let once = option == Some(ALLOW_ONCE);
        let always = option == Some(ALLOW_ALWAYS);
        let result = match q {
            Question::Decision => json!({ "decision": if once {
                "accept"
            } else if always {
                "acceptForSession"
            } else {
                "decline"
            } }),
            Question::Tool { always: offered } => {
                if once {
                    json!({ "action": "accept", "content": {}, "_meta": null })
                } else if always && offered {
                    json!({ "action": "accept", "content": {}, "_meta": { "persist": "session" } })
                } else {
                    json!({ "action": "decline", "content": null, "_meta": null })
                }
            }
            Question::Permissions(p) => json!({
                "permissions": if once { p } else { json!({}) },
                "scope": "turn",
            }),
        };
        vec![json!({ "id": id, "result": result })]
    }

    fn sign_in_methods(&self) -> Vec<AuthMethodInfo> {
        let m = |id: &str, name: &str| AuthMethodInfo {
            id: id.into(),
            name: name.into(),
            description: None,
            kind: AuthKind::Agent,
        };
        if self.by_key {
            return vec![AuthMethodInfo {
                kind: AuthKind::ApiKey {
                    provider: "openai".into(),
                },
                ..m("api-key", "API key")
            }];
        }
        vec![m(CHATGPT, "ChatGPT"), m(DEVICE, "Device code")]
    }

    fn sign_in(&mut self, method: &str) -> SignIn {
        let kind = match method {
            CHATGPT => "chatgpt",
            DEVICE => "chatgptDeviceCode",
            _ => return SignIn::No("Save your API key to sign in with it.".into()),
        };
        let mut send = Vec::new();
        // One sign-in at a time: another way was chosen meanwhile.
        if let Some(old) = self.login.take() {
            let cancel = json!({ "loginId": old });
            send.push(self.request(Asked::Other, "account/login/cancel", cancel));
        }
        send.push(self.request(Asked::Login, "account/login/start", json!({ "type": kind })));
        SignIn::Asked(send)
    }

    fn signed_in(&mut self) -> SignedIn {
        SignedIn::Go(Step {
            send: self.go(),
            events: Vec::new(),
        })
    }
}

/// An error in words, and whether it is for want of a sign-in.
fn error_of(e: &Value) -> Option<(String, bool)> {
    let why = e["message"].as_str()?.to_string();
    Some((why, e["codexErrorInfo"] == "unauthorized"))
}

/// The tool a tool-server question is about: Codex names it in the question's data, else in its sentence.
fn tool_asked_about(p: &Value) -> Option<String> {
    if let Some(t) = p["_meta"]["tool_name"].as_str() {
        return Some(t.to_string());
    }
    let m = p["message"].as_str()?;
    let (_, after) = m.split_once("run tool \"")?;
    after.split_once('"').map(|(t, _)| t.to_string())
}

/// An https page of OpenAI's (openai.com, chatgpt.com).
fn is_openai_page(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    url.chars().all(|c| c.is_ascii_graphic())
        && ["openai.com", "chatgpt.com"].iter().any(|d| {
            host == *d
                || host
                    .strip_suffix(d)
                    .is_some_and(|h| h.ends_with('.') && !h.contains(['@', ':', '\\']))
        })
}
