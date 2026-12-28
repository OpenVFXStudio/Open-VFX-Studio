//! One agent session: finds and starts the agent's program in the project's folder, runs its [`Link`] and reports
//! everything to the [`ChatHub`]. Ends when the hub cancels `kill`, or the agent fails.
//!
//! A session can take several processes: one that could not go on with the old conversation, or that was signed out, is
//! followed by a new one.
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::lines::JsonLines;
use super::program::{Maker, Problem, Program, open_page};
use super::{
    Event, Link, Open, SignIn, SignedIn, Step, ToolServer, acp, antigravity, claude, codex,
    one_line,
};
use crate::chat::{AGENT_DESK, AgentProblem, AuthMethodInfo, ChatDeps, ChatHub, Cmd, PromptOrigin};
use crate::mcp_launch::{McpLaunchOpts, mcp_launch_command_with};
use crate::process::{
    BoxRead, BoxWrite, Ended, SpawnSpec, Spawned, Stream, run_to_end, spawn_with,
};
use crate::settings::{AgentChoice, ClaudeAuth, Settings, load_settings};

/// What the in-app agent is told before anything else (added to its own system prompt): it works inside OVS, so what the
/// user asks for goes into their project with the `ovs` tools; then OVS's whole guide for agents.
pub const IN_APP_GUIDE: &str = concat!(
    "You are the agent inside Open VFX Studio (OVS), a video editor. The user talks to you from OVS about the video \
     project open there. Everything they ask you to make or change for the video (motion graphics, titles, \
     animations, captions, cuts, effects) you make in that project with the `ovs` MCP tools, so it appears on their \
     timeline. An animation can be code (a scene: `write_scene`, `add_scene`, then `get_frame`) or a clip from a \
     video model (`generate`), or both: take the one the user's words or the project's style say, else ask the \
     user which (the guide below, An animation: code or a video model). Do not make it as a web page, an artifact, or a file somewhere else, unless \
     the user asks for exactly that. OVS's guide for agents follows.\n\n",
    include_str!("../../../../playbooks/AGENTS.md")
);

/// A stop the agent does not answer within this ends its process.
const STOP_WAIT: Duration = Duration::from_secs(20);
/// New processes in a row without one getting ready.
const RESTARTS: u32 = 3;

/// Why a session failed, for the person.
struct Failure {
    message: String,
    problem: Option<AgentProblem>,
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure {
            message,
            problem: None,
        }
    }
}

enum End {
    /// The hub ended the session.
    Stopped,
    /// A new process is to go on.
    Again,
}

