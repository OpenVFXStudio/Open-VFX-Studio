//! How agents start the OVS MCP server, and how clients start a core (R33, port of `mcpLaunch.ts`).
//!
//! The TS core had to find a node entry script (`ovs` on PATH, else `node <abs>/bin/ovs.mjs`). The Rust `ovs` is one
//! native binary, so the launch command is simply the absolute path of the running binary plus the subcommand: no
//! PATH lookup (a different `ovs` on PATH could be another version), no node, no `ELECTRON_RUN_AS_NODE`.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// `{ command, args, env? }`, the shape MCP client configs use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpLaunch {
    pub command: String,
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default)]
pub struct McpLaunchOpts {
    /// The `ovs` binary; default the running executable (`std::env::current_exe`). Tests inject one.
    pub exe: Option<PathBuf>,
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The running `ovs` binary (absolute), or `opts.exe` made absolute.
pub fn ovs_exe(opts: &McpLaunchOpts) -> io::Result<PathBuf> {
    match &opts.exe {
        Some(e) => Ok(absolute(e)),
        None => std::env::current_exe().map(|e| absolute(&e)),
    }
}

/// How to run `ovs <sub...>`: the absolute path of the `ovs` binary and the subcommand.
pub fn ovs_command(sub: &[&str], opts: &McpLaunchOpts) -> io::Result<McpLaunch> {
    Ok(McpLaunch {
        command: ovs_exe(opts)?.to_string_lossy().into_owned(),
        args: sub.iter().map(|s| s.to_string()).collect(),
        env: None,
    })
}

/// `ovs mcp` with the running binary (R33).
pub fn mcp_launch_command_with(opts: &McpLaunchOpts) -> io::Result<McpLaunch> {
    ovs_command(&["mcp"], opts)
}

/// `ovs mcp` with the running binary (R33).
pub fn mcp_launch_command() -> io::Result<McpLaunch> {
    mcp_launch_command_with(&McpLaunchOpts::default())
}
