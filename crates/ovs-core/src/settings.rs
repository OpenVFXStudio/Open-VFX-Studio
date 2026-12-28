//! User settings in the OVS home dir (`<OVS home>/settings.json`), port of `settings.ts`.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::variants::Quality;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentChoice {
    /// The person's own Claude Code, run in the in-app chat.
    Claude,
    /// The person's own Codex, run in the in-app chat.
    Codex,
    /// The person's own Antigravity (Google's `agy`), run in the in-app chat.
    Antigravity,
    /// `custom_command`: the command of any agent that speaks the Agent Client Protocol, run in the in-app chat.
    Custom,
}

/// Where the user talks to an agent: the tab of the agent window. It opens there again, and review comments go there.
/// It is not a lock: who may edit is [`crate::chat::ChatHub::claim`]'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Talk {
    /// In OVS, with [`Settings::agent`].
    #[default]
    Here,
    /// In the agent's own app, connected over MCP.
    OwnApp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// The agent of the chat in OVS.
    pub agent: AgentChoice,
    #[serde(default)]
    pub talk: Talk,
    pub custom_command: Option<String>,
    /// Approve the in-app agent's OVS tool calls without asking (every OVS edit is undoable). Others always ask.
    pub auto_approve_ovs_tools: bool,
    /// How the in-app Claude Code pays: the user's Claude plan (its own sign-in) or a stored Anthropic API key.
    pub claude_auth: ClaudeAuth,
    /// The model the person picked for Claude Code here. `None`: the one of its own settings, which OVS never writes.
    #[serde(default)]
    pub claude_model: Option<String>,
    /// The same for Codex.
    #[serde(default)]
    pub codex_model: Option<String>,
    /// How much Claude Code is to think here (`low` … `max`). `None`: as its own settings say, which OVS never writes.
    #[serde(default)]
    pub claude_effort: Option<String>,
    /// The same for Codex.
    #[serde(default)]
    pub codex_effort: Option<String>,
    /// The model and how much it is to think, for Antigravity.
    #[serde(default)]
    pub antigravity_model: Option<String>,
    #[serde(default)]
    pub antigravity_effort: Option<String>,
    /// The user develops OVS itself with their agent (spec: developer mode). Off by default.
    #[serde(default)]
    pub developer_mode: bool,
    /// Which variants of a model family to install and run: the best that fits, a balance, or the fastest.
    pub model_quality: Quality,
    /// Minutes an unused model engine keeps its memory; 0 = until OVS closes.
    pub engine_idle_minutes: u32,
    /// The share of system RAM models may use (parked parts, and what an install plans with).
    pub engine_ram_share: f64,
    /// An agent's recording starts without asking the user first (the recording bar still shows it). Off by default;
    /// only the user changes it.
    #[serde(default)]
    pub record_without_asking: bool,
    /// What an agent asks to install (models OVS has not verified, ones it made, add-ons, npm packages) installs at
    /// once, as if the user had said yes ([`crate::models::allowed`]). Off by default; only the user changes it.
    #[serde(default)]
    pub install_without_asking: bool,
    /// Add-on searches list adult ones (Hugging Face's `not-for-all-audiences` tag, or a name that says so). Off by
    /// default; only the user changes it.
    #[serde(default)]
    pub show_adult_addons: bool,
    /// The model the person picked for a tool's job (`remove-object`, `cut-out`), when several can do it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub job_models: BTreeMap<String, String>,
    /// The ums to look for, only for the languages the person changed ([`crate::fillers`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fillers: BTreeMap<String, Vec<String>>,
}

impl Settings {
    /// The model picked for an agent.
    pub fn model_of(&self, agent: AgentChoice) -> Option<&String> {
        match agent {
            AgentChoice::Claude => self.claude_model.as_ref(),
            AgentChoice::Codex => self.codex_model.as_ref(),
            AgentChoice::Antigravity => self.antigravity_model.as_ref(),
            AgentChoice::Custom => None,
        }
    }

    /// How much an agent is to think.
    pub fn effort_of(&self, agent: AgentChoice) -> Option<&String> {
        match agent {
            AgentChoice::Claude => self.claude_effort.as_ref(),
            AgentChoice::Codex => self.codex_effort.as_ref(),
            AgentChoice::Antigravity => self.antigravity_effort.as_ref(),
            AgentChoice::Custom => None,
        }
    }
}

/// Minutes the engine idles before it stops, by default.
pub const DEFAULT_IDLE_MINUTES: u32 = 15;
/// The default share of system RAM models may use.
pub const DEFAULT_RAM_SHARE: f64 = 0.5;
/// The most the settings page offers ("More").
pub const MOST_RAM_SHARE: f64 = 0.75;
/// What the settings screen offers (the API accepts only these).
pub const IDLE_CHOICES: [u32; 4] = [5, 15, 60, 0];
pub const RAM_SHARE_CHOICES: [f64; 3] = [0.25, 0.5, 0.75];

/// What the in-app Claude Code runs on. A stored key is used only with `ApiKey`: on the plan it would silently move the
/// billing to pay-per-use API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClaudeAuth {
    Plan,
    ApiKey,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            agent: AgentChoice::Claude,
            talk: Talk::Here,
            custom_command: None,
            auto_approve_ovs_tools: true,
            claude_auth: ClaudeAuth::Plan,
            claude_model: None,
            codex_model: None,
            claude_effort: None,
            codex_effort: None,
            antigravity_model: None,
            antigravity_effort: None,
            developer_mode: false,
            model_quality: Quality::default(),
            engine_idle_minutes: DEFAULT_IDLE_MINUTES,
            engine_ram_share: DEFAULT_RAM_SHARE,
            record_without_asking: false,
            install_without_asking: false,
            show_adult_addons: false,
            job_models: BTreeMap::new(),
            fillers: BTreeMap::new(),
        }
    }
}

