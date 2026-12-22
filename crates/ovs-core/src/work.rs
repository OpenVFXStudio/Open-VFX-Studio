//! What closing OVS now would stop (`GET /api/work`; spec: closing and notifications): each running or waiting piece
//! of work with how far it is and what becomes of it. The desktop shell asks before it closes, and closes "when done"
//! once this is empty. The one place that knows what a clean close does to each kind ([`fate`]); the studio and the
//! shell only put it into words.
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::Value;

use crate::agent_work::Editing;
use crate::chat::{ChatState, Owner};
use crate::errors::ApiResult;
use crate::jobs::{Job, JobState};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/work", get(read))
}

/// What a clean close does to a piece of work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Fate {
    /// A render: its finished part stays in the project's cache, and OVS offers to go on when the project opens
    /// (render_journal.rs `closing`, recovery.rs).
    GoesOn,
    /// Made again from the start (a generation, a mask, a pipeline): nothing of it is kept.
    Lost,
    /// A model: the files that came down whole stay in the models folder, so installing it again fetches the rest.
    FilesKept,
    /// An add-on, a package, an agent making a model work: what it had fetched is removed; it starts over.
    StartsOver,
    /// ffmpeg: the core fetches it again by itself when it starts without one.
    ByItself,
    /// The in-app agent: it stops; the edits it made stay (its run is offered to keep or undo).
    AgentStops,
    /// An agent connected from outside: its edits stay too, and its own app goes on: it may open OVS again
    /// (`spawn_core::open_ovs`).
    AgentOutside,
    /// A chain: the steps that are done stay; the others are not made.
    RestNotMade,
}

/// Work nobody asked for by itself: files made ready for playback, and the player's own preview copies.
pub fn readies(kind: &str) -> bool {
    matches!(
        kind,
        "proxy"
            | "thumbs"
            | "thumbnail"
            | "waveform"
            | "speed-preview"
            | "vfx-preview"
            | "steady-preview"
    )
}

/// `None`: small work of the previews', done again when it is needed. It never holds OVS open and is never asked about.
pub fn fate(kind: &str) -> Option<Fate> {
    if readies(kind) {
        return None;
    }
    Some(match kind {
        "vfx-find" => return None,
        "render" => Fate::GoesOn,
        // The copies stay in the new folder, the models where they were: the move goes on from there.
        "install-model" | "move-models" => Fate::FilesKept,
        "install-addon" | "install-scene-package" | "agent-model" => Fate::StartsOver,
        "install" => Fate::ByItself,
        "chain" => Fate::RestNotMade,
        _ => Fate::Lost,
    })
}

