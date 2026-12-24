//! The MCP tool surface (port of `packages/mcp/src/tools.ts`). Times arrive as seconds (`*Sec`) and are converted to
//! frames at the project fps. Tool names, descriptions and input schemas come verbatim from `tools.json`, the list
//! the TS server served (a raw capture of its `tools/list`, including the SDK's `execution`, which rmcp's `Tool` cannot
//! carry: [`OvsService`] puts it on the wire, P43).
// MCP logging (the pending_edits notification) is deprecated by SEP-2577 in rmcp 3; the TS server used it, so we do.
#![allow(deprecated)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, CustomNotification, Implementation,
    ListToolsResult, LoggingLevel, LoggingMessageNotificationParam, PaginatedRequestParams,
    ServerCapabilities, ServerConfig, ServerNotification,
};
use rmcp::service::{NotificationContext, RequestContext};
use rmcp::{ErrorData, Peer, RoleServer, ServerHandler};
use serde_json::{Map, Value, json};

use crate::client::{ClientError, ConnectOpts, CoreClient};
use ovs_tools::ToolSession;

pub use ovs_tools::{STALE_TEXT, TOOLS_JSON, enc, pretty, tool_list};

/// The experimental capability that marks this server as a Claude Code channel.
pub const CHANNEL_CAPABILITY: &str = "claude/channel";
/// The notification a channel pushes into a running Claude Code session.
pub const CHANNEL_NOTIFICATION: &str = "notifications/claude/channel";

/// Given to the client at connect (Claude Code shows it to the model).
pub const INSTRUCTIONS: &str = "Open VFX Studio (OVS): edit the user's open video project with these tools. \
Whatever the user asks you to make or change for their video (motion graphics, titles, animations, captions, \
cuts, effects) goes into that project with these tools, so it shows on their timeline. An animation can be code (a \
scene: write_scene, add_scene, then get_frame) or a clip from a video model (generate), or both: take the one the \
user's words or the project's style say, else ask the user which (ovs-editor skill, An animation: code or a video \
model). Do not make it as a web page, an artifact or a file elsewhere unless the user asks for exactly that. \
The user leaves review comments on frames in the OVS studio; they are your edit requests. When a channel event \
from this server says there are new edit requests, or the user asks you to do their OVS comments, call \
get_pending_edits, call begin_run with a one-line description, make the edits, call resolve_pending_edit for each \
request with what you did, and finish with end_run. Do not render unless a request asks for it. When you connect, call \
get_recovery first: if OVS crashed during an earlier run, it lists what that run got done and how to finish or undo it. For a big job with independent parts, start subagents to do the parts in parallel: each calls begin_run for its part and passes that run's id as runId to every edit and to end_run, on its own time range or track.";

/// The instructions given at connect: [`INSTRUCTIONS`], plus the developer-mode note when the user has switched it
/// on in OVS (read from `<home>/settings.json`).
pub fn instructions_for(home: &std::path::Path) -> String {
    if ovs_core::settings::load_settings(home).developer_mode {
        format!(
            "{INSTRUCTIONS} {}",
            ovs_core::dev::agent_guidance(ovs_core::dev::source_dir().as_deref())
        )
    } else {
        INSTRUCTIONS.to_string()
    }
}

/// How often a session started while OVS was closed looks for it (reads `session.json`).
const LOOK_FOR_OVS_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// The `notifications/claude/channel` params for `count` new edit requests (meta values must be strings).
fn channel_event(count: u64) -> Value {
    let s = if count == 1 { "" } else { "s" };
    json!({
        "content": format!(
            "{count} new edit request{s} in Open VFX Studio. Call get_pending_edits and do them."
        ),
        "meta": { "count": count.to_string() },
    })
}

#[derive(Clone, Default)]
pub struct McpOpts {
    /// How to find (or start) the core.
    pub connect: ConnectOpts,
    /// This server was started by OVS for Claude in OVS (env `OVS_MCP_IN_APP=1`), not by an agent outside OVS. Only
    /// one side edits at a time; each edit tool first claims control for its side.
    pub in_app: bool,
}

struct State {
    opts: McpOpts,
    /// One shared connection; a failed connect is not kept, so a later call retries.
    client: tokio::sync::Mutex<Option<CoreClient>>,
    /// Actor, open runs and last-seen versions of this connection.
    tools: ToolSession,
    initialized: AtomicBool,
    /// [`OvsMcp::begin`] ran (once per connection).
    begun: AtomicBool,
    /// [`OvsMcp::close`] was called: stop looking for OVS.
    closed: AtomicBool,
    peer: Mutex<Option<Peer<RoleServer>>>,
}

