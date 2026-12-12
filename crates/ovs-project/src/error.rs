//! Error types. `OpError` is the wire error of an edit batch (`{error:{code,message,item?}}` on HTTP).
use serde::{Deserialize, Serialize};

/// Error codes an op batch can fail with (same strings as the TS core).
pub mod codes {
    pub const STALE_VERSION: &str = "StaleVersion";
    pub const LOCKED: &str = "Locked";
    pub const OVERLAP: &str = "Overlap";
    pub const NOT_FOUND: &str = "NotFound";
    pub const INVALID: &str = "Invalid";
}

/// Why a batch of ops was rejected. `item` names the item the failure is about, when there is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct OpError {
    /// One of [`codes`]: `StaleVersion`, `Locked`, `Overlap`, `NotFound`, `Invalid`.
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

impl OpError {
    pub fn new(code: &str, message: impl Into<String>, item: Option<&str>) -> Self {
        OpError {
            code: code.to_string(),
            message: message.into(),
            item: item.map(str::to_string),
        }
    }
}

/// A value does not match the project schema (the zod `safeParse` failure of the TS core).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SchemaError(pub String);
