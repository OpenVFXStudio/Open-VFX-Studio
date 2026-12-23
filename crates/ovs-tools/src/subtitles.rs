//! Subtitle files (spec 2026-12-23-subtitle-files): the core reads and writes them, `/api/subtitles/*`.
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg_num, arg_str, fail, frames, json_result};
use crate::timeline::find_track;
use crate::{ClientError, Core};
use rmcp::model::CallToolResult;

/// Whether a file's name says that it holds subtitles.
pub(crate) fn is_subtitles(path: &str) -> bool {
    let ext = Path::new(path).extension().unwrap_or_default();
    ["srt", "vtt"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

impl ToolSession {
    /// `set_captions` with `file`: the lines of a subtitle file, on tracks of their own.
    pub(crate) async fn import_captions<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        if let Some(k) = ["lines", "look", "track"]
            .iter()
            .find(|k| a.contains_key(**k))
        {
            return Ok(fail(format!(
                "Invalid: file goes without {k}: bring the file in first, then change its lines or look."
            )));
        }
        let run = match self.pick_run(a) {
            Ok(r) => r,
            Err(m) => return Ok(fail(m)),
        };
        let (fps, main) = self.fps_info(c).await?;
        let mut body = json!({
            "path": a["file"], "actor": self.actor(),
            "sequence": arg_str(a, "sequence").filter(|s| !s.is_empty()).unwrap_or(main),
            "at": frames(arg_num(a, "atSec").unwrap_or(0.0), fps),
        });
        if let Some(e) = a.get("encoding") {
            body["encoding"] = e.clone();
        }
        if let Some(r) = run {
            body["runId"] = json!(r);
        }
        let mut r = c
            .request("POST", "/api/subtitles/import", Some(&body))
            .await?;
        for (from, to) in [("start", "startSec"), ("end", "endSec")] {
            if let Some(f) = r.as_object_mut().and_then(|o| o.remove(from)) {
                let sec = f.as_f64().unwrap_or_default() / fps;
                r[to] = json!((sec * 1000.0).round() / 1000.0);
            }
        }
        Ok(json_result(&r))
    }

    pub(crate) async fn export_captions<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let mut body = json!({ "path": a["path"], "actor": self.actor(), "sequence": seq });
        if let Some(want) = arg_str(a, "track") {
            match find_track(&self.sequence(c, &seq).await?, &want) {
                Ok(t) => body["tracks"] = json!([t.id]),
                Err(e) => return Ok(fail(e)),
            }
        }
        let (from, to) = (arg_num(a, "startSec"), arg_num(a, "endSec"));
        if from.is_some() || to.is_some() {
            let fps = self.fps_info(c).await?.0;
            body["range"] = json!({ "in": frames(from.unwrap_or(0.0), fps) });
            if let Some(s) = to {
                body["range"]["out"] = json!(frames(s, fps));
            }
        }
        let r = c
            .request("POST", "/api/subtitles/export", Some(&body))
            .await?;
        Ok(json_result(&r))
    }
}
