//! `install_scene_package` (motion graphics 2, goal 4): npm packages for a project's scenes, installed into the project
//! with the Node OVS manages (the in-app agent's Node, else the one it downloads into `<home>/runtime`).
//! - OVS's checked libraries (three, lottie-web, d3, animejs, motion) install at once; an agent's request for any
//!   other package waits for the user's yes in the studio (the model approvals strip), as models with code do.
//! - Only registry packages by name and a plain version or range: no git, URL, file or alias specs.
//! - npm runs with `--ignore-scripts` (nothing a package ships runs on the PC; its code runs only inside the sandboxed
//!   scene page) and `--prefix <project>`; a project without a package.json gets a private one first, so npm never
//!   installs into a folder above it.
use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use ovs_media::CancellationToken;
use ovs_project::{Actor, ActorKind};
use serde_json::{Value, json};

use crate::agent_install::{InstallDeps, ensure_node, npm_cli_for};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec, LANE_INSTALL};
use crate::models::store::{Approval, announce_approvals};
use crate::process::{Ended, SpawnSpec, Stream, run_to_end, spawn_with};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

/// The packages an agent may install without asking.
pub use ovs_render::scene::SCENE_LIBS as CHECKED;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/scene-packages", post(install_route))
}

fn valid_name(name: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with('.')
            && !p.starts_with('_')
            && p.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-._~".contains(&b))
    };
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(s, n)| part(s) && part(n)),
            None => part(name),
        }
}

fn valid_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+^~<>=*|".contains(&b))
}

/// `name@version` for npm, or why the request is refused.
pub fn check_spec(name: &str, version: Option<&str>) -> Result<String, String> {
    if !valid_name(name) {
        return Err(format!(
            "\"{name}\" is not an npm package name (lowercase letters, digits, - . _ ~; @scope/name)"
        ));
    }
    let v = version.unwrap_or("latest");
    if !valid_version(v) {
        return Err(format!(
            "\"{v}\" is not a version OVS installs: give a version or range (1.2.3, ^1.2), or a tag (latest)"
        ));
    }
    Ok(format!("{name}@{v}"))
}

/// `{name, version?, actor?}` → the install job; 409 `NeedsApproval` when an agent asks for a package outside the
/// checked set (the user is asked in the studio).
async fn install_route(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let name = f.str("name")?;
    let version = f.opt_str("version")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let spec = check_spec(&name, version.as_deref()).map_err(ApiError::invalid)?;
    app.svc.check_stopped(&actor)?;
    let (dir, _) = app.svc.require()?;
    if actor.kind == ActorKind::Agent && !CHECKED.contains(&name.as_str()) {
        return Err(ask_user(&app, dir, &name, &spec, &actor));
    }
    Ok(Json(json!(start_install(&app, dir, spec))))
}

/// Records (once per package and project) an agent's request and answers it that the user was asked.
fn ask_user(app: &AppState, dir: PathBuf, name: &str, spec: &str, actor: &Actor) -> ApiError {
    let m = &app.models;
    {
        let mut list = m.approvals.lock().unwrap();
        let mine = |a: &Approval| {
            a.kind == "scenePackage"
                && a.repo == name
                && a.project.as_deref() == Some(dir.as_path())
        };
        // The same request again: the user is already being asked.
        if list.iter().any(|a| mine(a) && a.revision == spec) {
            drop(list);
            return needs_approval(spec);
        }
        list.retain(|a| !mine(a));
        list.push(Approval {
            id: crate::jobs::random_uuid(),
            kind: "scenePackage".into(),
            agent: None,
            repo: name.to_string(),
            name: spec.to_string(),
            size_gb: 0.0,
            remote_code: false,
            revision: spec.to_string(),
            version: None,
            client: actor.name.clone(),
            at: crate::jobs::now_ms(),
            project: Some(dir),
            addon: None,
        });
    }
    announce_approvals(m, &app.svc);
    needs_approval(spec)
}

