//! Every integration test of this crate in one binary: linking one test binary against the crate, not one per
//! file, is most of the time a full test run takes. Each file is a module; the helpers they share are declared
//! here once.

mod models;
mod recording;
mod said;
mod session;
mod sound;
mod stills;
mod styles_tools;
mod subtitles;
mod timeline;
mod timelines;