/// One MCP connection's server: per-connection actor, run, last-seen versions and core client.
#[derive(Clone)]
pub struct OvsMcp {
    s: Arc<State>,
}

impl OvsMcp {
    pub fn new(opts: McpOpts) -> OvsMcp {
        let side = if opts.in_app { "inApp" } else { "external" };
        OvsMcp {
            s: Arc::new(State {
                opts,
                client: tokio::sync::Mutex::new(None),
                tools: ToolSession::new(side),
                initialized: AtomicBool::new(false),
                begun: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                peer: Mutex::new(None),
            }),
        }
    }

    fn actor(&self) -> Value {
        self.s.tools.actor()
    }

    #[doc(hidden)]
    /// The core client, once connected (test probe).
    pub async fn client(&self) -> Option<CoreClient> {
        self.s.client.lock().await.clone()
    }

    /// Stops the events socket of the core client.
    pub async fn close(&self) {
        self.s.closed.store(true, Ordering::SeqCst);
        if let Some(c) = self.s.client.lock().await.as_ref() {
            c.close();
        }
    }

    fn attach(&self, c: &CoreClient) {
        if !self.s.initialized.load(Ordering::SeqCst) {
            return;
        }
        let Some(peer) = self.s.peer.lock().unwrap().clone() else {
            return;
        };
        let name = self.actor()["name"].as_str().unwrap_or("agent").to_string();
        let stop_peer = peer.clone();
        let me = self.clone();
        c.on_stopped(Arc::new(move || {
            // Stop ended this connection's runs.
            me.s.tools.forget_runs();
            let peer = stop_peer.clone();
            tokio::spawn(async move {
                // Dropped silently by clients that did not load this server as a channel; they hear it on their next edit.
                let _ = peer
                    .send_notification(ServerNotification::CustomNotification(
                        CustomNotification::new(
                            CHANNEL_NOTIFICATION,
                            Some(json!({
                                "content": ovs_core::agent_work::STOPPED_TEXT,
                                "meta": { "kind": "stopped" },
                            })),
                        ),
                    ))
                    .await;
            });
        }));
        c.identify(self.s.tools.side(), self.s.tools.id());
        c.open_events(
            &name,
            Arc::new(move |count| {
                let peer = peer.clone();
                tokio::spawn(async move {
                    let _ = peer
                        .notify_logging_message(LoggingMessageNotificationParam::new(
                            LoggingLevel::Info,
                            Value::String(format!(
                                "{count} new edit requests in Open VFX Studio — call get_pending_edits."
                            )),
                        ))
                        .await;
                    // Dropped silently by clients that did not load this server as a channel.
                    let _ = peer
                        .send_notification(ServerNotification::CustomNotification(
                            CustomNotification::new(
                                CHANNEL_NOTIFICATION,
                                Some(channel_event(count)),
                            ),
                        ))
                        .await;
                });
            }),
        );
    }

    /// The core client for a tool call. A client whose core is gone (the user closed OVS) is dropped, and connecting
    /// then opens OVS again.
    async fn get_client(&self) -> Result<CoreClient, ClientError> {
        let mut g = self.s.client.lock().await;
        if let Some(c) = g.as_ref() {
            if c.core_present().await {
                return Ok(c.clone());
            }
            c.close();
            *g = None;
        }
        let c = CoreClient::connect(&self.s.opts.connect).await?;
        self.attach(&c);
        *g = Some(c.clone());
        Ok(c)
    }

    /// Runs one tool call: unknown names and arguments that do not fit the schema are tool errors, as in the TS SDK.
    pub async fn call(&self, name: &str, args: Map<String, Value>) -> CallToolResult {
        if let Some(r) = ovs_tools::check_args(name, &args) {
            return r;
        }
        match self.get_client().await {
            Ok(c) => self.s.tools.call(&c, name, args).await,
            Err(e) => ovs_tools::error_result(&e),
        }
    }
}

impl ServerHandler for OvsMcp {
    fn get_info(&self) -> ServerConfig {
        let mut caps = ServerCapabilities::builder()
            .enable_logging()
            .enable_tools()
            .enable_tool_list_changed()
            .build();
        // Claude Code channels: a session started with this server as a channel gets pending edits pushed into it
        // (`notifications/claude/channel`) and acts without being asked. Other clients ignore the key.
        caps.experimental = Some([(CHANNEL_CAPABILITY.to_string(), Default::default())].into());
        let home = self
            .s
            .opts
            .connect
            .home
            .clone()
            .unwrap_or_else(ovs_core::session::ovs_home);
        let mut info = ServerConfig::new(caps).with_instructions(instructions_for(&home));
        info.server_info = Implementation::new("open-vfx-studio", env!("CARGO_PKG_VERSION"));
        info
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tool_list()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.unwrap_or_default();
        Ok(self.call(&request.name, args).await.into())
    }

    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        let client = context.peer.peer_info().map(|i| i.client_info.clone());
        self.begin(context.peer.clone(), client);
    }
}