/// Runs session `generation` to its end and reports how it ended.
pub(crate) async fn run(
    hub: Arc<ChatHub>,
    generation: u64,
    dir: PathBuf,
    mut cmd: mpsc::UnboundedReceiver<Cmd>,
    kill: CancellationToken,
) {
    let res = processes(&hub, generation, &dir, &mut cmd, &kill).await;
    if kill.is_cancelled() {
        return;
    }
    let f = match res {
        Ok(()) => Failure::from("The agent stopped.".to_string()),
        Err(f) => f,
    };
    hub.session_failed(generation, f.message, f.problem);
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

async fn processes(
    hub: &Arc<ChatHub>,
    generation: u64,
    dir: &Path,
    cmd: &mut mpsc::UnboundedReceiver<Cmd>,
    kill: &CancellationToken,
) -> Result<(), Failure> {
    let home = hub.deps().home.clone();
    let settings = blocking(move || load_settings(&home)).await?;
    let label = ChatHub::agent_name(&settings);
    hub.set_agent(generation, &label);
    hub.set_session_agent(generation, settings.agent);
    // The memory another agent made is of no use to this one: the conversation goes as text.
    if hub.resume_id(generation).is_some() && hub.other_agent(generation) {
        hub.without_memory(generation);
    }
    let mut without_ready = 0;
    loop {
        let mut talk = Talk::new(hub, generation, dir, &settings, &label, kill);
        let end = talk.process(cmd).await;
        without_ready = if talk.was_ready { 0 } else { without_ready + 1 };
        match end? {
            End::Stopped => return Ok(()),
            End::Again if without_ready > RESTARTS => {
                return Err(format!("{label} did not get ready.").into());
            }
            End::Again => {}
        }
    }
}

/// How the agent's program is started.
struct Launch {
    maker: Option<Maker>,
    program: OsString,
    args: Vec<OsString>,
    set: Vec<(OsString, OsString)>,
    lose: Vec<OsString>,
    /// Holds the checked file until the program has started.
    held: Option<Program>,
    /// The folder the process starts in, when it is not the project's.
    start_in: Option<PathBuf>,
}

impl Launch {
    fn spec(&self, args: Vec<OsString>, cwd: &Path) -> SpawnSpec {
        let mut spec = SpawnSpec::new(self.program.clone()).args(args).cwd(cwd);
        spec.env = self.set.clone();
        spec.env_remove = self.lose.clone();
        spec
    }
}

/// One process of a session.
struct Talk<'a> {
    hub: &'a Arc<ChatHub>,
    generation: u64,
    dir: &'a Path,
    settings: &'a Settings,
    label: &'a str,
    kill: &'a CancellationToken,
    /// To the program.
    out: mpsc::UnboundedSender<Value>,
    /// The hub's ids of the open questions.
    asks: HashMap<u64, String>,
    answers: mpsc::UnboundedSender<(u64, Option<String>)>,
    /// The end of a sign-in command.
    logins: mpsc::UnboundedSender<(u64, Result<(), String>)>,
    login: Option<(u64, CancellationToken)>,
    login_count: u64,
    ready: bool,
    was_ready: bool,
    in_turn: bool,
    stop_by: Option<Instant>,
}

