//! Versioned, lock-aware edit operations: port of `packages/project/src/ops.ts`.
//!
//! Ops arrive as untrusted JSON (HTTP, MCP, history files), and the TS core checks them at run time in a fixed
//! order, so which error a malformed op gets (code and item) depends on the state. To reproduce that exactly the
//! engine reads each op as a `serde_json::Value` ([`apply_json`]); the typed [`Op`] is the Rust-side builder and
//! the type of every inverse, and [`apply`] serializes it before running the same engine.
//!
//! A batch is all-or-nothing. It runs in place on `&mut State`; every primitive mutation is journaled and a
//! failing op rolls the journal back, so nothing is cloned up front (the 5,000-item track stays cheap).
mod engine;
mod types;

pub use engine::{apply, apply_json, holds, room_after, with_ids};
pub use types::*;