/// The served MCP service: [`OvsMcp`]'s handler, with the `tools/list` result put on the wire as the TS SDK sent it
/// (P43). rmcp's `Tool` cannot carry the SDK's `execution: {taskSupport: "forbidden"}`, so the shaped
/// `ListToolsResult` is re-sent as raw JSON whose `tools` are [`TOOLS_JSON`] verbatim. Everything else is delegated.
#[derive(Clone)]
pub struct OvsService(pub OvsMcp);

impl OvsMcp {
    /// The connection is set up: name the agent after its client, keep the peer for notifications, and attach to a
    /// running core so OVS shows the agent as connected. Runs once, on `notifications/initialized` or, for clients of
    /// the 2026-07-28 protocol (which send none), on the first request. `client` is who the client says it is: from
    /// `initialize`, or from the request's own `_meta` when the client skipped `initialize` (Claude Code now).
    fn begin(&self, peer: Peer<RoleServer>, client: Option<rmcp::model::Implementation>) {
        if self.s.begun.swap(true, Ordering::SeqCst) {
            return;
        }
        let name = client
            .map(|i| i.name)
            .filter(|n| !n.is_empty())
            // "ovs-core" is the core's own name (the core refuses it from clients).
            .map(|n| {
                if n == "ovs-core" {
                    "ovs-core-client".to_string()
                } else {
                    n
                }
            })
            .unwrap_or_else(|| "agent".into());
        self.s
            .tools
            .set_actor(json!({"kind": "agent", "name": name}));
        *self.s.peer.lock().unwrap() = Some(peer);
        self.s.initialized.store(true, Ordering::SeqCst);
        // Attach to a running core only: a session starting must not open OVS or start a core (every Claude Code
        // session starts this server). While OVS is closed, look for it now and then (a file read) so the session
        // hears review comments and Stop once the user opens it; the first tool call opens OVS itself.
        let me = self.clone();
        tokio::spawn(async move {
            let home =
                me.s.opts
                    .connect
                    .home
                    .clone()
                    .unwrap_or_else(ovs_core::session::ovs_home);
            loop {
                if me.s.closed.load(Ordering::SeqCst) || me.s.client.lock().await.is_some() {
                    return;
                }
                if let Ok(Some(c)) = CoreClient::attach_home(home.clone()).await {
                    let mut g = me.s.client.lock().await;
                    if g.is_none() {
                        me.attach(&c);
                        *g = Some(c);
                    }
                    return;
                }
                tokio::time::sleep(LOOK_FOR_OVS_EVERY).await;
            }
        });
    }

    /// The service to serve over a transport (`OvsService`).
    pub fn service(&self) -> OvsService {
        OvsService(self.clone())
    }
}

impl rmcp::Service<RoleServer> for OvsService {
    async fn handle_request(
        &self,
        request: rmcp::model::ClientRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<rmcp::model::ServerResult, ErrorData> {
        let list = matches!(request, rmcp::model::ClientRequest::ListToolsRequest(_));
        if !matches!(request, rmcp::model::ClientRequest::InitializeRequest(_)) {
            self.0.begin(context.peer.clone(), context.client_info());
        }
        let result = rmcp::Service::handle_request(&self.0, request, context).await?;
        match result {
            rmcp::model::ServerResult::ListToolsResult(r) if list => {
                // Keep what rmcp shaped for the negotiated version (cursor, resultType); swap in the raw tools.
                let mut v = serde_json::to_value(&r)
                    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
                v["tools"] = Value::Array(TOOLS_JSON.clone());
                Ok(rmcp::model::ServerResult::CustomResult(
                    rmcp::model::CustomResult(v),
                ))
            }
            other => Ok(other),
        }
    }

    async fn handle_notification(
        &self,
        notification: rmcp::model::ClientNotification,
        context: NotificationContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        rmcp::Service::handle_notification(&self.0, notification, context).await
    }

    fn get_info(&self) -> ServerConfig {
        ServerHandler::get_info(&self.0)
    }

    fn supported_protocol_versions(
        &self,
    ) -> std::borrow::Cow<'static, [rmcp::model::ProtocolVersion]> {
        ServerHandler::supported_protocol_versions(&self.0)
    }
}