impl<'a> Talk<'a> {
    fn new(
        hub: &'a Arc<ChatHub>,
        generation: u64,
        dir: &'a Path,
        settings: &'a Settings,
        label: &'a str,
        kill: &'a CancellationToken,
    ) -> Talk<'a> {
        // Real channels are put in when the program runs.
        Talk {
            hub,
            generation,
            dir,
            settings,
            label,
            kill,
            out: mpsc::unbounded_channel().0,
            asks: HashMap::new(),
            answers: mpsc::unbounded_channel().0,
            logins: mpsc::unbounded_channel().0,
            login: None,
            login_count: 0,
            ready: false,
            was_ready: false,
            in_turn: false,
            stop_by: None,
        }
    }

    fn deps(&self) -> &'a ChatDeps {
        self.hub.deps()
    }

    /// The maker's program, checked.
    async fn find(&self, maker: Maker) -> Result<Program, Failure> {
        let programs = self.deps().programs.clone();
        blocking(move || programs.find(maker))
            .await?
            .map_err(|p| Failure {
                message: p.sentence(maker),
                problem: Some(AgentProblem::new(maker, &p)),
            })
    }

    async fn process(&mut self, cmd: &mut mpsc::UnboundedReceiver<Cmd>) -> Result<End, Failure> {
        let (mut launch, mut link) = match self.make_ready().await? {
            Ok(x) => x,
            Err(methods) => return Ok(self.wait_for_key(methods, cmd).await),
        };
        if self.kill.is_cancelled() {
            return Ok(End::Stopped);
        }
        let label = self.label;
        let args = std::mem::take(&mut launch.args);
        let start_in = launch.start_in.take();
        let spec = launch
            .spec(args, start_in.as_deref().unwrap_or(self.dir))
            .stdin_piped();
        let sp = spawn_with(self.deps().spawner.clone(), spec)
            .await
            .map_err(|e| format!("Could not start {label}: {e}"))?;
        // Started: the file may be updated again.
        launch.held = None;
        let Spawned {
            stdin,
            stdout,
            stderr,
            mut child,
        } = sp;
        let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
            let _ = child.kill_tree().await;
            return Err(format!("Could not start {label}: no pipes").into());
        };
        let (out, to_write) = mpsc::unbounded_channel();
        self.out = out;
        let writer = tokio::spawn(write_lines(stdin, to_write));
        let (got, incoming) = mpsc::channel(64);
        let reader = tokio::spawn(read_messages(stdout, got, label.to_string()));
        let last = Arc::new(Mutex::new(String::new()));
        let pump = stderr.map(|s| tokio::spawn(keep_last_line(s, last.clone())));

        // A stop ends it wherever it is.
        let kill = self.kill;
        let end = tokio::select! {
            r = self.talk(link.as_mut(), &launch, incoming, cmd) => r,
            () = kill.cancelled() => Ok(Some(End::Stopped)),
        };
        if let Some((_, k)) = self.login.take() {
            k.cancel();
        }
        // The whole tree: the agent's own children (its `ovs mcp`) would outlive it on Windows.
        let _ = child.kill_tree().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        writer.abort();
        reader.abort();
        if let Some(p) = pump {
            let _ = tokio::time::timeout(Duration::from_secs(1), p).await;
        }
        match end {
            Ok(Some(end)) => Ok(end),
            Err(message) => Err(message.into()),
            // It went away without a word: its last line on stderr is the best there is.
            Ok(None) => {
                let last = last.lock().unwrap_or_else(|p| p.into_inner()).clone();
                Err(if last.is_empty() {
                    "The agent stopped.".to_string()
                } else {
                    last
                }
                .into())
            }
        }
    }

    /// The program, its environment and its language. `Err` inside: a key is chosen but none is stored, so nothing starts
    /// (the plan is never used in its place).
    async fn make_ready(
        &self,
    ) -> Result<Result<(Launch, Box<dyn Link>), Vec<AuthMethodInfo>>, Failure> {
        let deps = self.deps();
        let mut open = Open {
            dir: self.dir.to_path_buf(),
            resume: self.hub.resume_id(self.generation),
            guide: guide(self.settings.developer_mode).await?,
            model: self.settings.model_of(self.settings.agent).cloned(),
            effort: self.settings.effort_of(self.settings.agent).cloned(),
            tools: tool_server(&deps.home, &deps.mcp)?,
        };
        let secrets = deps.secrets.clone();
        match self.settings.agent {
            AgentChoice::Claude => {
                let by_key = self.settings.claude_auth == ClaudeAuth::ApiKey;
                // On the plan a stored key is not even read.
                let key = match by_key {
                    true => blocking(move || secrets.get("anthropic")).await?,
                    false => None,
                };
                if by_key && key.is_none() {
                    return Ok(Err(claude::methods(true)));
                }
                let program = self.find(Maker::Claude).await?;
                let file = deps.home.join("agent-guide.md");
                let (f, text) = (file.clone(), open.guide.clone());
                blocking(move || match std::fs::read_to_string(&f) {
                    Ok(old) if old == text => Ok(()),
                    _ => ovs_disk::write_whole(&f, &text),
                })
                .await?
                .map_err(|e| format!("Could not write {}: {e}", file.display()))?;
                let (mut set, lose) = claude::env(key.as_deref());
                set.extend(claude::WAITS.map(|(k, v)| (k.into(), v.into())));
                set.push((claude::NO_GIT.0.into(), claude::NO_GIT.1.into()));
                if program.source == super::program::Source::DesktopApp {
                    // The app keeps its copy up to date itself.
                    set.push(("DISABLE_AUTOUPDATER".into(), "1".into()));
                }
                let link = claude::ClaudeLink::new(open.resume.is_some(), by_key)
                    .recommend(open.model.is_none());
                let args = claude::args(&open, &file);
                Ok(Ok((
                    launch(Maker::Claude, program, args, set, lose),
                    Box::new(link),
                )))
            }
            AgentChoice::Codex => {
                let key = blocking(move || secrets.get("openai")).await?;
                let program = self.find(Maker::Codex).await?;
                let (set, lose) = codex::env(key.as_deref());
                let args = codex::args(&open.dir);
                let own = blocking(|| {
                    crate::claude_connect::agents_home_from_env()
                        .or_else(std::env::home_dir)
                        .and_then(|h| crate::codex_connect::own_timeout_sec(&h))
                })
                .await?;
                let link = codex::CodexLink::new(open, key.is_some()).tool_timeout(own);
                let mut launch = launch(Maker::Codex, program, args, set, lose);
                // It is told the project's folder in its own language (see `codex::args`).
                launch.start_in = Some(deps.home.clone());
                Ok(Ok((launch, Box::new(link))))
            }
            AgentChoice::Antigravity => {
                let program = self.find(Maker::Antigravity).await?;
                // Never the project's folder: see `antigravity.rs`.
                let own = deps.home.join(AGENT_DESK);
                let project = (open.dir != own).then_some(open.dir.as_path());
                open.guide += &antigravity::note(project);
                open.dir = own.clone();
                let make = own.clone();
                blocking(move || std::fs::create_dir_all(make))
                    .await?
                    .map_err(|e| format!("Could not make {}: {e}", own.display()))?;
                let (set, lose) = antigravity::env();
                let mut launch =
                    launch(Maker::Antigravity, program, antigravity::args(), set, lose);
                launch.start_in = Some(own);
                Ok(Ok((
                    launch,
                    Box::new(acp::AcpLink::new(open).antigravity()),
                )))
            }
            AgentChoice::Custom => {
                let line = self.settings.custom_command.as_deref().unwrap_or("");
                let mut parts = crate::agents::split_command(line).into_iter();
                let program = parts
                    .next()
                    .ok_or_else(|| "The other agent has no start command yet.".to_string())?;
                let launch = Launch {
                    maker: None,
                    program: program.into(),
                    args: parts.map(OsString::from).collect(),
                    set: Vec::new(),
                    lose: Vec::new(),
                    held: None,
                    start_in: None,
                };
                Ok(Ok((launch, Box::new(acp::AcpLink::new(open)))))
            }
        }
    }

    /// Nothing starts until a key is saved, which restarts the session.
    async fn wait_for_key(
        &self,
        methods: Vec<AuthMethodInfo>,
        cmd: &mut mpsc::UnboundedReceiver<Cmd>,
    ) -> End {
        self.hub
            .needs_sign_in(self.generation, methods.clone(), None);
        loop {
            let c = tokio::select! {
                c = cmd.recv() => c,
                () = self.kill.cancelled() => None,
            };
            match c {
                None => return End::Stopped,
                Some(Cmd::Cancel) => {}
                Some(Cmd::SignIn(_)) => {
                    let why = "Save your API key to sign in with it.".to_string();
                    self.hub
                        .needs_sign_in(self.generation, methods.clone(), Some(why));
                }
            }
        }
    }

    /// Until the process is done with. `Ok(None)`: the program closed its output and said nothing about it.
    async fn talk(
        &mut self,
        link: &mut dyn Link,
        launch: &Launch,
        mut incoming: mpsc::Receiver<Value>,
        cmd: &mut mpsc::UnboundedReceiver<Cmd>,
    ) -> Result<Option<End>, String> {
        let (answers, mut answered) = mpsc::unbounded_channel();
        let (logins, mut logged_in) = mpsc::unbounded_channel();
        self.answers = answers;
        self.logins = logins;
        self.send(link.open());
        loop {
            if self.ready
                && !self.in_turn
                && let Some(q) = self.hub.take_prompt(self.generation)
            {
                let text = match q.origin {
                    // Typed messages carry the open comments; Send to agent already says what to do.
                    PromptOrigin::User => self.hub.attach_comments(self.generation, &q.text),
                    PromptOrigin::Comments { .. } => q.text,
                };
                // A conversation the agent has no memory of goes along once, ahead of the message.
                let before = self.hub.take_handoff(self.generation).unwrap_or_default();
                self.in_turn = true;
                self.send(link.prompt(&format!("{before}{text}")));
            }
            let deadline = self.stop_by.unwrap_or_else(Instant::now);
            tokio::select! {
                m = incoming.recv() => {
                    let closed = m.is_none();
                    let step = match m {
                        Some(m) => link.receive(&m),
                        None => Step { send: Vec::new(), events: link.closed() },
                    };
                    if let Some(end) = self.take(link, step).await? {
                        return Ok(Some(end));
                    }
                    if closed {
                        return Ok(None);
                    }
                }
                Some((ask, option)) = answered.recv() => {
                    self.asks.remove(&ask);
                    self.send(link.answer(ask, option.as_deref()));
                }
                c = cmd.recv() => match c {
                    None => return Ok(Some(End::Stopped)),
                    Some(Cmd::Cancel) => {
                        if self.in_turn {
                            self.send(link.stop());
                            self.stop_by.get_or_insert(Instant::now() + STOP_WAIT);
                        }
                    }
                    Some(Cmd::SignIn(id)) => self.sign_in(link, launch, &id).await,
                },
                Some((n, end)) = logged_in.recv() => {
                    if self.login.as_ref().is_none_or(|(now, _)| *now != n) {
                        continue; // another sign-in was chosen meanwhile
                    }
                    self.login = None;
                    match end {
                        Err(why) => self.signed_out(link, Some(why)),
                        Ok(()) => match link.signed_in() {
                            SignedIn::Restart => return Ok(Some(End::Again)),
                            SignedIn::Go(step) => {
                                if let Some(end) = self.take(link, step).await? {
                                    return Ok(Some(end));
                                }
                            }
                        },
                    }
                }
                () = self.hub.wake().notified(), if self.ready && !self.in_turn => {}
                () = tokio::time::sleep_until(deadline), if self.stop_by.is_some() => {
                    // It does not stop: the turn is over for the person, and so is this process.
                    self.hub.end_turn(self.generation, true);
                    return Ok(Some(End::Again));
                }
            }
        }
    }

    fn send(&self, messages: Vec<Value>) {
        for m in messages {
            let _ = self.out.send(m);
        }
    }

    /// Sends a step's messages and reports its events. `Some`: this process is done with.
    async fn take(&mut self, link: &mut dyn Link, step: Step) -> Result<Option<End>, String> {
        let (hub, generation) = (self.hub, self.generation);
        self.send(step.send);
        for e in step.events {
            match e {
                Event::Ready => {
                    self.ready = true;
                    if !std::mem::replace(&mut self.was_ready, true)
                        && self.settings.agent != AgentChoice::Custom
                    {
                        let home = self.deps().home.clone();
                        tokio::task::spawn_blocking(move || remove_old_adapters(&home));
                    }
                    hub.ready(generation);
                }
                Event::Session(id) => hub.session_started(generation, id),
                Event::Model(name) => hub.set_model(generation, name),
                Event::NoMemory => hub.without_memory(generation),
                Event::Restart => return Ok(Some(End::Again)),
                Event::SignedOut => {
                    self.ready = false;
                    self.turn_over();
                    hub.requeue_turn(generation);
                    self.signed_out(link, None);
                }
                Event::SignInFailed(why) => self.signed_out(link, Some(why)),
                Event::OpenPage(url) => self.open(&url).await,
                Event::Code { page, code } => hub.notice(
                    generation,
                    format!("To sign in, open {page} and enter the code {code}."),
                ),
                Event::Text(_) | Event::Thought(_) | Event::Tool(_) => hub.on_event(generation, e),
                Event::Ask(ask) => {
                    let own = match &ask.reads {
                        Some(path) => self.in_open_project(path.clone()).await,
                        None => false,
                    };
                    let allow = acp::allowing(&ask.options).filter(|_| {
                        own || (ask.ovs_tool && self.settings.auto_approve_ovs_tools)
                    });
                    if let Some(o) = allow {
                        self.send(link.answer(ask.id, Some(&o.id)));
                        continue;
                    }
                    let id = ask.id;
                    match hub.ask_permission(generation, ask.title, ask.options) {
                        None => self.send(link.answer(id, None)),
                        Some((request, answer)) => {
                            self.asks.insert(id, request);
                            let answers = self.answers.clone();
                            // No answer (the question went away with the turn) is a no.
                            tokio::spawn(async move {
                                let _ = answers.send((id, answer.await.ok().flatten()));
                            });
                        }
                    }
                }
                Event::AskGone(id) => {
                    if let Some(request) = self.asks.remove(&id) {
                        hub.withdraw_permission(generation, &request);
                    }
                }
                Event::TurnEnded { stopped } => {
                    self.turn_over();
                    hub.end_turn(generation, stopped);
                }
                Event::Failed(why) => return Err(why),
            }
        }
        Ok(None)
    }

    /// The project open now, not the folder the agent was started in: from the home screen it works in OVS's own, and the
    /// project it makes there would be a strange place to it.
    async fn in_open_project(&self, path: PathBuf) -> bool {
        let Some(project) = self.deps().svc.dir() else {
            return false;
        };
        blocking(move || super::in_project(&path, &project))
            .await
            .unwrap_or(false)
    }

    fn turn_over(&mut self) {
        self.in_turn = false;
        self.stop_by = None;
    }

    fn signed_out(&self, link: &dyn Link, why: Option<String>) {
        self.hub
            .needs_sign_in(self.generation, link.sign_in_methods(), why);
    }

    async fn open(&self, url: &str) {
        let opened = spawn_with(self.deps().spawner.clone(), open_page(url)).await;
        let text = match opened {
            Ok(sp) => {
                // It hands the page to the browser and ends by itself.
                tokio::spawn(async move {
                    let _ = run_to_end(sp, &CancellationToken::new(), |_, _| {}).await;
                });
                "Sign in on the page that opened in your browser.".to_string()
            }
            Err(_) => format!("To sign in, open {url}"),
        };
        self.hub.notice(self.generation, text);
    }

    /// Starts the chosen sign-in; one that still waits for the browser is given up.
    async fn sign_in(&mut self, link: &mut dyn Link, launch: &Launch, id: &str) {
        if self.ready {
            return;
        }
        if let Some((_, k)) = self.login.take() {
            k.cancel();
        }
        let (program, args) = match link.sign_in(id) {
            SignIn::Asked(messages) => return self.send(messages),
            SignIn::No(why) => return self.signed_out(link, Some(why)),
            SignIn::Run { program, args } => (program, args),
        };
        let mut held = None;
        let spec = match program {
            Some(p) => SpawnSpec::new(p).args(args),
            None => {
                // The same program again, checked again.
                let mut l = Launch {
                    maker: launch.maker,
                    program: launch.program.clone(),
                    args: Vec::new(),
                    set: launch.set.clone(),
                    lose: launch.lose.clone(),
                    held: None,
                    start_in: None,
                };
                if let Some(maker) = launch.maker {
                    match self.find(maker).await {
                        Ok(p) => {
                            l.program = p.path.clone().into();
                            held = Some(p);
                        }
                        Err(f) => return self.signed_out(link, Some(f.message)),
                    }
                }
                l.spec(args, &self.deps().home)
            }
        };
        self.login_count += 1;
        let n = self.login_count;
        let kill = self.kill.child_token();
        self.login = Some((n, kill.clone()));
        let (spawner, logins) = (self.deps().spawner.clone(), self.logins.clone());
        tokio::spawn(async move {
            let started = spawn_with(spawner, spec).await;
            drop(held);
            let end = match started {
                Ok(sp) => run_login(sp, &kill).await,
                Err(e) => Err(format!("Could not start the sign-in: {e}")),
            };
            let _ = logins.send((n, end));
        });
    }
}