fn needs_approval(spec: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "NeedsApproval",
        format!(
            "OVS asked the user to allow installing the npm package {spec} into this project for its scenes. Tell the user, then wait: once they say yes, OVS installs it (a job in get_status). Until then, use OVS's checked libraries ({}) or load the package from a CDN over https.",
            CHECKED.join(", ")
        ),
    )
}

/// The user's yes to a `scenePackage` approval: the install job, into the project the agent asked for.
pub fn approved(app: &AppState, a: &Approval) -> ApiResult<Job> {
    let dir = match &a.project {
        Some(d) => d.clone(),
        None => app.svc.require()?.0,
    };
    if !dir.is_dir() {
        return Err(ApiError::not_found(format!(
            "the project this package was asked for is gone ({})",
            dir.display()
        )));
    }
    Ok(start_install(app, dir, a.revision.clone()))
}

fn start_install(app: &AppState, dir: PathBuf, spec: String) -> Job {
    let deps = InstallDeps {
        spawner: app.spawner.clone(),
        fetch: app.models.fetch.clone(),
        node_dist: None,
        ffmpeg_dist: None,
    };
    let node = app.chat.node();
    let home = app.home.clone();
    let label = format!("Install {spec}");
    let about = spec.clone();
    app.svc.jobs().add(
        JobSpec::new(
            "install-scene-package",
            label,
            false,
            move |ctx| async move {
                let log = |l: String| ctx.log(l);
                let node = match node {
                    Some(n) => n,
                    None => ensure_node(&home, &deps, &log)
                        .await
                        .map_err(|e| JobError::failed(e.message))?,
                };
                ensure_package_json(&dir).map_err(|e| {
                    JobError::failed(format!("could not write the project's package.json: {e}"))
                })?;
                npm_install(&deps, &node, &dir, &spec, &ctx.cancel_token(), &log).await?;
                Ok(json!({ "installed": spec }))
            },
        )
        .in_lane(LANE_INSTALL)
        .about(about),
    )
}

fn ensure_package_json(dir: &Path) -> std::io::Result<()> {
    let p = dir.join("package.json");
    if p.is_file() {
        return Ok(());
    }
    ovs_disk::write_whole(&p, "{\n  \"private\": true\n}\n")
}

async fn npm_install(
    deps: &InstallDeps,
    node: &Path,
    dir: &Path,
    spec: &str,
    cancel: &CancellationToken,
    log: &(dyn Fn(String) + Sync),
) -> Result<(), JobError> {
    log(format!("npm install {spec}"));
    let s = SpawnSpec::new(node.as_os_str())
        .args([
            npm_cli_for(node).into_os_string(),
            "install".into(),
            spec.into(),
            "--ignore-scripts".into(),
            "--no-audit".into(),
            "--no-fund".into(),
            "--save".into(),
            "--prefix".into(),
            dir.as_os_str().to_os_string(),
        ])
        .cwd(dir);
    let sp = spawn_with(deps.spawner.clone(), s)
        .await
        .map_err(|e| JobError::failed(format!("could not start npm: {e}")))?;
    let mut last_err = String::new();
    let ended = run_to_end(sp, cancel, |kind, line| {
        let line = line.trim().to_string();
        if line.is_empty() {
            return;
        }
        if kind == Stream::Stderr {
            last_err = line.clone();
        }
        log(line);
    })
    .await
    .map_err(|e| JobError::failed(e.to_string()))?;
    match ended {
        Ended::Exited(Some(0)) => Ok(()),
        Ended::Exited(code) => Err(JobError::failed(if last_err.is_empty() {
            format!(
                "npm exited with code {}",
                code.map_or("none".into(), |c| c.to_string())
            )
        } else {
            format!("npm could not install {spec}: {last_err}")
        })),
        Ended::Cancelled => Err(JobError::failed("cancelled")),
    }
}
