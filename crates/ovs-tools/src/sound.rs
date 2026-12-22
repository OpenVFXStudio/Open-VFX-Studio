//! The sound tools: the master level.
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg};
use crate::{ClientError, Core};

impl ToolSession {
    /// `set_master`: the level of everything a sequence plays.
    pub(crate) async fn set_master<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let op = json!({"op": "setMaster", "sequence": seq, "volumeDb": arg(a, "volumeDb")});
        self.apply(c, a, vec![op]).await
    }
}
