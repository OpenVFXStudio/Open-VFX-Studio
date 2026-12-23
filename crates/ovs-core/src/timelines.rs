//! The project's timelines (sequences): the list, the open one, and making, copying, renaming and deleting them (spec
//! Open-VFX-Studio-dev specs/2026-12-23-timelines.md).
//!
//! The open one is what everything works on that names none ([`ProjectService::open_sequence`]). It is what a person
//! looks at, not part of the video: kept in `cache/timeline.json`, outside the history and the project's revision.
use std::path::{Path, PathBuf};

use axum::extract::State as AxState;
use axum::routing::get;
use axum::{Json, Router};
use ovs_project::{Item, State, copy_sequence, empty_sequence};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::{ProjectService, default_actor};

pub fn router() -> Router<AppState> {
    Router::new().route("/api/timelines", get(list).post(change))
}

type J = ApiResult<Json<Value>>;

fn file(project: &Path) -> PathBuf {
    project.join("cache").join("timeline.json")
}

/// The timeline that was open when the project was last left, as its file says (it may be gone since).
pub fn remembered(project: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(file(project)).ok()?).ok()?;
    v["open"].as_str().map(str::to_string)
}

/// Best effort: a project that cannot remember its open timeline opens on the main one.
pub(crate) fn remember(project: &Path, id: &str) {
    let to = file(project);
    let _ = to.parent().map(std::fs::create_dir_all);
    // Not flushed: when it cannot be read back the project opens on its main timeline.
    let _ = std::fs::write(to, json!({ "open": id }).to_string());
}

/// Where timeline `id` lies in others: `(timeline, item)`.
fn uses(state: &State, id: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for s in state.sequences.values() {
        for it in s.tracks.iter().flat_map(|t| &t.items) {
            if matches!(it, Item::Sequence(q) if q.sequence == id) {
                out.push((s.id.clone(), it.id().to_string()));
            }
        }
    }
    out
}

/// Every timeline in the project's order, with where each lies in others (`usedIn`: once for every clip it is).
fn listed(svc: &ProjectService) -> ApiResult<Value> {
    let (_, state) = svc.require()?;
    let open = svc.open_sequence()?;
    let p = &state.project;
    let timelines: Vec<Value> = (p.sequence_ids.iter())
        .filter_map(|id| state.sequences.get(id))
        .map(|s| {
            let items = || s.tracks.iter().flat_map(|t| &t.items);
            let end = items().map(Item::end).max().unwrap_or(0);
            let mut v = json!({
                "id": s.id, "name": s.name, "lengthSec": (end as f64 / p.fps * 1000.0).round() / 1000.0,
                "clips": items().count(),
            });
            for (key, on) in [("open", s.id == open), ("main", s.id == p.main_sequence)] {
                if on {
                    v[key] = json!(true);
                }
            }
            let used = uses(&state, &s.id);
            if !used.is_empty() {
                v["usedIn"] = used.into_iter().map(|(t, i)| json!({ "timeline": t, "item": i })).collect();
            }
            v
        })
        .collect();
    Ok(json!({ "open": open, "timelines": timelines }))
}

async fn list(AxState(app): AxState<AppState>) -> J {
    Ok(Json(listed(&app.svc)?))
}

/// The timeline `asked` names, by its id or else by its name (when only one has it); without it the open one.
fn named(svc: &ProjectService, state: &State, asked: Option<String>) -> ApiResult<String> {
    let Some(asked) = asked.filter(|a| !a.is_empty()) else {
        return svc.open_sequence();
    };
    if state.sequences.contains_key(&asked) {
        return Ok(asked);
    }
    let want = asked.to_lowercase();
    let mut like = (state.sequences.values()).filter(|s| s.name.to_lowercase() == want);
    match (like.next(), like.next()) {
        (Some(s), None) => Ok(s.id.clone()),
        (Some(_), Some(_)) => Err(ApiError::invalid(format!(
            "several timelines are called {asked}: name one by its id"
        ))),
        _ => Err(ApiError::not_found(format!("timeline {asked} not found"))),
    }
}

/// `Timeline 2`, or the next number no timeline has.
fn free_name(state: &State) -> String {
    let taken = |n: &str| state.sequences.values().any(|s| s.name == n);
    (2..)
        .map(|n| format!("Timeline {n}"))
        .find(|n| !taken(n))
        .unwrap_or_default()
}

