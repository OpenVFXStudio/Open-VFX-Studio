//! `install_scene_package` (motion graphics 2, goal 4): npm packages for a project's scenes, installed into the project
//! with the Node OVS manages (the in-app agent's Node, else the one it downloads into `<home>/runtime`).
//! - The five libraries OVS ships ([`SHIPPED`]) come from OVS: nothing is installed for them, unless a version is named.
//! - An agent's request for any package from npm waits for the user's yes in the studio (the model approvals strip), as
//!   models with code do. OVS looks it up first, so the question names the exact version, who published it and how
//!   many packages come along; the yes installs that version.
//! - Only registry packages by name and a plain version or range: no git, URL, file or alias specs, nor a package that
//!   brings one along.
//! - npm is used through its library ([`SCRIPT`]), which reads no `.npmrc`, runs nothing a package ships (its code runs
//!   only inside the sandboxed scene page) and takes nothing from Git or a web address, whoever asks for it: the
//!   project's own files too. Node stands in an empty folder, so that no program lying in the project is started. A
//!   project without a package.json gets a private one first.
use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use ovs_media::CancellationToken;
use ovs_project::{Actor, ActorKind};
use serde::Serialize;
use serde_json::{Value, json};

use crate::agent_install::{InstallDeps, ensure_node, npm_cli_for};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec, LANE_INSTALL};
use crate::models::allowed;
use crate::models::store::Approval;
use crate::process::{Ended, SpawnSpec, Stream, run_to_end, spawn_with};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

/// The libraries OVS ships for scenes, at the version of its own build (`packages/scene`).
pub const SHIPPED: [(&str, &str); 5] = [
    ("three", "0.187.0"),
    ("lottie-web", "5.13.0"),
    ("d3", "7.9.2"),
    ("animejs", "5.0.0"),
    ("motion", "15.0.1"),
];

/// What OVS's Node runs for npm.
const SCRIPT: &str = include_str!("scene_packages.cjs");
const REGISTRY: &str = "https://registry.npmjs.org/";

/// Who published a package, and how many others come along with it: part of the question to the user.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageAsk {
    /// npm's account name; `None` when npm does not say.
    pub publisher: Option<String>,
    pub along: u64,
}

/// What a spec means on npm now.
struct Found {
    version: String,
    ask: PackageAsk,
}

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

/// `{name, version?, actor?}` → the install job; `{shipped: true, …}` for a library of OVS's own asked for without a
/// version; 409 `NeedsApproval` when an agent asks for any other (the user is asked in the studio).
async fn install_route(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let name = f.str("name")?;
    let version = f.opt_str("version")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let spec = check_spec(&name, version.as_deref()).map_err(ApiError::invalid)?;
    app.svc.check_stopped(&actor)?;
    let (dir, _) = app.svc.require()?;
    if version.is_none()
        && let Some((_, v)) = SHIPPED.iter().find(|(n, _)| *n == name)
    {
        return Ok(Json(json!({
            "shipped": true, "name": name, "version": v,
            "note": format!("{name} {v} is part of OVS: import it by name, nothing to install. Only for a file of the package that is not its main module (three/addons/...) or for another version, call this again with a version (\"{v}\"): the user is asked, and the project gets its own copy from npm."),
        })));
    }
    if actor.kind == ActorKind::Agent {
        let found = Npm::of(&app)
            .look(&spec, &CancellationToken::new(), &|_| {})
            .await
            .map_err(|e| ApiError::invalid(format!("OVS did not find {spec} on npm: {e}")))?;
        let asked = Err(ask_user(&app, dir, &name, found, &actor));
        return Ok(Json(json!(allowed::or_ask(&app, asked).await?)));
    }
    Ok(Json(json!(start_install(&app, dir, &name, &spec, false))))
}

/// Records (once per package and project) an agent's request and answers it that the user was asked.
fn ask_user(app: &AppState, dir: PathBuf, name: &str, found: Found, actor: &Actor) -> ApiError {
    let m = &app.models;
    let spec = format!("{name}@{}", found.version);
    let message = waiting(&spec, &found.ask);
    let id = crate::jobs::random_uuid();
    {
        let mut list = m.approvals.lock().unwrap();
        let mine = |a: &Approval| {
            a.kind == "scenePackage"
                && a.repo == name
                && a.project.as_deref() == Some(dir.as_path())
        };
        // The same request again: the user is already being asked.
        if let Some(a) = list.iter().find(|a| mine(a) && a.revision == spec) {
            return allowed::asked(a.id.clone(), false, message);
        }
        list.retain(|a| !mine(a));
        list.push(Approval {
            id: id.clone(),
            kind: "scenePackage".into(),
            agent: None,
            repo: name.to_string(),
            name: format!("{name} {}", found.version),
            size_gb: 0.0,
            more: false,
            remote_code: false,
            revision: spec,
            version: None,
            client: actor.name.clone(),
            at: crate::jobs::now_ms(),
            project: Some(dir),
            addon: None,
            package: Some(found.ask),
        });
    }
    allowed::asked(id, true, message)
}

