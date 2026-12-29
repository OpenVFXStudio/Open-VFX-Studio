//! The core process (port of `server.ts`): a local-only HTTP + WebSocket server (127.0.0.1, Bearer token) around one
//! `ProjectService`, plus the resource lookups the `ovs` binary and the desktop shell share (P6, P21).
use std::ffi::OsString;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::{from_fn, from_fn_with_state};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::agents::AgentRegistry;
use crate::auth::{authorize, deny, guard, media_headers};
use crate::chat::{ChatDeps, ChatHub};
use crate::errors::ApiError;
use crate::events::EventBus;
use crate::jobs::{hex, random_bytes};
use crate::mcp_launch::McpLaunchOpts;
use crate::process::{Spawner, real_spawner};
use crate::secrets::Secrets;
use crate::service::{ProjectService, ServiceOpts};
use crate::session::{Session, remove_session, write_session};

pub const DEFAULT_PORT: u16 = 47811;
/// Bodies up to 64 MB (screenshots in comments).
pub const BODY_LIMIT: usize = 64 * 1024 * 1024;
/// How long `shutdown` lets open connections drain before aborting them. The desktop shell waits longer than this
/// (`DEFAULT_STOP_GRACE_MS` in apps/desktop/src/spawnCore.ts) before it kills the core.
pub const SHUTDOWN_DRAIN: Duration = Duration::from_secs(5);

pub struct CoreOpts {
    /// `None` = 47811; `Some(0)` = a random free port.
    pub port: Option<u16>,
    /// A project to open at start.
    pub project_dir: Option<PathBuf>,
    /// Where the built studio UI lives; `None` = [`resolve_studio_dist`].
    pub studio_dist: Option<PathBuf>,
    /// The prebuilt scene runtime (see [`resolve_scene_runtime`]).
    pub scene_runtime: PathBuf,
    /// The OVS home (session.json, settings.json); `None` = env `OVS_HOME`, else `~/.ovs`.
    pub ovs_home: Option<PathBuf>,
    /// Starts agent processes (the in-app chat, its installer); `None` = [`real_spawner`]. Tests pass a fake.
    pub spawner: Option<Arc<dyn Spawner>>,
    /// Finds Claude Code, Codex and Antigravity; `None`: the ones installed on this computer.
    pub programs: Option<Arc<dyn crate::agent_link::program::Programs>>,
    /// The Node the scene packages use; `None`: `OVS_NODE`, else OVS's own.
    pub node: Option<PathBuf>,
    /// The agents' API keys; `None` = the OS keychain.
    pub secrets: Option<Arc<dyn Secrets>>,
    /// Write a crash report for a panic (the panic hook; the `ovs core` command does, tests do not). Unclean exits
    /// of earlier cores are reported either way.
    pub crash_reports: bool,
    /// The generator; `None` = recipes from [`resolve_recipes`], the engine from [`resolve_engine`], real downloads.
    pub models: Option<Arc<crate::models::Models>>,
    /// Authenticated reads of Hugging Face (the account check); `None` = real HTTPS. Tests pass a fake.
    pub fetch: Option<Arc<dyn crate::agent_install::Fetch>>,
    /// OVS's playbooks (built-in effects, example scenes); `None` = [`crate::scene_examples::playbooks_dir`].
    pub playbooks: Option<PathBuf>,
    /// The home whose agent settings (`.claude.json`, `.claude`, `.codex`) connecting writes; `None` = env
    /// `OVS_AGENT_HOME`, else the user's.
    pub agents_home: Option<PathBuf>,
    /// When the pictures for the home screen are made; `None` = [`crate::home_pictures::Pace`]'s own times.
    pub pictures: Option<crate::home_pictures::Pace>,
}

impl Default for CoreOpts {
    fn default() -> Self {
        CoreOpts {
            port: None,
            project_dir: None,
            studio_dist: None,
            scene_runtime: resolve_scene_runtime(),
            ovs_home: None,
            spawner: None,
            programs: None,
            node: None,
            secrets: None,
            crash_reports: false,
            models: None,
            fetch: None,
            playbooks: None,
            agents_home: None,
            pictures: None,
        }
    }
}

/// Text from a WS client of `/api/events` (the agent registry listens for an MCP `hello`).
pub trait WsListener: Send + Sync {
    fn on_text(&self, conn: u64, text: &str);
    fn on_close(&self, conn: u64);
}

