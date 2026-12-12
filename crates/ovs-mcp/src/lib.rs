//! The OVS MCP server (port of `packages/mcp`): an rmcp stdio server whose tools talk to the running core through
//! [`CoreClient`]. Tool names, descriptions, input schemas and output text match the TS server.
pub mod client;
pub use ovs_tools::schema;
pub mod tools;

pub use client::{ClientError, ConnectOpts, CoreClient, CoreError, Target};
pub use tools::{McpOpts, OvsMcp, OvsService, STALE_TEXT, TOOLS_JSON, tool_list};

use rmcp::ServiceExt;

/// Serves MCP over stdin/stdout until the client closes stdin (or `stop` resolves), then stops the events socket.
pub async fn serve_stdio(
    opts: McpOpts,
    stop: impl std::future::Future<Output = ()>,
) -> Result<(), String> {
    let server = OvsMcp::new(opts);
    let running = server
        .clone()
        .service()
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| e.to_string())?;
    let cancel = running.cancellation_token();
    tokio::select! {
        r = running.waiting() => { r.map_err(|e| e.to_string())?; }
        _ = stop => { cancel.cancel(); }
    }
    server.close().await;
    Ok(())
}
