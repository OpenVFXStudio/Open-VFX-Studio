//! Core answers cut to what an agent needs: a job without its whole log, a project as a summary. The core's HTTP API
//! gives them whole; the studio reads that.
use serde_json::{Value, json};

/// Log lines an agent gets unasked: the last ones.
const LOG_LAST: usize = 20;
/// Of a job that failed also this many earlier lines that name an error, and this many from its last traceback on.
const LOG_ERRORS: usize = 20;
const LOG_TRACE: usize = 40;
/// A longer line loses its middle.
const LINE_MAX: usize = 400;

/// A job with the end of its log: progress bars come down to their last state, and of a job that failed the earlier
/// lines that explain it stay too. `logLeftOut` counts the lines that are not there. A log this short already is given
/// as it is.
pub(crate) fn short_job(mut job: Value) -> Value {
    let Some(log) = job["log"].as_array() else {
        return job;
    };
    let all: Vec<String> = log
        .iter()
        .map(|l| l.as_str().map_or_else(|| l.to_string(), one_line))
        .collect();
    // Of bars one after the other the last says it all.
    let shown: Vec<usize> = (0..all.len())
        .filter(|&i| !(is_bar(&all[i]) && all.get(i + 1).is_some_and(|n| is_bar(n))))
        .collect();
    let last = shown.len().saturating_sub(LOG_LAST);
    let mut keep = vec![false; shown.len()];
    keep[last..].fill(true);
    if job["state"] == "failed" {
        let line = |k: usize| all[shown[k]].as_str();
        let errors = (0..last).rev().filter(|&k| names_an_error(line(k)));
        for k in errors.take(LOG_ERRORS).collect::<Vec<_>>() {
            keep[k] = true;
        }
        if let Some(from) = (0..last)
            .rev()
            .find(|&k| line(k).trim_start().starts_with("Traceback"))
        {
            let to = shown.len().min(from + LOG_TRACE);
            keep[from..to].fill(true);
        }
    }
    let kept: Vec<&String> = shown
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(&i, _)| &all[i])
        .collect();
    let left_out = all.len() - kept.len();
    job["log"] = json!(kept);
    if left_out > 0 {
        job["logLeftOut"] = json!(left_out);
    }
    job
}

/// A line as a terminal would show it in the end (a bar redraws itself after a `\r`), its middle cut when it is long.
pub(crate) fn one_line(l: &str) -> String {
    let l = l
        .rsplit('\r')
        .find(|p| !p.trim().is_empty())
        .unwrap_or_default();
    let n = l.chars().count();
    if n <= LINE_MAX {
        return l.to_string();
    }
    let half = LINE_MAX / 2;
    let head: String = l.chars().take(half).collect();
    let tail: String = l.chars().skip(n - half).collect();
    format!("{head} … {} characters … {tail}", n - 2 * half)
}

/// A tqdm progress bar: `Denoising:  45%|████▌     | 9/20 [00:03<00:04]`.
fn is_bar(l: &str) -> bool {
    l.contains("%|") || l.contains("it/s]") || l.contains("s/it]")
}

fn names_an_error(l: &str) -> bool {
    let l = l.to_lowercase();
    ["error", "exception", "failed", "out of memory", "refused"]
        .iter()
        .any(|w| l.contains(w))
}

/// An opened project (`{dir, project}`) in a few lines, `sequences` being its sequences as the core has them.
pub(crate) fn project_summary(opened: &Value, sequences: &[Value]) -> Value {
    let p = &opened["project"];
    let fps = p["fps"].as_f64().filter(|f| *f > 0.0).unwrap_or(30.0);
    let count = |v: &Value| v.as_array().map_or(0, Vec::len);
    let seqs: Vec<Value> = sequences
        .iter()
        .map(|s| {
            let tracks = s["tracks"].as_array().map_or(&[][..], Vec::as_slice);
            let items = || tracks.iter().flat_map(|t| t["items"].as_array().into_iter().flatten());
            let end = items().map(end_of).max().unwrap_or(0);
            let comments = s["comments"].as_array().into_iter().flatten();
            let mut out = json!({
                "id": s["id"], "name": s["name"],
                "lengthSec": (end as f64 / fps * 1000.0).round() / 1000.0,
                "tracks": tracks.len(), "clips": items().count(), "markers": count(&s["markers"]),
                "pendingComments": comments.filter(|c| c["status"] == "pending" || c["status"] == "sent").count(),
            });
            if let Some(size) = s["size"].as_object() {
                for k in ["width", "height"] {
                    out[k] = size[k].clone();
                }
            }
            for (key, id) in [("open", &opened["openSequence"]), ("main", &p["mainSequence"])] {
                if s["id"] == *id {
                    out[key] = json!(true);
                }
            }
            out
        })
        .collect();
    json!({
        "dir": opened["dir"], "name": p["name"], "width": p["width"], "height": p["height"], "fps": p["fps"],
        "sequences": seqs,
        "assets": p["assets"].as_object().map_or(0, serde_json::Map::len),
        "next": "The project is open. get_timeline has its tracks and items, list_assets its media, get_pending_edits \
                 the user's comments, get_project everything.",
    })
}

/// The frame an item ends at (a clip without speed has no `duration`).
fn end_of(it: &Value) -> i64 {
    let n = |k: &str| it[k].as_i64();
    let len = n("duration").or_else(|| Some(n("out")? - n("in")?));
    n("start").unwrap_or(0) + len.unwrap_or(0)
}