pub struct Tokens {
    /// Bearer on /api, and `?token=` on WS /api/events only.
    pub api: String,
    /// R25: only on /media/*, as `?mt=` or the cookie set after a valid `?mt=`.
    pub media: String,
}

#[derive(Clone)]
pub struct AppState {
    pub svc: Arc<ProjectService>,
    pub tokens: Arc<Tokens>,
    pub port: u16,
    pub studio_dist: PathBuf,
    pub home: PathBuf,
    pub ws_listeners: Arc<Vec<Arc<dyn WsListener>>>,
    /// Connected agents (also one of `ws_listeners`).
    pub agents: Arc<AgentRegistry>,
    /// Starts agent processes.
    pub spawner: Arc<dyn Spawner>,
    /// The in-app agent chat.
    pub chat: Arc<ChatHub>,
    /// The agents' API keys.
    pub secrets: Arc<dyn Secrets>,
    /// Reads Hugging Face with a bearer token (the account check).
    pub fetch: Arc<dyn crate::agent_install::Fetch>,
    /// The Sign in with Hugging Face waiting for the browser, if any.
    pub sign_in: Arc<crate::accounts::oauth::SignIns>,
    /// This core's crash marker (what it is doing goes into a crash report).
    pub crash: Arc<crate::crash::Session>,
    /// The generator's models (recipes, installs, the GPU).
    pub models: Arc<crate::models::Models>,
    /// VFX state (masks waiting to be applied, picking sessions).
    pub vfx: Arc<crate::vfx::Vfx>,
    /// The recorder and the recordings (also one of `ws_listeners`).
    pub recording: Arc<crate::recording::RecorderHub>,
    /// Cancelled on shutdown: closes WS clients.
    pub shutdown: CancellationToken,
    /// OVS's playbooks folder (built-in effects).
    pub playbooks: PathBuf,
    /// Another home for what connecting writes ([`CoreOpts::agents_home`]); `None`: the user's.
    pub agents_home: Option<PathBuf>,
    /// When somebody last did something (also one of `ws_listeners`).
    pub activity: Arc<crate::home_pictures::Activity>,
    /// Whether the recent projects are still in their folders.
    pub presence: crate::recent::Presence,
    /// The app's own router, once built: chains call tools through it, in process.
    pub router: Arc<std::sync::OnceLock<Router>>,
}

