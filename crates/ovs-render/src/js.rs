//! JavaScript number semantics the filter-graph text depends on. The one implementation lives in
//! [`ovs_media::js`] (the lowest crate that formats numbers for ffmpeg); re-exported here to keep this crate's API.
pub use ovs_media::js::{js_json_number, js_num, js_round};