/// `{do: "new" | "duplicate" | "rename" | "delete" | "open", timeline?, name?, evenIfUsed?, actor?, runId?}`: a change of the
/// list, one undo step, and the timeline it leaves open. Answers what `GET` does with `timeline`, the one it was about.
/// 409 `InUse` with `usedIn` for deleting one that lies in others without `evenIfUsed`.
async fn change(AxState(app): AxState<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let what = f.str("do")?;
    let asked = f.opt_str("timeline")?;
    let name = f.opt_str("name")?.map(|n| n.trim().to_string());
    if name.as_deref() == Some("") {
        return Err(ApiError::invalid("name: a timeline needs a name"));
    }
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run = f.opt_str("runId")?;
    let even_if_used = f.opt_bool("evenIfUsed")?.unwrap_or(false);
    let svc = &app.svc;
    let (_, state) = svc.require()?;
    let id = named(svc, &state, asked)?;
    let s = &state.sequences[&id];
    let edit = |ops: &[Value], words: String| -> ApiResult<()> {
        svc.may_edit(&actor, Some(ops), run.as_deref())?;
        svc.apply(ops, &actor, run.as_deref(), Some(&words), None)?;
        Ok(())
    };
    // The one it is about, and the one to be open after it.
    let (about, show) = match what.as_str() {
        "open" => (id.clone(), id),
        "new" | "duplicate" => {
            let made = if what == "new" {
                empty_sequence(&name.unwrap_or_else(|| free_name(&state)))
            } else {
                copy_sequence(s, &name.unwrap_or_else(|| format!("{} copy", s.name)))
            };
            let mut op = json!({ "op": "addSequence", "sequence": made });
            if what == "duplicate" {
                // Beside the one it is a copy of. The place is the core's to give, so this goes past `check_public_ops`.
                let at = state.project.sequence_ids.iter().position(|x| *x == id);
                op["index"] = json!(at.map(|i| i + 1));
            }
            let words = if what == "new" {
                "New timeline"
            } else {
                "Duplicate timeline"
            };
            edit(&[op], format!("{words} {}", made.name))?;
            (made.id.clone(), made.id)
        }
        "rename" => {
            let to = name.ok_or_else(|| ApiError::invalid("name: what to call it"))?;
            if to != s.name {
                let words = format!("Rename timeline {to}");
                edit(
                    &[json!({ "op": "setSequence", "sequence": id, "patch": { "name": to } })],
                    words,
                )?;
            }
            (id, svc.open_sequence()?)
        }
        "delete" => {
            let used = uses(&state, &id);
            if !used.is_empty() && !even_if_used {
                let called = |t: &str| {
                    state
                        .sequences
                        .get(t)
                        .map_or(t, |s| s.name.as_str())
                        .to_string()
                };
                let mut places: Vec<String> = used.iter().map(|(t, _)| called(t)).collect();
                places.dedup();
                let places = places.join(", ");
                let used: Vec<Value> = used
                    .iter()
                    .map(|(t, i)| json!({ "timeline": t, "item": i }))
                    .collect();
                return Err(ApiError::new(
                    axum::http::StatusCode::CONFLICT,
                    "InUse",
                    format!(
                        "{} lies in {places}: evenIfUsed takes it out there too",
                        s.name
                    ),
                )
                .with_fields(json!({ "usedIn": used })));
            }
            let mut ops: Vec<Value> = (used.iter())
                .map(|(t, i)| json!({ "op": "deleteItem", "sequence": t, "item": i }))
                .collect();
            ops.push(json!({ "op": "removeSequence", "sequence": id }));
            // Its neighbour opens when it was the open one: the one before it, or after the first.
            let ids = &state.project.sequence_ids;
            let at = ids.iter().position(|x| *x == id).unwrap_or(0);
            let beside = ids.get(if at > 0 { at - 1 } else { 1 }).cloned();
            let open = svc.open_sequence()?;
            edit(&ops, format!("Delete timeline {}", s.name))?;
            let show = if open == id {
                beside.unwrap_or_default()
            } else {
                open
            };
            (id, show)
        }
        _ => {
            return Err(ApiError::invalid(
                "do: new, duplicate, rename, delete or open",
            ));
        }
    };
    svc.open_timeline(&show)?;
    let mut out = listed(svc)?;
    out["timeline"] = json!(about);
    Ok(Json(out))
}
