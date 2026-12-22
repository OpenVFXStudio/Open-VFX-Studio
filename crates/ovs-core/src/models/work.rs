//! Which earlier jobs a generation or a pipeline may be timed by. "The last pipeline took five minutes" says nothing of
//! one with other models, so a job's time is looked up by what decides it: the model or the pipeline's code, its models
//! and add-ons, and the inputs that change the work. How much of it there is (pixels, frames, steps, the length of
//! what it reads) is its size, by which an earlier time is scaled.
use ovs_project::Project;
use serde_json::{Map, Value};

use super::recipe::Recipe;

/// Inputs the work grows with, one for one (nearly): their product is the size.
const AMOUNTS: [&str; 11] = [
    "width",
    "height",
    "frames",
    "num_frames",
    "seconds",
    "duration",
    "steps",
    "num_inference_steps",
    "count",
    "takes",
    "loops",
];
/// A text this short and in one piece is a setting ("720p", "9:16"); a longer one is what the picture shows.
const SETTING: usize = 16;

/// Jobs with the same `like` do the same work, `size` of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Work {
    pub like: String,
    pub size: f64,
}

/// How long the project's asset `id` is, in frames (a picture: 1).
fn frames_of(project: &Project, id: &str) -> f64 {
    project
        .assets
        .get(id)
        .map_or(1.0, |a| a.duration_frames.max(1) as f64)
}

/// The work of a generation: `inputs` as its recipe card keeps them (an asset by its id).
pub fn of_generation(
    r: &Recipe,
    addons: usize,
    inputs: &Map<String, Value>,
    project: &Project,
) -> Work {
    let mut size = 1.0;
    let mut like = vec![format!("generate {} +{addons}", r.id)];
    for i in &r.inputs {
        let v = match inputs.get(&i.id) {
            None | Some(Value::Null) => continue,
            Some(v) => v,
        };
        match (i.kind.as_str(), v) {
            (_, Value::Number(n)) if AMOUNTS.contains(&i.id.as_str()) => {
                size *= n.as_f64().unwrap_or(1.0).max(1e-6);
                like.push(i.id.clone());
            }
            // Speech takes as long as its text.
            ("text", Value::String(t)) if r.kind == "audio" => {
                size *= t.trim().chars().count().max(1) as f64;
                like.push(i.id.clone());
            }
            ("asset", Value::String(id)) => {
                size *= frames_of(project, id);
                like.push(i.id.clone());
            }
            ("choice", v) | (_, v @ Value::Bool(_)) => like.push(format!("{}={v}", i.id)),
            // A seed, a strength, a prompt: the same work.
            _ => {}
        }
    }
    Work {
        like: like.join(" "),
        size,
    }
}

/// The work of a pipeline: its code (`sha256`), `models` and `addons`, and `inputs` with each asset as `{asset: id}`.
/// Every number the code reads counts (it may be how many pictures it makes), but for the seed.
pub fn of_pipeline(
    sha256: &str,
    models: &[String],
    addons: &[String],
    inputs: &Map<String, Value>,
    project: &Project,
) -> Work {
    let mut size = 1.0;
    let mut shape = String::new();
    shape_of(
        "",
        &Value::Object(inputs.clone()),
        project,
        &mut size,
        &mut shape,
    );
    let what = format!("{sha256} {} {} {shape}", models.join(","), addons.join(","));
    Work {
        like: format!("pipeline {}", crate::pipelines::run::code_sha(&what)),
        size,
    }
}

fn shape_of(name: &str, v: &Value, project: &Project, size: &mut f64, out: &mut String) {
    match v {
        _ if name == "seed" => {}
        Value::Number(n) if AMOUNTS.contains(&name) => {
            *size *= n.as_f64().unwrap_or(1.0).max(1e-6);
            out.push('#');
        }
        Value::String(t) if t.chars().count() > SETTING || t.contains(char::is_whitespace) => {
            out.push('"');
        }
        Value::Array(a) => {
            out.push('[');
            for x in a {
                shape_of("", x, project, size, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::Object(o) => {
            if let (1, Some(id)) = (o.len(), o.get("asset").and_then(Value::as_str)) {
                *size *= frames_of(project, id);
                out.push('@');
                return;
            }
            out.push('{');
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            for k in keys {
                out.push_str(k);
                out.push(':');
                shape_of(k, &o[k], project, size, out);
                out.push(',');
            }
            out.push('}');
        }
        other => out.push_str(&other.to_string()),
    }
}
