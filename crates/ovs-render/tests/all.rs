//! Every integration test of this crate in one binary: linking one test binary against the crate, not one per
//! file, is most of the time a full test run takes. Each file is a module; the helpers they share are declared
//! here once.

mod common;

mod adjust_parity;
mod caption_stack;
mod caption_words;
mod captions;
mod clean;
mod color_parity;
mod combos;
mod compressed_sound;
mod conformance_graph;
mod conformance_picture;
mod conformance_resolve;
mod conformance_values;
mod cut_edges;
mod cut_parity;
mod cuts;
mod cuts_below;
mod effect_builtins;
mod effect_probe;
mod effect_pump;
mod effect_worker;
mod formats;
mod grade;
mod graph;
mod held_picture;
mod js_num;
mod late_sound;
mod level;
mod many_sounds;
mod motion_blur;
mod output_colour;
mod pick;
mod preflight;
mod render_scene;
mod render_timeline;
mod resolve;
mod scene_bundle;
mod scene_examples;
mod scene_net;
mod smoke;
mod sound;
mod sparse_pictures;
mod speed_media;
mod speed_sound;
mod square_pixels;
mod steady;
mod tone;