/// The router with every security layer: Host check and path canonicalization before routing, then (on the matched
/// route) media headers around the token check; unmatched URLs and wrong methods are denied.
pub fn app(state: AppState) -> Router {
    // Route layers, innermost first: body parsing (Fastify's 400/413/415), then the token check, then /media headers.
    let routed = crate::routes::router()
        .route_layer(from_fn_with_state(
            state.clone(),
            crate::models::folder_gate::gate,
        ))
        .route_layer(from_fn_with_state(state.clone(), crate::routes::agent_of))
        .route_layer(from_fn(crate::routes::body_parser))
        .route_layer(from_fn_with_state(state.clone(), authorize))
        .route_layer(from_fn(media_headers))
        .fallback(deny)
        .method_not_allowed_fallback(deny)
        // body_parser enforces BODY_LIMIT itself (with Fastify's 413 body); no second, smaller axum limit.
        .layer(DefaultBodyLimit::disable())
        .with_state(state.clone());
    // `Router::layer` runs after routing; wrapping the routed app as the fallback of an empty router makes `guard`
    // (Host check, path canonicalization) run BEFORE the inner router matches.
    Router::new()
        .fallback_service(routed)
        .layer(from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("cannot listen on 127.0.0.1:{port}: {source}")]
    Bind { port: u16, source: io::Error },
    #[error("cannot open the project: {0}")]
    Open(ApiError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub struct CoreHandle {
    pub port: u16,
    pub token: String,
    pub media_token: String,
    service: Arc<ProjectService>,
    agents: Arc<AgentRegistry>,
    chat: Arc<ChatHub>,
    recording: Arc<crate::recording::RecorderHub>,
    crash: Arc<crate::crash::Session>,
    home: PathBuf,
    stop: CancellationToken,
    server: Option<JoinHandle<io::Result<()>>>,
}

impl CoreHandle {
    pub fn service(&self) -> &Arc<ProjectService> {
        &self.service
    }

    pub fn chat(&self) -> &Arc<ChatHub> {
        &self.chat
    }

    pub fn agents(&self) -> &Arc<AgentRegistry> {
        &self.agents
    }

    pub fn recording(&self) -> &Arc<crate::recording::RecorderHub> {
        &self.recording
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Resolves once the core stopped serving on its own (developer mode's Restart core): the process should then
    /// shut down and exit, so whoever runs it starts a new one.
    pub fn stopped(&self) -> tokio_util::sync::WaitForCancellationFutureOwned {
        self.stop.clone().cancelled_owned()
    }

    /// Stops accepting, closes WS clients, cancels jobs, flushes saves and removes the session file (if still ours).
    pub async fn shutdown(mut self) -> Result<(), ApiError> {
        self.stop.cancel();
        // The in-app agent (and everything it started) ends with the core.
        self.chat.stop().await;
        let saved = self.service.close().await;
        if let Some(server) = self.server.take() {
            let abort = server.abort_handle();
            if tokio::time::timeout(SHUTDOWN_DRAIN, server).await.is_err() {
                abort.abort();
            }
        }
        let (home, token) = (self.home.clone(), self.token.clone());
        let _ = tokio::task::spawn_blocking(move || remove_session(&home, &token)).await;
        // A clean exit: the next start must not report a crash.
        let crash = self.crash.clone();
        let _ = tokio::task::spawn_blocking(move || crash.end()).await;
        saved
    }
}

impl Drop for CoreHandle {
    fn drop(&mut self) {
        // Not shut down: at least stop serving, and end the frame previews' browser (a test's core, a crash path).
        self.service.shut_frame_rig();
        if let Some(s) = self.server.take() {
            self.stop.cancel();
            s.abort();
        }
    }
}

/// The last thing a process does that ran a core: whatever it leaves running ends with it. Blocking, 5 s at most.
pub fn before_exit() {
    // A browser dropped a moment ago (the frame previews', a cancelled render's) takes its profile with it.
    ovs_render::scene::ended(std::time::Duration::from_secs(5));
}

fn new_token() -> io::Result<String> {
    Ok(hex(&random_bytes(32)?))
}

pub async fn start_core(opts: CoreOpts) -> Result<CoreHandle, StartError> {
    let token = new_token()?;
    let media_token = new_token()?;
    let home = opts
        .ovs_home
        .clone()
        .unwrap_or_else(crate::session::ovs_home);
    let studio_dist = opts.studio_dist.clone().unwrap_or_else(resolve_studio_dist);
    let playbooks = opts
        .playbooks
        .clone()
        .unwrap_or_else(crate::scene_examples::playbooks_dir);
    // Reports earlier cores that died, then marks this one as running (see crash.rs).
    let h = home.clone();
    let crash = Arc::new(
        tokio::task::spawn_blocking(move || crate::crash::begin_session(&h))
            .await
            .map_err(io::Error::other)??,
    );
    if opts.crash_reports {
        crate::crash::install_panic_hook(crash.clone());
        let file = crash.started_file();
        let _ = tokio::task::spawn_blocking(move || ovs_media::started::note_in(&file)).await;
    }
    let bus = EventBus::new();
    let agents = AgentRegistry::new(Some(bus.clone()));
    let recording = crate::recording::RecorderHub::new(bus.clone());
    let service = ProjectService::new(bus, ServiceOpts::new(opts.scene_runtime.clone()));
    service.jobs().set_times_file(home.join("job-times.json"));
    if let Some(dir) = &opts.project_dir {
        service.open(dir).await.map_err(StartError::Open)?;
        crate::import::refresh_stale_proxies(&service);
        crate::import::make_missing_previews(&service);
        crate::cover_art::put_right(&service);
        crate::import::refresh_old_waveforms(&service);
    }
    let want = opts.port.unwrap_or(DEFAULT_PORT);
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, want)))
        .await
        .map_err(|source| StartError::Bind { port: want, source })?;
    let port = listener.local_addr()?.port();
    let stop = CancellationToken::new();
    let spawner = opts.spawner.clone().unwrap_or_else(real_spawner);
    let models = opts.models.clone().unwrap_or_else(|| {
        Arc::new(
            crate::models::Models::new(
                resolve_recipes(),
                resolve_engine(),
                home.clone(),
                spawner.clone(),
                Arc::new(crate::agent_install::HttpFetch),
                None,
            )
            .with_families_dir(resolve_families()),
        )
    });
    let secrets: Arc<dyn Secrets> = opts.secrets.clone().unwrap_or_else(|| {
        let place = std::env::var(crate::secrets::PLACE_ENV).ok();
        crate::secrets::store(place.as_deref())
    });
    models.use_secrets(secrets.clone());
    // What add-on jobs of an earlier run left half done. Only when no other core runs on this home (its jobs may be
    // using them); before anything is served, so no job of this core has started.
    if crash.others_running == 0 {
        let m = models.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::models::addon_install::clear_leftovers(&m);
            crate::models::registry::put_back(&m);
            // OVS ended between a change of the folder and this.
            crate::models::kept::bring_back(&m);
        })
        .await;
    }
    // Not waited for: the temporary folder may hold thousands of other programs' files.
    drop(tokio::task::spawn_blocking(ovs_media::left::clear_temp));
    // A folder may have been changed while OVS was not running. Not waited for: a run looks by itself.
    let m = models.clone();
    drop(tokio::spawn(async move {
        let look = m.clone();
        let look = move || crate::models::checked::look_again(&look);
        let _ = tokio::task::spawn_blocking(look).await;
        crate::models::registry::bring_left_behind(m.clone()).await;
        crate::models::registry::watch(m).await;
    }));
    let chat = ChatHub::new(ChatDeps {
        svc: service.clone(),
        home: home.clone(),
        spawner: spawner.clone(),
        secrets: secrets.clone(),
        programs: opts
            .programs
            .clone()
            .unwrap_or_else(|| Arc::new(crate::agent_link::program::Installed)),
        node: opts.node.clone().or_else(|| {
            std::env::var_os("OVS_NODE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        }),
        mcp: McpLaunchOpts::default(),
    });
    // An agent's session that ends without a word: its open runs end (their steps stay, as one undo step), so the
    // person's own edits are not held, and nobody outside has the project any more once the last one is gone.
    {
        let (svc, chat) = (Arc::downgrade(&service), Arc::downgrade(&chat));
        agents.on_gone(Arc::new(move |session, others| {
            if let (Some(svc), Some(s)) = (svc.upgrade(), session) {
                svc.end_runs_of(s);
            }
            if !others && let Some(chat) = chat.upgrade() {
                chat.outside_gone();
            }
        }));
    }
    let activity: Arc<crate::home_pictures::Activity> = Arc::default();
    let state = AppState {
        svc: service.clone(),
        tokens: Arc::new(Tokens {
            api: token.clone(),
            media: media_token.clone(),
        }),
        port,
        studio_dist,
        home: home.clone(),
        ws_listeners: Arc::new(vec![
            agents.clone() as Arc<dyn WsListener>,
            recording.clone() as Arc<dyn WsListener>,
            activity.clone() as Arc<dyn WsListener>,
        ]),
        agents: agents.clone(),
        spawner,
        chat: chat.clone(),
        secrets,
        fetch: opts
            .fetch
            .clone()
            .unwrap_or_else(|| Arc::new(crate::agent_install::HttpFetch)),
        sign_in: Arc::default(),
        crash: crash.clone(),
        models,
        vfx: Arc::new(crate::vfx::Vfx::default()),
        recording: recording.clone(),
        shutdown: stop.clone(),
        playbooks,
        agents_home: opts
            .agents_home
            .clone()
            .or_else(crate::claude_connect::agents_home_from_env),
        activity,
        presence: {
            let bus = service.bus().clone();
            crate::recent::Presence::new(crate::recent::look_at, move || {
                bus.emit(&crate::events::CoreEvent::Recent {});
            })
        },
        router: Arc::new(std::sync::OnceLock::new()),
    };
    let own = state.router.clone();
    note_jobs(&service, &crash);
    // Scene files changed on disk (not only through write_scene) reload in the studio's preview.
    crate::scene_watch::start(&service, stop.clone());
    crate::home_pictures::start(state.clone(), opts.pictures.unwrap_or_default());
    let router = app(state);
    let _ = own.set(router.clone());
    let until = stop.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move { until.cancelled().await })
            .await
    });
    let session = Session {
        port,
        token: token.clone(),
        pid: std::process::id(),
        version: Some(crate::VERSION.to_string()),
    };
    let h = home.clone();
    let written = tokio::task::spawn_blocking(move || write_session(&h, &session))
        .await
        .map_err(io::Error::other)?;
    if let Err(e) = written {
        stop.cancel();
        server.abort();
        let _ = service.close().await;
        return Err(e.into());
    }
    Ok(CoreHandle {
        port,
        token,
        media_token,
        service,
        agents,
        chat,
        recording,
        crash,
        home,
        stop,
        server: Some(server),
    })
}

