//! Every integration test of this crate in one binary: linking one test binary against the crate, not one per
//! file, is most of the time a full test run takes. Each file is a module; the helpers they share are declared
//! here once. `missing_tool.rs` changes process-wide state, so it stays a binary of its own.

mod aside;
mod colour;
mod cuts;
mod follow;
mod frames;
mod hdr;
mod loudness;
mod media;
mod pipes;
#[cfg(windows)]
mod removal;
mod reverse;
mod smoke;
mod stall;
mod track;
mod windows_encoder;