fn launch(
    maker: Maker,
    program: Program,
    args: Vec<OsString>,
    set: Vec<(OsString, OsString)>,
    lose: Vec<OsString>,
) -> Launch {
    Launch {
        maker: Some(maker),
        program: program.path.clone().into(),
        args,
        set,
        lose,
        held: Some(program),
        start_in: None,
    }
}

/// OVS's guide, plus the developer-mode note when the user develops OVS itself.
async fn guide(developer: bool) -> Result<String, String> {
    if !developer {
        return Ok(IN_APP_GUIDE.to_string());
    }
    blocking(|| {
        let note = crate::dev::agent_guidance(crate::dev::source_dir().as_deref());
        format!("{IN_APP_GUIDE}\n\n{note}")
    })
    .await
}

/// The tools of every session: `ovs mcp`, finding this core through `OVS_HOME`.
fn tool_server(home: &Path, opts: &McpLaunchOpts) -> Result<ToolServer, String> {
    let l =
        mcp_launch_command_with(opts).map_err(|e| format!("cannot locate the ovs binary: {e}"))?;
    // OVS_MCP_IN_APP: this tool server edits as the agent in OVS (one editor at a time, see chat::Owner).
    let mut env = vec![
        ("OVS_HOME".to_string(), home.to_string_lossy().into_owned()),
        ("OVS_MCP_IN_APP".to_string(), "1".to_string()),
    ];
    env.extend(l.env.into_iter().flatten());
    Ok(ToolServer {
        command: l.command,
        args: l.args,
        env,
    })
}

