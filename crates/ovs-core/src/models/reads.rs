//! Where the engine reads a recording from. In one of slides or of a still window the picture shown at a time may lie
//! long before it ([`ovs_media::stills`]): the core works out the read and hands it over, so the engine needs no rule of
//! its own (`engine/ovs_engine/frames.py`).
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::jobs::JobError;

/// `inputs` with `source.read = {ss, t, filters}`, when `source` is a file whose pictures may come unevenly
/// ([`ovs_media::Probe::sparse`]): the seconds `fromSec` to `toSec` at `fps`, or the one picture at `atSec`.
pub(crate) async fn with_read(inputs: &Map<String, Value>) -> Result<Map<String, Value>, JobError> {
    let mut inputs = inputs.clone();
    let sec = |k: &str| inputs.get(k).and_then(Value::as_f64);
    let fps = sec("fps").filter(|f| *f > 0.0).unwrap_or(30.0);
    let frame = |sec: f64| (sec * fps).round() as i64;
    let (first, frames) = match (sec("fromSec"), sec("toSec"), sec("atSec")) {
        (Some(from), Some(to), _) => (frame(from), frame(to - from).max(1)),
        (_, _, Some(at)) => (frame(at), 1),
        _ => return Ok(inputs),
    };
    let Some(source) = inputs.get_mut("source").and_then(Value::as_object_mut) else {
        return Ok(inputs);
    };
    let Some(file) = source.get("path").and_then(Value::as_str).map(Path::new) else {
        return Ok(inputs);
    };
    if ovs_media::picture_facts(file).is_some_and(|f| f.sparse) {
        let r = ovs_media::read_shown(file, first.max(0), frames, fps)
            .await
            .map_err(JobError::failed)?;
        source.insert(
            "read".into(),
            json!({ "ss": r.ss, "t": r.t, "filters": r.filters }),
        );
    }
    Ok(inputs)
}
