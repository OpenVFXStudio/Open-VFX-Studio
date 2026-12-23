//! How a picture, or a part of it, moves from frame to frame: measured by OVS itself, with no model and no library.
//! Small grey frames (`frames`), patches followed from one frame to the next (`flow`), and the one shift, turn and size
//! most patches agree on (`fit`). Steadying a shaky clip stands on it ([`steady`], [`warp_rgba`]). Plan:
//! Open-VFX-Studio-dev plans/2026-12-23-pro-track.
mod cuts;
mod fit;
mod flow;
mod follow;
mod frames;
mod motion;
mod moves;
mod points;
pub mod steady;
mod warp;

pub use cuts::cuts_in;
pub use fit::{Fit, Pair, fit_points};
pub use flow::Grey;
pub use follow::{FollowReq, Followed, Step, follow_area};
pub use frames::{SMALL_SIDE, small_size};
pub use motion::Motion;
pub use moves::{
    Move, Moves, MovesReq, Progress, moves_dir, moves_kept, moves_of, moves_read, picture_moves,
};
pub use points::{Seen, follow_points};
pub use warp::warp_rgba;