async fn write_lines(mut to: BoxWrite, mut messages: mpsc::UnboundedReceiver<Value>) {
    while let Some(m) = messages.recv().await {
        let mut line = m.to_string();
        line.push('\n');
        if to.write_all(line.as_bytes()).await.is_err() || to.flush().await.is_err() {
            return; // it is gone; its closed output tells
        }
    }
}

async fn read_messages(from: BoxRead, to: mpsc::Sender<Value>, label: String) {
    let mut lines = JsonLines::new(from);
    while let Some(m) = lines.next().await {
        if to.send(m).await.is_err() {
            break;
        }
    }
    if lines.skipped() > 0 {
        eprintln!(
            "ovs core: skipped {} unreadable lines from {label}",
            lines.skipped()
        );
    }
}

/// Keeps the last line that says something, cut to a sensible length; the rest is thrown away as it comes.
async fn keep_last_line(mut from: BoxRead, last: Arc<Mutex<String>>) {
    const LONGEST: usize = 4096;
    let keep = |line: &mut Vec<u8>| {
        let text = one_line(&String::from_utf8_lossy(line), 600);
        if !text.is_empty() {
            *last.lock().unwrap_or_else(|p| p.into_inner()) = text;
        }
        line.clear();
    };
    let mut line = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n @ 1..) = from.read(&mut buf).await {
        for b in &buf[..n] {
            match b {
                b'\n' => keep(&mut line),
                b if line.len() < LONGEST => line.push(*b),
                _ => {}
            }
        }
    }
    keep(&mut line);
}

