//! Steadying a shaky clip (spec: Open-VFX-Studio-dev specs/2026-12-23-0.2.0-additions-design §1; plan
//! 2026-12-23-pro-track). OVS measures how the picture moves itself (`ovs_media::track`): no model, nothing to install.
//!
//! Following something in a clip, for what is pinned to it (`follow`, `pin`): by the picture itself, or by the person's
//! own models (`object`).
mod camera;
pub mod follow;
mod object;
mod pin;
pub mod preview;
pub mod routes;
pub mod steady;

/// The job kind of what the preview plays (the studio finds its line by it).
pub const PREVIEW_KIND: &str = "steady-preview";
/// The job kind of measuring a clip to steady it.
pub const STEADY_KIND: &str = "steady";
/// The job kind of following something.
pub const FOLLOW_KIND: &str = "follow";
