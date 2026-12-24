//! What is Google's own in the Agent Client Protocol as `agy acp` speaks it (`acp.rs` has the protocol; tried with 1.6.4),
//! and what its program prints about itself.
//!
//! It does not work in the project's folder. Without a terminal it runs what a folder it works in names (`.agents`: hooks,
//! tool servers) and asks nobody, for a folder added to the session too, and there is no switch against it; OVS opens
//! projects made by others. So it works in a folder of OVS's own and is told in words where the project is.
use std::ffi::OsString;
use std::path::Path;

use serde_json::{Value, json};

use super::status::SignInState;
use super::{EFFORT, ModelChoice, is_model_id, is_ovs_tool_name, one_line};

/// OVS's tools in its session. Not `ovs`: a person who uses OVS from Antigravity's own app has a server of that name, and
/// the program would give this one another.
pub const SERVER: &str = "ovs_app";

/// The one sign-in OVS offers. The program's others are a key and a company's cloud, both set up outside OVS.
pub const GOOGLE: &str = "oauth-personal";

pub fn args() -> Vec<OsString> {
    vec!["acp".into()]
}

/// A key of the person's shell never counts, so who pays is what the window says.
pub fn env() -> (Vec<(OsString, OsString)>, Vec<OsString>) {
    let lose = ["GEMINI_API_KEY", "GOOGLE_API_KEY"];
    (Vec::new(), lose.iter().map(OsString::from).collect())
}

/// Added to OVS's guide. `project`: the open project's folder, `None` on the welcome screen.
pub fn note(project: Option<&Path>) -> String {
    let place = project.map(|p| {
        format!(
            "The open project's folder is {}. You do not start in it: your working folder is an empty one of OVS's. Name files of the project by their whole path.\n\n",
            p.display()
        )
    });
    format!(
        "\n\n{}OVS's tools are on the MCP server `{SERVER}`: where OVS says `mcp__ovs__<tool>`, call <tool> of `{SERVER}`. If there is a server named `ovs` too, do not use it: it is for chats outside this window.",
        place.unwrap_or_default()
    )
}

/// The program's words for how much to think, from little to much.
const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The best of a list of names. Google's list has its best model at the top, the better the plan; what stands before a
/// Gemini is no model but two that work as one.
fn best<'a>(mut names: impl Iterator<Item = &'a str>) -> Option<usize> {
    names.position(|n| n.starts_with("Gemini"))
}

/// What `agy models` prints: a line for each model and effort, `gemini-helium-high<tab>Gemini Helium (High)`.
pub fn models(said: &str) -> Vec<ModelChoice> {
    let mut all: Vec<ModelChoice> = Vec::new();
    for line in said.lines() {
        let Some((id, name)) = line.split_once('\t') else {
            continue;
        };
        let (id, name) = (id.trim(), name.trim());
        if !is_model_id(id) || name.is_empty() {
            continue;
        }
        // Only when the name has it in brackets: a model may be called so itself.
        let split = name
            .strip_suffix(')')
            .and_then(|n| n.rsplit_once(" ("))
            .zip(id.rsplit_once('-'))
            .filter(|(_, (_, e))| EFFORTS.contains(e));
        let (id, name, effort) = match split {
            Some(((name, _), (id, effort))) => (id, name, Some(effort)),
            None => (id, name, None),
        };
        let at = all.iter().position(|m| m.id == id).unwrap_or_else(|| {
            all.push(ModelChoice {
                id: id.into(),
                name: one_line(name, 60),
                model: id.into(),
                efforts: Vec::new(),
                effort: None,
                recommended: false,
                older: false,
            });
            all.len() - 1
        });
        all[at].efforts.extend(effort.map(str::to_string));
    }
    for m in &mut all {
        m.efforts
            .sort_by_key(|e| EFFORTS.iter().position(|x| x == e));
        m.effort = m
            .efforts
            .iter()
            .any(|e| e == EFFORT)
            .then(|| EFFORT.to_string());
    }
    if let Some(i) = best(all.iter().map(|m| m.name.as_str())) {
        all[i].recommended = true;
    }
    all
}

/// `agy login --status`: success and `Signed in as … (Google OAuth).`, else 1.
pub fn sign_in(code: Option<i32>, said: &str) -> (SignInState, Option<&'static str>) {
    let said = said.to_lowercase();
    match code {
        Some(0) if said.contains("api key") => (SignInState::SignedIn, Some("key")),
        Some(0) if said.contains("google oauth") => (SignInState::SignedIn, Some("plan")),
        Some(0) => (SignInState::SignedIn, None),
        Some(1) => (SignInState::SignedOut, None),
        _ => (SignInState::Unknown, None),
    }
}

/// The OVS tool a call is of, and what it is given. By the server the program names, never by a title: that can say anything.
pub fn own_tool(call: &Value) -> Option<(&str, &Value)> {
    let input = &call["rawInput"];
    if call["name"] != "call_mcp_tool" || input["ServerName"] != SERVER {
        return None;
    }
    let tool = input["ToolName"].as_str()?;
    is_ovs_tool_name(tool).then_some((tool, &input["Arguments"]))
}

/// Whether a step is the program reading its own copy of a tool or of a tool's answer: no step of the work.
pub fn own_reading(update: &Value) -> bool {
    let path = update["title"]
        .as_str()
        .and_then(|t| t.strip_prefix("File "));
    update["kind"] == "read"
        && path.is_some_and(|p| {
            ["mcp/", "brain/"].iter().any(|dir| {
                p.split_once(&format!("/.gemini/antigravity-cli/{dir}"))
                    .is_some_and(|(_, rest)| !rest.split('/').any(|x| x == ".."))
            })
        })
}

/// What is set of a session before the first message, in this order: a model has its own efforts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Model,
    Effort,
    /// It asks before it changes something, whatever the person's own settings for the program say.
    Mode,
}

impl Setting {
    pub const ALL: [Setting; 3] = [Setting::Model, Setting::Effort, Setting::Mode];

    fn id(self) -> &'static str {
        match self {
            Setting::Model => "model",
            Setting::Effort => "thought_level",
            Setting::Mode => "mode",
        }
    }

    /// What to ask of the program, if it is not so already and can be. `options`: the session's `configOptions`.
    pub fn change(self, options: &Value, chosen: Option<&str>) -> Option<Value> {
        let o = option(options, self.id())?;
        let values: Vec<&str> = choices(o).filter_map(|v| v["value"].as_str()).collect();
        let usual = match self {
            // Google's list has its best model at the top.
            Setting::Model => best(choices(o).map(|v| v["name"].as_str().unwrap_or("")))
                .and_then(|i| choices(o).nth(i)?["value"].as_str()),
            Setting::Effort => Some(EFFORT),
            Setting::Mode => Some("default"),
        };
        let want = chosen
            .filter(|c| values.contains(c))
            .or(usual)
            .filter(|w| values.contains(w))?;
        (o["currentValue"] != want).then(|| json!({ "configId": self.id(), "value": want }))
    }
}

/// The name of the model that answers.
pub fn model_name(options: &Value) -> Option<String> {
    let o = option(options, Setting::Model.id())?;
    let now = choices(o).find(|v| v["value"] == o["currentValue"])?;
    Some(one_line(now["name"].as_str()?, 60))
}

fn option<'a>(options: &'a Value, id: &str) -> Option<&'a Value> {
    options.as_array()?.iter().find(|o| o["id"] == id)
}

fn choices(option: &Value) -> impl Iterator<Item = &Value> {
    option["options"].as_array().into_iter().flatten()
}