pub fn settings_file(home: &Path) -> PathBuf {
    home.join("settings.json")
}

/// Unknown or malformed values fall back to the defaults field by field. Blocking.
pub fn load_settings(home: &Path) -> Settings {
    let Ok(text) = std::fs::read_to_string(settings_file(home)) else {
        return Settings::default();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return Settings::default();
    };
    let agent = match v.get("agent").and_then(Value::as_str) {
        Some("claude") => AgentChoice::Claude,
        Some("codex") => AgentChoice::Codex,
        Some("antigravity") => AgentChoice::Antigravity,
        Some("custom") => AgentChoice::Custom,
        _ => AgentChoice::Claude,
    };
    // Until 0.1.x the agent and the place were one choice, whose "external" meant an agent in its own app.
    let talk = match v.get("talk").and_then(Value::as_str) {
        Some("ownApp") => Talk::OwnApp,
        Some("here") => Talk::Here,
        _ if v.get("agent").and_then(Value::as_str) == Some("external") => Talk::OwnApp,
        _ => Talk::Here,
    };
    let custom_command = v
        .get("customCommand")
        .and_then(Value::as_str)
        .map(str::to_string);
    let auto_approve_ovs_tools = v
        .get("autoApproveOvsTools")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let claude_auth = match v.get("claudeAuth").and_then(Value::as_str) {
        Some("apiKey") => ClaudeAuth::ApiKey,
        _ => ClaudeAuth::Plan,
    };
    let model = |field: &str| {
        let id = v.get(field).and_then(Value::as_str)?;
        crate::agent_link::is_model_id(id).then(|| id.to_string())
    };
    let effort = |field: &str| {
        let word = v.get(field).and_then(Value::as_str)?;
        crate::agent_link::is_effort(word).then(|| word.to_string())
    };
    let developer_mode = v
        .get("developerMode")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let model_quality = match v.get("modelQuality").and_then(Value::as_str) {
        Some("best") => Quality::Best,
        Some("fastest") => Quality::Fastest,
        _ => Quality::Balanced,
    };
    let engine_idle_minutes = v
        .get("engineIdleMinutes")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(DEFAULT_IDLE_MINUTES);
    let engine_ram_share = v
        .get("engineRamShare")
        .and_then(Value::as_f64)
        .filter(|x| *x > 0.0 && *x <= 1.0)
        .unwrap_or(DEFAULT_RAM_SHARE);
    let record_without_asking = v
        .get("recordWithoutAsking")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let install_without_asking = v
        .get("installWithoutAsking")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let show_adult_addons = v
        .get("showAdultAddons")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let job_models = (v
        .get("jobModels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten())
    .filter_map(|(job, id)| Some((job.clone(), id.as_str()?.to_string())))
    .collect();
    let fillers = v
        .get("fillers")
        .and_then(|f| serde_json::from_value(f.clone()).ok())
        .unwrap_or_default();
    Settings {
        agent,
        talk,
        custom_command,
        auto_approve_ovs_tools,
        claude_auth,
        claude_model: model("claudeModel"),
        codex_model: model("codexModel"),
        claude_effort: effort("claudeEffort"),
        codex_effort: effort("codexEffort"),
        antigravity_model: model("antigravityModel"),
        antigravity_effort: effort("antigravityEffort"),
        developer_mode,
        model_quality,
        engine_idle_minutes,
        engine_ram_share,
        record_without_asking,
        install_without_asking,
        show_adult_addons,
        job_models,
        fillers,
    }
}

/// Blocking.
pub fn save_settings(home: &Path, s: &Settings) -> io::Result<()> {
    let text = serde_json::to_string_pretty(s).map_err(io::Error::other)?;
    ovs_disk::write_whole(&settings_file(home), text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::variants::Quality;

    fn temp_home(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "ovs-settings-{tag}-{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn settings_round_trip_model_engine_fields() {
        let home = temp_home("round");
        let d = load_settings(&home);
        assert_eq!(d.model_quality, Quality::Balanced);
        assert_eq!(d.engine_idle_minutes, 15);
        assert_eq!(d.engine_ram_share, 0.5);
        let s = Settings {
            model_quality: Quality::Best,
            engine_idle_minutes: 0,
            engine_ram_share: 0.75,
            ..d
        };
        save_settings(&home, &s).unwrap();
        let text = std::fs::read_to_string(settings_file(&home)).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["modelQuality"], "best");
        assert_eq!(v["engineIdleMinutes"], 0);
        assert_eq!(v["engineRamShare"], 0.75);
        assert_eq!(load_settings(&home), s);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn malformed_model_engine_fields_fall_back_one_by_one() {
        let home = temp_home("bad");
        std::fs::write(
            settings_file(&home),
            r#"{"agent":"codex","modelQuality":"ultra","engineIdleMinutes":-3,"engineRamShare":9}"#,
        )
        .unwrap();
        let s = load_settings(&home);
        assert_eq!(s.agent, AgentChoice::Codex);
        assert_eq!(s.model_quality, Quality::Balanced);
        assert_eq!(s.engine_idle_minutes, 15);
        assert_eq!(s.engine_ram_share, 0.5);
        std::fs::write(
            settings_file(&home),
            r#"{"modelQuality":"fastest","engineIdleMinutes":"soon","engineRamShare":0.25}"#,
        )
        .unwrap();
        let s = load_settings(&home);
        assert_eq!(s.model_quality, Quality::Fastest);
        assert_eq!(s.engine_idle_minutes, 15);
        assert_eq!(s.engine_ram_share, 0.25);
        let _ = std::fs::remove_dir_all(&home);
    }
}
