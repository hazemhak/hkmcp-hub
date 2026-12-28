//! The MCP server clients talk to. One instance per client session.
use super::{Access, CallContext, ClientSession, Event, Gateway, SessionHandle, upstream::ProgressSink};
use crate::{auth::Principal, settings::now_ms};
use rmcp::{
    RoleServer, ServerHandler,
    model::*,
    service::{NotificationContext, RequestContext, SubscriptionContext},
};
use std::sync::{Arc, OnceLock};

/// Set by the HTTP layer after it checked the bearer token.
#[derive(Clone)]
pub struct Caller {
    pub principal: Arc<Principal>,
    pub group: String,
    pub ip: String,
}

pub struct HubServer {
    gateway: Arc<Gateway>,
    session: OnceLock<String>,
}

impl HubServer {
    pub fn new(gateway: Arc<Gateway>) -> Self {
        Self { gateway, session: OnceLock::new() }
    }

    /// Permissions are evaluated on every request, so revoking access works mid-session.
    fn access(&self, c: &RequestContext<RoleServer>) -> Result<(Access, String), ErrorData> {
        let denied = |m: &str| ErrorData::invalid_request(m.to_string(), None);
        let caller = c.extensions.get::<http::request::Parts>().and_then(|p| p.extensions.get::<Caller>()).ok_or_else(|| denied("not authenticated"))?;
        let access = self.gateway.access(caller.principal.clone(), &caller.group).map_err(denied)?;
        if let Some(h) = self.session.get().and_then(|id| self.gateway.sessions.get(id)) {
            let mut i = h.info.lock().unwrap();
            if i.credential_id != caller.principal.credential_id {
                return Err(denied("this session belongs to another credential"));
            }
            i.last_seen = now_ms();
            i.requests += 1;
        }
        // Without a session, isolation falls back to one connection per credential.
        let key = self.session.get().cloned().unwrap_or_else(|| caller.principal.credential_id.clone());
        Ok((access, key))
    }

    fn context(&self, c: &RequestContext<RoleServer>, session: String) -> CallContext {
        CallContext {
            ct: c.ct.clone(),
            session: Some(session),
            client: c.client_info().map(|i| i.name),
            progress: c.meta.get_progress_token().map(|token| ProgressSink { peer: c.peer.clone(), token }),
        }
    }

    fn register(&self, id: String, req: &InitializeRequestParams, c: &RequestContext<RoleServer>) {
        let Some(caller) = c.extensions.get::<http::request::Parts>().and_then(|p| p.extensions.get::<Caller>()) else { return };
        let info = ClientSession {
            id: id.clone(),
            client: req.client_info.name.chars().take(100).collect(),
            client_version: req.client_info.version.chars().take(50).collect(),
            protocol: req.protocol_version.to_string(),
            group: caller.group.clone(),
            user: caller.principal.username.clone(),
            user_id: caller.principal.user_id.clone(),
            credential: caller.principal.credential_label.clone(),
            credential_id: caller.principal.credential_id.clone(),
            ip: caller.ip.clone(),
            started_at: now_ms(),
            last_seen: now_ms(),
            requests: 0,
            mcp_id: None,
        };
        self.gateway.sessions.insert(id, Arc::new(SessionHandle { info: std::sync::Mutex::new(info), peer: Some(c.peer.clone()) }));
        let _ = self.gateway.shared.events.send(Event::Sessions);
    }
}

impl Drop for HubServer {
    fn drop(&mut self) {
        if let Some(id) = self.session.get() {
            self.gateway.end_session(id);
        }
    }
}

impl ServerHandler for HubServer {
    fn get_info(&self) -> ServerConfig {
        let caps = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .enable_prompts()
            .enable_prompts_list_changed()
            .enable_resources()
            .enable_resources_list_changed()
            .enable_completions()
            .build();
        ServerConfig::new(caps).with_server_info(
            Implementation::new("hkmcp-hub", env!("CARGO_PKG_VERSION")).with_title(self.gateway.shared.settings.load().general.server_name.clone()),
        )
    }

