//! The project's timelines (sequences): the list, the open one, and making, copying, renaming and deleting them (spec
//! Open-VFX-Studio-dev specs/2026-12-23-timelines.md).
//!
//! The open one is what everything works on that names none ([`ProjectService::open_sequence`]). It is what a person
//! looks at, not part of the video: kept in `cache/timeline.json`, outside the history and the project's revision.
use std::path::{Path, PathBuf};

use axum::extract::State as AxState;
use axum::routing::get;
use axum::{Json, Router};
use ovs_project::refit::{SIDE_MAX, SIDE_MIN};
use ovs_project::{FrameSize, Item, State, copy_sequence, copy_with_nested, empty_sequence};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::project_settings::with_pictures;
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
            let size = p.frame_of(s);
            let mut v = json!({
                "id": s.id, "name": s.name, "width": size.width, "height": size.height, "lengthSec": (end as f64 / p.fps * 1000.0).round() / 1000.0,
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

/// `16:9` and its like, else `1000x700`.
fn shape(s: FrameSize) -> String {
    const KNOWN: [(i64, i64); 6] = [(16, 9), (9, 16), (1, 1), (4, 5), (4, 3), (3, 4)];
    // Give or take a hundredth: 854x480 is 16:9.
    let near = |(w, h): &&(i64, i64)| {
        let r = (s.width * h) as f64 / (s.height * w) as f64;
        (r - 1.0).abs() < 0.01
    };
    KNOWN.iter().find(near).map_or_else(
        || format!("{}x{}", s.width, s.height),
        |(w, h)| format!("{w}:{h}"),
    )
}

/// `width` and `height`, together or not at all.
fn size_of(f: &Fields) -> ApiResult<Option<FrameSize>> {
    let side = |k| match f.opt_num(k, Some(SIDE_MIN))?.map(|n| n as i64) {
        Some(n) if n > SIDE_MAX => Err(ApiError::invalid(format!("{k}: at most {SIDE_MAX}"))),
        n => Ok(n),
    };
    match (side("width")?, side("height")?) {
        (Some(width), Some(height)) => Ok(Some(FrameSize { width, height })),
        (None, None) => Ok(None),
        _ => Err(ApiError::invalid("width and height go together")),
    }
}

/// `{do: "new" | "duplicate" | "resize" | "rename" | "delete" | "open", timeline?, name?, width?, height?, evenIfUsed?, actor?,
/// runId?}`: a change of the list, one undo step, and the timeline it leaves open. With a size of its own a duplicate has
/// copies of the timelines that lie in it, and what is on them is fitted into the frame. Answers what `GET` does with `timeline`, the one it was about.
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
    let size = size_of(&f)?;
    let svc = &app.svc;
    let (_, state) = svc.require()?;
    let id = named(svc, &state, asked)?;
    let s = &state.sequences[&id];
    let edit = |ops: &[Value], words: String| -> ApiResult<()> {
        svc.may_edit(&actor, Some(ops), run.as_deref())?;
        svc.apply(ops, &actor, run.as_deref(), Some(&words), None)?;
        Ok(())
    };
    let sized = |id: &str| {
        size.map(|to| json!({ "op": "setSequence", "sequence": id, "patch": { "size": to } }))
    };
    // The one it is about, and the one to be open after it.
    let (about, show) = match what.as_str() {
        "open" => (id.clone(), id),
        "new" | "duplicate" => {
            let other = size.filter(|to| *to != state.frame_of(&id));
            let (made, words) = match other {
                _ if what == "new" => {
                    let name = name.unwrap_or_else(|| free_name(&state));
                    (vec![empty_sequence(&name)], "New timeline")
                }
                Some(to) => {
                    let mark = shape(to);
                    let name = name.unwrap_or_else(|| format!("{} {mark}", s.name));
                    let made = copy_with_nested(&state.sequences, &id, &name, &mark);
                    (made, "Duplicate timeline")
                }
                None => {
                    let name = name.unwrap_or_else(|| format!("{} copy", s.name));
                    (vec![copy_sequence(s, &name)], "Duplicate timeline")
                }
            };
            // Beside the one it is a copy of, those that lie in it after it. The place is the core's to give, so this
            // goes past `check_public_ops`.
            let ids = &state.project.sequence_ids;
            let at = ids.iter().position(|x| *x == id && what == "duplicate");
            let at = at.map_or(ids.len(), |i| i + 1);
            let mut ops: Vec<Value> = (made.iter())
                .map(|q| json!({ "op": "addSequence", "sequence": q, "index": at }))
                .collect();
            let Some(made) = made.last() else {
                return Err(ApiError::internal("nothing was copied"));
            };
            ops.extend(sized(&made.id));
            let ops = with_pictures(svc, &ops).await;
            edit(&ops, format!("{words} {}", made.name))?;
            (made.id.clone(), made.id.clone())
        }
        "resize" => {
            let op = sized(&id).ok_or_else(|| ApiError::invalid("resize: width and height"))?;
            let ops = with_pictures(svc, &[op]).await;
            edit(&ops, format!("Size of timeline {}", s.name))?;
            (id, svc.open_sequence()?)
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
                "do: new, duplicate, resize, rename, delete or open",
            ));
        }
    };
    svc.open_timeline(&show)?;
    let mut out = listed(svc)?;
    out["timeline"] = json!(about);
    Ok(Json(out))
}
