//! OVS's agent tools (`tools.json`) and how each becomes core requests. The MCP server (`ovs-mcp`, over HTTP) and
//! the core's chains (in process) both run them through [`ToolSession::call`] against a [`Core`].
mod answers;
mod colour;
mod media;
mod models;
pub mod schema;
mod session;
mod sound;
mod stills;
mod subtitles;
mod timeline;
mod timelines;
mod track;

use std::future::Future;

pub use rmcp::model::CallToolResult;
use serde_json::Value;

pub use session::{
    NOT_IN_A_CHAIN, READ_TOOLS, STALE_TEXT, STOPPED_TEXT, TOOLS_JSON, ToolSession, check_args, enc,
    error_result, fail, pretty, tool_list,
};

/// An HTTP-level answer from the core: `{error:{code,message,item?}}` (or `Http` / `HTTP <status>` for a body
/// without one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub item: Option<String>,
    /// Where the user goes to fix it (boxed: errors are returned everywhere and stay small).
    pub link: Option<Box<CoreLink>>,
}

/// A page to open and a settings section to go to, sent with an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreLink {
    /// A page the user should open (a model's Hugging Face page).
    pub url: Option<String>,
    /// The settings section that fixes it (`accounts`).
    pub settings: Option<String>,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ClientError {
    /// The core answered with an error status.
    #[error("{}", .0.message)]
    Core(CoreError),
    /// Nothing answered (refused, reset, timeout): the core went away.
    #[error("{0}")]
    Conn(String),
    #[error("{0}")]
    Other(String),
}

impl ClientError {
    pub fn core(&self) -> Option<&CoreError> {
        match self {
            ClientError::Core(c) => Some(c),
            _ => None,
        }
    }
}

/// `{error:{code,message,item}}` of an error answer; `Http` / `HTTP <status>` when the body has none.
pub fn to_error(status: u16, body: &[u8]) -> CoreError {
    let mut e = CoreError {
        status,
        code: "Http".into(),
        message: format!("HTTP {status}"),
        item: None,
        link: None,
    };
    if let Ok(v) = serde_json::from_slice::<Value>(body)
        && let Some(err) = v.get("error").filter(|e| e.is_object())
    {
        if let Some(c) = err.get("code").and_then(Value::as_str) {
            e.code = c.to_string();
        }
        if let Some(m) = err.get("message").and_then(Value::as_str) {
            e.message = m.to_string();
        }
        e.item = err.get("item").and_then(Value::as_str).map(str::to_string);
        let text = |k: &str| err.get(k).and_then(Value::as_str).map(str::to_string);
        if text("url").is_some() || text("settings").is_some() {
            e.link = Some(Box::new(CoreLink {
                url: text("url"),
                settings: text("settings"),
            }));
        }
    }
    e
}

/// The running core, as the tools need it.
pub trait Core: Clone + Send + Sync + 'static {
    /// JSON answer of a request; an error status is a [`ClientError::Core`].
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> impl Future<Output = Result<Value, ClientError>> + Send;
    /// Raw bytes of a GET (images).
    fn bytes(&self, path: &str) -> impl Future<Output = Result<Vec<u8>, ClientError>> + Send;
    /// A PNG of `/api/frame` at frame `at`.
    fn frame(
        &self,
        sequence: Option<&str>,
        at: i64,
        width: Option<u32>,
    ) -> impl Future<Output = Result<Vec<u8>, ClientError>> + Send;
    /// Who edits the project as last heard (`inApp` / `external`), or `None` when unknown.
    fn control_owner(&self) -> Option<String>;
    fn set_control_owner(&self, owner: Option<String>);
    /// The failed jobs this connection started, as the last answer named them (their ids).
    fn failed_jobs(&self) -> Vec<String> {
        vec![]
    }
}