/// Keeps the running jobs in the crash marker (label and progress in 10% steps), so a crash report says what was
/// running.
fn note_jobs(service: &Arc<ProjectService>, crash: &Arc<crate::crash::Session>) {
    let mut rx = service.jobs().subscribe();
    let (svc, crash) = (Arc::downgrade(service), crash.clone());
    tokio::spawn(async move {
        let mut last: Vec<String> = Vec::new();
        loop {
            match rx.recv().await {
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
            let Some(svc) = svc.upgrade() else { break };
            let now: Vec<String> = svc
                .jobs()
                .list()
                .into_iter()
                .filter(|j| j.state.is_live())
                .map(|j| format!("{} {}%", j.label, (j.progress * 10.0).floor() as i64 * 10))
                .collect();
            if now != last {
                let (c, v) = (crash.clone(), serde_json::json!(now));
                let _ = tokio::task::spawn_blocking(move || c.note("jobs", v)).await;
                last = now;
            }
        }
    });
}

/// Pure lookup shared by both resources: env value (non-empty) wins; else `<exe dir>/<shipped>` if it exists; else
/// `<repo>/<dev>` where `<repo>` is found by walking up from the exe dir only (never the working directory) to a
/// folder with `pnpm-workspace.yaml`. When nothing exists, the shipped path is returned so errors name it.
pub fn resolve_resource(
    env: Option<OsString>,
    exe_dir: Option<&Path>,
    shipped: &str,
    dev: &str,
    exists: impl Fn(&Path) -> bool,
    repo_root: impl Fn(&Path) -> Option<PathBuf>,
) -> PathBuf {
    if let Some(v) = env.filter(|v| !v.is_empty()) {
        return PathBuf::from(v);
    }
    let Some(exe_dir) = exe_dir else {
        return PathBuf::from(shipped);
    };
    let ship = exe_dir.join(shipped);
    if exists(&ship) {
        return ship;
    }
    if let Some(root) = repo_root(exe_dir) {
        let d = root.join(dev);
        if exists(&d) {
            return d;
        }
    }
    ship
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
}

/// P6: env `OVS_SCENE_RUNTIME`, else `<exe dir>/scene-runtime.js`, else the repo's
/// `packages/scene/dist/scene-runtime.js` (walking up from the exe dir to the workspace root). Blocking.
pub fn resolve_scene_runtime() -> PathBuf {
    resolve_resource(
        std::env::var_os("OVS_SCENE_RUNTIME"),
        exe_dir().as_deref(),
        "scene-runtime.js",
        "packages/scene/dist/scene-runtime.js",
        |p| p.is_file(),
        ovs_media::platform::workspace_root_from,
    )
}

/// P21: env `OVS_STUDIO_DIST`, else `<exe dir>/studio`, else the repo's `apps/studio/dist` (walking up from the exe
/// dir to the workspace root). Blocking.
/// The model recipes: env `OVS_RECIPES`, else `recipes/` next to the binary, else the workspace's `recipes/`.
pub fn resolve_recipes() -> PathBuf {
    resolve_resource(
        std::env::var_os("OVS_RECIPES"),
        exe_dir().as_deref(),
        "recipes",
        "recipes",
        |p| p.is_dir(),
        ovs_media::platform::workspace_root_from,
    )
}

/// The model families: env `OVS_FAMILIES`, else `families/` next to the binary, else the workspace's `families/`.
pub fn resolve_families() -> PathBuf {
    resolve_resource(
        std::env::var_os("OVS_FAMILIES"),
        exe_dir().as_deref(),
        "families",
        "families",
        |p| p.is_dir(),
        ovs_media::platform::workspace_root_from,
    )
}

/// The generator engine's Python package folder (holding `ovs_engine`): env `OVS_ENGINE`, else `engine/` next to
/// the binary, else the workspace's `engine/`.
pub fn resolve_engine() -> PathBuf {
    resolve_resource(
        std::env::var_os("OVS_ENGINE"),
        exe_dir().as_deref(),
        "engine",
        "engine",
        |p| p.is_dir(),
        ovs_media::platform::workspace_root_from,
    )
}

pub fn resolve_studio_dist() -> PathBuf {
    resolve_resource(
        std::env::var_os("OVS_STUDIO_DIST"),
        exe_dir().as_deref(),
        "studio",
        "apps/studio/dist",
        |p| p.is_dir(),
        ovs_media::platform::workspace_root_from,
    )
}