/// Work a model does (a generation, a pipeline, a mask): it has the graphics card and most of its memory, often for long.
/// A render does not count: it needs the processor as well, which a proxy made there would take from it.
pub fn holds_the_card(kind: &str) -> bool {
    matches!(
        kind,
        "generate"
            | "pipeline"
            | "vfx-mask"
            | "vfx-remove"
            | "control-make"
            | "control-reference"
            | "clean-sound"
            | "follow"
    )
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Piece {
    /// The job's id; an agent's: `agent:<name>`; `save`: edits that could not be saved (saving.rs).
    pub id: String,
    /// The job's kind, `agent` or `save`.
    pub kind: String,
    /// What it works on, or the agent's name.
    pub name: Option<String>,
    /// The core's English line (for a kind without words of its own).
    pub label: String,
    pub waiting: bool,
    pub progress: f64,
    pub eta_sec: Option<f64>,
    pub fate: Fate,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Work {
    pub pieces: Vec<Piece>,
    /// How many questions wait for the user: an agent's permission, a model it wants to install, a recording it asks for.
    pub asks: usize,
    /// A recording runs or is being saved. The shell has its own question for it.
    pub recording: bool,
    /// The user pressed Stop: agents that ended did so because of it.
    pub stopped: bool,
    /// The in-app agent's last turn ended with an error, or it needs the user to sign in.
    pub agent_failed: bool,
    /// The work that failed since the core started: "close when done" stays open for one that is new.
    pub failed: Vec<Failed>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failed {
    pub id: String,
    pub kind: String,
    pub name: Option<String>,
    pub label: String,
}

/// The jobs closing would stop, in the queue's order; those a chain runs are the chain's.
pub fn job_pieces(jobs: &[Job]) -> Vec<Piece> {
    let of_chains: Vec<&str> = jobs
        .iter()
        .filter(|j| j.kind == "chain" && j.state.is_live())
        .filter_map(|j| j.result.as_ref()?["steps"].as_array())
        .flatten()
        .filter_map(|s| s["jobId"].as_str())
        .collect();
    jobs.iter()
        .filter(|j| j.state.is_live() && !of_chains.contains(&j.id.as_str()))
        .filter_map(|j| {
            // A chain keeps its own estimate (chains.rs), over all its steps.
            let chain = j.result.as_ref().and_then(|r| r["etaSec"].as_f64());
            Some(Piece {
                id: j.id.clone(),
                fate: fate(&j.kind)?,
                kind: j.kind.clone(),
                name: j.subject.clone(),
                label: j.label.clone(),
                waiting: j.state == JobState::Queued,
                progress: j.progress,
                eta_sec: if j.kind == "chain" { chain } else { j.eta_sec },
            })
        })
        .collect()
}

/// The agents at work: the in-app one while it has a turn, and those from outside that are connected and have a run
/// open. A run the in-app agent forgot to end, or whose app is gone, is nobody's work any more.
pub fn agent_pieces(
    in_app: Option<&str>,
    owner: Owner,
    editing: &[Editing],
    connected: &[String],
) -> Vec<Piece> {
    let piece = |name: &str, fate| Piece {
        id: format!("agent:{name}"),
        kind: "agent".into(),
        name: Some(name.to_string()),
        label: name.to_string(),
        waiting: false,
        progress: 0.0,
        eta_sec: None,
        fate,
    };
    let mut out: Vec<Piece> = in_app
        .map(|n| piece(n, Fate::AgentStops))
        .into_iter()
        .collect();
    if owner != Owner::InApp {
        for e in editing
            .iter()
            .filter(|e| e.side != Some(ovs_project::RunSide::InApp) && connected.contains(&e.actor))
        {
            let p = piece(&e.actor, Fate::AgentOutside);
            // Its subagents have runs of their own under its name.
            if !out.iter().any(|o| o.id == p.id) {
                out.push(p);
            }
        }
    }
    out
}

pub fn work_of(app: &AppState) -> Work {
    let chat = app.chat.status();
    let busy = matches!(chat.state, ChatState::Working)
        || (chat.state == ChatState::Starting && chat.queued > 0);
    let in_app = busy.then(|| chat.agent.clone().unwrap_or_else(|| "agent".into()));
    let connected: Vec<String> = app.agents.list().into_iter().map(|a| a.client).collect();
    let agents = app.svc.agent_work();
    let jobs = app.svc.jobs().list();
    let failed = jobs
        .iter()
        .filter(|j| j.state == JobState::Failed && fate(&j.kind).is_some())
        .map(|j| Failed {
            id: j.id.clone(),
            kind: j.kind.clone(),
            name: j.subject.clone(),
            label: j.label.clone(),
        })
        .collect();
    let mut pieces = job_pieces(&jobs);
    pieces.extend(agent_pieces(
        in_app.as_deref(),
        app.chat.control().owner,
        &agents.editing,
        &connected,
    ));
    // Edits that could not be written are only in memory: "when done" waits until they are saved.
    if app.svc.saved().save_problem.is_some() {
        pieces.push(Piece {
            id: "save".into(),
            kind: "save".into(),
            name: None,
            label: "Edits not saved yet".into(),
            waiting: true,
            progress: 0.0,
            eta_sec: None,
            fate: Fate::Lost,
        });
    }
    let recording = app.recording.current();
    let phase = recording["recording"]["phase"].as_str().unwrap_or("done");
    Work {
        pieces,
        asks: app.chat.asks()
            + crate::models::store::approvals(&app.models).len()
            + usize::from(phase == "asking"),
        recording: !matches!(phase, "asking" | "done" | "failed" | "refused"),
        stopped: agents.stopped.is_some(),
        agent_failed: matches!(chat.state, ChatState::Error | ChatState::NeedsSignIn),
        failed,
    }
}

async fn read(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(serde_json::json!(work_of(&app))))
}
