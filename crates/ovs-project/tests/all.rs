//! Every integration test of this crate in one binary: linking one test binary against the crate, not one per
//! file, is most of the time a full test run takes. Each file is a module; the helpers they share are declared
//! here once.

mod common;

mod caption_words;
mod chapters;
mod conformance_cut;
mod conformance_effect_header;
mod conformance_grade;
mod conformance_history;
mod conformance_keys;
mod conformance_ops;
mod conformance_plan;
mod conformance_timemap;
mod cuts;
mod damaged;
mod effect_page;
mod golden_folder;
mod half_saved;
mod history;
mod names;
mod ops;
mod otio;
mod presets;
mod schema;
mod smoke;
mod store;
mod style_pin;
mod subtitles;
mod timemap;