fn waiting(spec: &str, ask: &PackageAsk) -> String {
    let by = ask.publisher.as_deref().unwrap_or("an unnamed account");
    format!(
        "OVS asked the user to allow installing the npm package {spec} (published by {by}, {} more packages come along) into this project for its scenes. Tell the user, then wait: once they say yes, OVS installs it (a job in get_status). Until then, use the libraries OVS has ({}) or load the package from a CDN over https.",
        ask.along,
        SHIPPED.map(|x| x.0).join(", ")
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
    Ok(start_install(app, dir, &a.repo, &a.revision, true))
}

/// The job that installs `spec` of package `name`: the version it names (`exact`: the user was asked about that one),
/// else the one npm says it means now.
fn start_install(app: &AppState, dir: PathBuf, name: &str, spec: &str, exact: bool) -> Job {
    let npm = Npm::of(app);
    let (name, spec) = (name.to_string(), spec.to_string());
    let label = format!("Install {spec}");
    let about = spec.clone();
    app.svc.jobs().add(
        JobSpec::new(
            "install-scene-package",
            label,
            false,
            move |ctx| async move {
                let log = |l: String| ctx.log(l);
                let cancel = ctx.cancel_token();
                let spec = if exact {
                    spec
                } else {
                    let found = npm
                        .look(&spec, &cancel, &log)
                        .await
                        .map_err(JobError::failed)?;
                    format!("{name}@{}", found.version)
                };
                ensure_package_json(&dir).map_err(|e| {
                    JobError::failed(format!("could not write the project's package.json: {e}"))
                })?;
                log(format!("npm install {spec}"));
                npm.run("install", &spec, Some(&dir), &cancel, &log)
                    .await
                    .map_err(|e| JobError::failed(format!("npm could not install {spec}: {e}")))?;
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

/// npm's library, run by OVS's Node.
struct Npm {
    deps: InstallDeps,
    node: Option<PathBuf>,
    home: PathBuf,
}

impl Npm {
    fn of(app: &AppState) -> Npm {
        Npm {
            deps: InstallDeps {
                spawner: app.spawner.clone(),
                fetch: app.models.fetch.clone(),
                node_dist: None,
            },
            node: app.chat.node(),
            home: app.home.clone(),
        }
    }

    /// What `spec` means on npm now (metadata only: no package is downloaded). Looked up for an empty folder, so neither
    /// the project nor its packages have a say.
    async fn look(
        &self,
        spec: &str,
        cancel: &CancellationToken,
        log: &(dyn Fn(String) + Sync),
    ) -> Result<Found, String> {
        let said = self.run("look", spec, None, cancel, log).await?;
        let said: Value = serde_json::from_str(&said).map_err(|e| e.to_string())?;
        Ok(Found {
            version: said["version"]
                .as_str()
                .ok_or("npm named no version")?
                .to_string(),
            ask: PackageAsk {
                publisher: said["publisher"].as_str().map(str::to_string),
                along: said["along"].as_u64().unwrap_or(0),
            },
        })
    }

    /// Runs [`SCRIPT`] for the packages of `project` (`None`: of a folder with nothing in it); its last line of output, or
    /// what it said went wrong. Node itself always stands in an empty folder: npm looks for `git` where Node stands
    /// before anywhere else, and a project is not to bring its own.
    async fn run(
        &self,
        mode: &str,
        spec: &str,
        project: Option<&Path>,
        cancel: &CancellationToken,
        log: &(dyn Fn(String) + Sync),
    ) -> Result<String, String> {
        let empty = std::env::temp_dir().join(format!("ovs-npm-{}", crate::jobs::random_uuid()));
        std::fs::create_dir_all(&empty).map_err(|e| e.to_string())?;
        let dir = project.unwrap_or(&empty);
        let said = self.run_in(&empty, mode, spec, dir, cancel, log).await;
        let _ = std::fs::remove_dir_all(&empty);
        said
    }

    async fn run_in(
        &self,
        cwd: &Path,
        mode: &str,
        spec: &str,
        dir: &Path,
        cancel: &CancellationToken,
        log: &(dyn Fn(String) + Sync),
    ) -> Result<String, String> {
        let node = match &self.node {
            Some(n) => n.clone(),
            None => ensure_node(&self.home, &self.deps, &log)
                .await
                .map_err(|e| e.message)?,
        };
        let cli = npm_cli_for(&node);
        // <npm>/bin/npm-cli.js
        let npm = cli.parent().and_then(Path::parent).unwrap_or(&cli);
        let s = SpawnSpec::new(node.as_os_str())
            .args([
                "-e".into(),
                SCRIPT.into(),
                npm.as_os_str().to_os_string(),
                mode.into(),
                spec.into(),
                dir.as_os_str().to_os_string(),
                self.home.join("runtime").join("npm-cache").into_os_string(),
                REGISTRY.into(),
            ])
            .cwd(cwd);
        let sp = spawn_with(self.deps.spawner.clone(), s)
            .await
            .map_err(|e| format!("could not start Node: {e}"))?;
        let (mut out, mut err) = (String::new(), String::new());
        let ended = run_to_end(sp, cancel, |kind, line| {
            let line = line.trim();
            if line.is_empty() {
                return;
            }
            if kind == Stream::Stderr {
                err = line.to_string();
                log(line.to_string());
            } else {
                out = line.to_string();
            }
        })
        .await
        .map_err(|e| e.to_string())?;
        match ended {
            Ended::Exited(Some(0)) => Ok(out),
            Ended::Cancelled => Err("cancelled".into()),
            Ended::Exited(_) if !err.is_empty() => Err(err),
            Ended::Exited(code) => Err(format!(
                "Node exited with code {}",
                code.map_or("none".into(), |c| c.to_string())
            )),
        }
    }
}
