//! The OVS core: the local HTTP + WebSocket server (auth, project service, jobs, media routes) that the studio, the
//! MCP server and the CLI talk to. Port of `packages/core`.

/// This build's version (the workspace version). A core reports it on `/api/health` and in `session.json`; clients
/// reuse a running core only when it reports their own version ([`spawn_core::probe_session`], and
/// `apps/desktop/src/chooseCore.ts`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod accounts;
pub mod agent_install;
pub mod agent_link;
pub mod agent_work;
pub mod agents;
pub mod audio_info;
pub mod audio_level;
pub mod audio_mix;
pub mod auth;
pub mod chains;
pub mod chat;
pub mod claude_connect;
pub mod codex_connect;
pub mod colour;
pub mod comments;
pub mod controls;
pub mod cover_art;
pub mod crash;
pub mod dev;
pub mod effects;
pub mod errors;
pub mod events;
pub mod export_otio;
mod fillers;
pub mod frame;
pub mod frame_sheet;
pub mod guide;
pub mod home_pictures;
pub mod import;
pub mod job_records;
pub mod jobs;
pub mod landing;
pub mod licence;
pub mod licence_notes;
pub mod looks;
pub mod mcp_launch;
pub mod media_library;
pub mod models;
pub mod new_project;
pub mod noise;
mod pauses;
pub mod pipelines;
pub mod presets_route;
pub mod process;
pub mod project_copy;
pub mod project_settings;
pub mod proxy_colour;
pub mod recent;
pub mod recording;
pub mod recovery;
pub mod render_journal;
pub mod routes;
pub mod runs;
pub mod safetensors_check;
pub mod saving;
pub mod scene_examples;
pub mod scene_packages;
pub mod scene_watch;
pub mod secrets;
pub mod self_client;
pub mod server;
pub mod service;
pub mod session;
pub mod settings;
pub mod smooth;
pub mod spawn_core;
pub mod speed_routes;
pub mod status;
pub mod stills;
pub mod styles;
pub mod subtitles;
pub mod techniques;
pub mod timelines;
pub mod track;
pub mod usage;
pub mod vfx;
pub mod work;

pub use agents::{AGENT_PROMPT, AgentRegistry};
pub use errors::{ApiError, ApiResult};
pub use events::{AgentInfo, CoreEvent, EventBus};
pub use jobs::{Job, JobCtx, JobError, JobSpec, JobState, Jobs, Lane};
pub use mcp_launch::{McpLaunch, McpLaunchOpts, mcp_launch_command, mcp_launch_command_with};
pub use process::{SpawnSpec, Spawner, real_spawner};
pub use server::{
    AppState, CoreHandle, CoreOpts, DEFAULT_PORT, StartError, WsListener, before_exit,
    resolve_resource, resolve_scene_runtime, resolve_studio_dist, start_core,
};
pub use service::{ProjectService, ServiceOpts};
pub use spawn_core::{StartDetachedCoreOpts, core_launch_command, start_detached_core};
