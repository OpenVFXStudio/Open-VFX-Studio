//! Styles: a saved, versioned "how a video is made" — a document, named prompt words, optional data, up to 12 reference
//! pictures and a needs list — kept per user in `<home>/styles/` ([`store`]). Nothing in a style is run: the studio
//! shows its document as text, and the agent reads it. The API is [`routes`]; a style is shared as one `.ovsstyle` file
//! ([`share`]).
pub mod routes;
pub mod share;
pub mod sources;
pub mod store;

pub use routes::router;

use indexmap::IndexMap;
use ovs_project::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One version of a style, as `style.json` (the newest) and `versions/<n>.json` keep it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Style {
    pub id: String,
    pub name: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The document (Markdown, shown as text).
    #[serde(default)]
    pub doc: String,
    /// Named prompt words, `{key: text}`.
    #[serde(default)]
    pub words: IndexMap<String, String>,
    /// Numbers or settings scripts and checks read; read by nothing automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Map<String, Value>>,
    /// The reference pictures, each stored once in the style's `refs/`.
    #[serde(default)]
    pub refs: Vec<StyleRef>,
    #[serde(default)]
    pub needs: Needs,
    /// What this version changed, one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
    /// Where version 1 came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<StyleFrom>,
    /// Who saved this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Actor>,
    /// When this version was saved (ISO, UTC).
    pub at: String,
}

/// A reference picture: `file` is `<sha256>.<png|jpg|webp>` in the style's `refs/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleRef {
    pub file: String,
    pub sha256: String,
    pub kind: RefKind,
    #[serde(default)]
    pub label: String,
}

/// What a reference picture shows: the look, a recurring figure, or something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    Look,
    Cast,
    Other,
}

/// What a style needs to be made: models, looks, techniques and voices, each with why.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Needs {
    #[serde(default)]
    pub models: Vec<NeedModel>,
    #[serde(default)]
    pub looks: Vec<NeedWhy>,
    #[serde(default)]
    pub techniques: Vec<NeedWhat>,
    #[serde(default)]
    pub voices: Vec<NeedWhat>,
}

/// A model a style needs: its id when it is one OVS knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeedModel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub why: String,
}

/// A look a style needs, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeedWhy {
    pub name: String,
    #[serde(default)]
    pub why: String,
}

/// A technique or voice a style needs, and what it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeedWhat {
    pub name: String,
    #[serde(default)]
    pub what: String,
}

/// Where version 1 of a style came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleFrom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<StyleFromProject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<StyleFromImport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explainer_style: Option<String>,
}

/// The project a style was saved from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleFromProject {
    pub name: String,
    pub dir: String,
}

/// The `.ovsstyle` file a style was imported from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleFromImport {
    pub file: String,
}

/// A reference picture to save: new bytes (sniffed, hashed, stored once), or one already in this style's `refs/` by
/// its file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefSource {
    Bytes {
        bytes: Vec<u8>,
        kind: RefKind,
        label: String,
    },
    Kept {
        file: String,
        kind: RefKind,
        label: String,
    },
}