/// Runs a sign-in command (it opens the browser) to its end.
async fn run_login(sp: Spawned, kill: &CancellationToken) -> Result<(), String> {
    let mut last = String::new();
    let ended = run_to_end(sp, kill, |kind, line| {
        if kind == Stream::Stderr && !line.trim().is_empty() {
            last = one_line(&line, 600);
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    match ended {
        Ended::Exited(Some(0)) => Ok(()),
        Ended::Cancelled => Err("The sign-in was stopped.".into()),
        Ended::Exited(_) if !last.is_empty() => Err(last),
        Ended::Exited(_) => Err("The sign-in did not finish.".into()),
    }
}

/// Deletes the adapters an older OVS downloaded into `<home>/agents`, now that the agent runs without them. Moved aside
/// first: while a file in there is open the move fails and everything stays for the next time. What a running program
/// keeps from being deleted after the move goes the next time too. True: nothing is left.
pub fn remove_old_adapters(home: &Path) -> bool {
    const ASIDE: &str = "agents-removed-";
    let old = home.join("agents");
    let ours = old
        .join("node_modules")
        .join("@agentclientprotocol")
        .is_dir();
    if ours {
        let aside = home.join(format!("{ASIDE}{}", std::process::id()));
        // Not flushed: it is on its way to being deleted.
        if std::fs::rename(&old, &aside).is_err() {
            return false;
        }
    }
    let mut clean = true;
    for e in std::fs::read_dir(home).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(ASIDE) {
            clean &= std::fs::remove_dir_all(e.path()).is_ok();
        }
    }
    clean
}

/// Whether a found problem is one the person can mend by installing (for the window).
impl AgentProblem {
    pub fn new(maker: Maker, p: &Problem) -> AgentProblem {
        let (kind, refused) = match p {
            Problem::Missing => ("missing", None),
            Problem::Refused { reason, path } => ("refused", Some((*reason, path))),
            Problem::TooOld { .. } => ("tooOld", None),
        };
        AgentProblem {
            kind,
            reason: refused.map(|r| r.0),
            path: refused.map(|r| r.1.display().to_string()),
            agent: maker,
            install_url: p.page(maker),
        }
    }
}