    async fn initialize(&self, req: InitializeRequestParams, c: RequestContext<RoleServer>) -> Result<InitializeResult, ErrorData> {
        let (access, _) = self.access(&c)?;
        c.peer.set_peer_info(req.clone());
        let mut info = self.negotiate_initialize(&req)?;
        let g = &access.view.group;
        if !g.description.is_empty() {
            info.instructions = Some(format!("{}: {}", g.name, g.description));
        }
        let id = self.session.get_or_init(crate::crypto::new_id).clone();
        self.register(id, &req, &c);
        Ok(info)
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, c: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        let (a, _) = self.access(&c)?;
        Ok(ListToolsResult::with_all_items(self.gateway.list_tools(&a)))
    }
    async fn call_tool(&self, p: CallToolRequestParams, c: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let (a, s) = self.access(&c)?;
        self.gateway.call_tool(&a, p, self.context(&c, s)).await
    }
    async fn list_prompts(&self, _: Option<PaginatedRequestParams>, c: RequestContext<RoleServer>) -> Result<ListPromptsResult, ErrorData> {
        let (a, _) = self.access(&c)?;
        Ok(ListPromptsResult::with_all_items(self.gateway.list_prompts(&a)))
    }
    async fn get_prompt(&self, p: GetPromptRequestParams, c: RequestContext<RoleServer>) -> Result<GetPromptResponse, ErrorData> {
        let (a, s) = self.access(&c)?;
        self.gateway.get_prompt(&a, p, self.context(&c, s)).await
    }
    async fn list_resources(&self, _: Option<PaginatedRequestParams>, c: RequestContext<RoleServer>) -> Result<ListResourcesResult, ErrorData> {
        let (a, _) = self.access(&c)?;
        Ok(ListResourcesResult::with_all_items(self.gateway.list_resources(&a)))
    }
    async fn list_resource_templates(
        &self,
        _: Option<PaginatedRequestParams>,
        c: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        let (a, _) = self.access(&c)?;
        Ok(ListResourceTemplatesResult::with_all_items(self.gateway.list_templates(&a)))
    }
    async fn read_resource(&self, p: ReadResourceRequestParams, c: RequestContext<RoleServer>) -> Result<ReadResourceResponse, ErrorData> {
        let (a, s) = self.access(&c)?;
        self.gateway.read_resource(&a, p, self.context(&c, s)).await
    }
    async fn complete(&self, p: CompleteRequestParams, c: RequestContext<RoleServer>) -> Result<CompleteResult, ErrorData> {
        let (a, s) = self.access(&c)?;
        self.gateway.complete(&a, p, self.context(&c, s)).await
    }
    async fn on_initialized(&self, _: NotificationContext<RoleServer>) {}

    fn accepted_subscription_filter(&self, requested: &SubscriptionFilter) -> Option<SubscriptionFilter> {
        let mut f = requested.clone();
        f.resource_subscriptions = None;
        Some(f)
    }
    async fn listen(&self, c: SubscriptionContext) -> Result<(), ErrorData> {
        self.access(c.request_context())?;
        let mut rx = self.gateway.changed.subscribe();
        loop {
            tokio::select! {
                () = c.cancelled() => return Ok(()),
                r = rx.changed() => {
                    if r.is_err() {
                        return Ok(());
                    }
                    // Ends the stream when access was revoked in the meantime.
                    self.access(c.request_context())?;
                    let (f, sink) = (c.accepted(), c.sink());
                    if f.tools_list_changed == Some(true) { let _ = sink.notify_tool_list_changed().await; }
                    if f.prompts_list_changed == Some(true) { let _ = sink.notify_prompt_list_changed().await; }
                    if f.resources_list_changed == Some(true) { let _ = sink.notify_resource_list_changed().await; }
                }
            }
        }
    }
}
