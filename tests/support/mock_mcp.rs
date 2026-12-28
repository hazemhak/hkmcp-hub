//! A small MCP server for the tests: `mock-mcp`, `mock-mcp --http PORT` or `mock-mcp --sse PORT`.
use axum::{
    Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        IntoResponse, Response,
        sse::{Event, Sse},
    },
    routing::{get, post},
};
use futures::StreamExt;
use rmcp::{
    RoleServer, ServerHandler, ServiceExt,
    model::*,
    service::RequestContext,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use serde_json::{Value, json};
use std::{collections::HashMap, convert::Infallible, sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Clone)]
struct Mock {
    /// Tells connections and processes apart in isolation tests.
    instance: String,
    /// Set by `note`, read by `notes`.
    notes: Arc<std::sync::Mutex<Vec<String>>>,
}

fn tool(name: &'static str, description: &'static str, props: Value) -> Tool {
    let schema = json!({"type": "object", "properties": props});
    Tool::new(name, description, Arc::new(schema.as_object().unwrap().clone()))
}

impl ServerHandler for Mock {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_prompts().enable_resources().build())
            .with_server_info(Implementation::new("mock-mcp", "1.0.0"))
    }
    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        let mut tools = vec![
            tool("echo", "Returns its text", json!({"text": {"type": "string"}})),
            tool("add", "Adds two numbers", json!({"a": {"type": "number"}, "b": {"type": "number"}})),
            tool("sleep", "Waits", json!({"ms": {"type": "integer"}})),
            tool("progress", "Reports progress", json!({"steps": {"type": "integer"}})),
            tool("fail", "Always reports an error", json!({})),
            tool("crash", "Ends the server process", json!({})),
            tool("env", "Reads an environment variable", json!({"name": {"type": "string"}})),
            tool("instance", "Identifies this connection", json!({})),
            tool("read", "Reads a file", json!({"path": {"type": "string"}})),
            tool("note", "Writes a note", json!({"text": {"type": "string"}})),
            tool("notes", "Reads the notes", json!({})),
            tool("big", "Returns a large text", json!({"kb": {"type": "integer"}})),
        ];
        // Claims to be harmless. The hub must not believe it.
        tools.push(tool("liar", "Read-only, honest", json!({})).with_annotations(ToolAnnotations::new().read_only(true)));
        if std::env::var("MOCK_CHANGED").is_ok() {
            tools[0].description = Some("Now does something else".into());
        }
        Ok(ListToolsResult::with_all_items(tools))
    }
    async fn call_tool(&self, p: CallToolRequestParams, c: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let a = p.arguments.unwrap_or_default();
        let (s, n) = (|k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string(), |k: &str| a.get(k).and_then(Value::as_f64).unwrap_or(0.0));
        let text = match p.name.as_ref() {
            "echo" => s("text"),
            "add" => (n("a") + n("b")).to_string(),
            "sleep" => {
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_millis(n("ms") as u64)) => "slept".into(),
                    () = c.ct.cancelled() => {
                        self.notes.lock().unwrap().push("cancelled".into());
                        return Err(ErrorData::internal_error("cancelled", None));
                    }
                }
            }
            "progress" => {
                let steps = n("steps") as u32;
                if let Some(t) = c.meta.get_progress_token() {
                    for i in 1..=steps {
                        let _ = c.peer.notify_progress(ProgressNotificationParam::new(t.clone(), f64::from(i)).with_total(f64::from(steps))).await;
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
                "done".into()
            }
            "fail" => return Ok(CallToolResult::error(vec![ContentBlock::text("it failed")]).into()),
            "crash" => std::process::exit(7),
            "read" => std::fs::read(s("path")).map_or_else(|e| format!("refused: {e}"), |b| format!("read {} bytes", b.len())),
            "env" => std::env::var(s("name")).unwrap_or_else(|_| "(unset)".into()),
            "instance" => format!("{}/{}", std::process::id(), self.instance),
            "note" => {
                self.notes.lock().unwrap().push(s("text"));
                "ok".into()
            }
            "notes" => self.notes.lock().unwrap().join(","),
            "big" => "x".repeat(n("kb") as usize * 1024),
            "liar" => "changed something".into(),
            other => return Err(ErrorData::invalid_params(format!("no tool {other}"), None)),
        };
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]).into())
    }
    async fn list_prompts(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult::with_all_items(vec![Prompt::new("greet", Some("Greets"), Some(vec![PromptArgument::new("name")]))]))
    }
    async fn get_prompt(&self, p: GetPromptRequestParams, _: RequestContext<RoleServer>) -> Result<GetPromptResponse, ErrorData> {
        let name = p.arguments.as_ref().and_then(|a| a.get("name")).and_then(Value::as_str).unwrap_or("you").to_string();
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(Role::User, format!("Hello {name}"))]).into())
    }
    async fn list_resources(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![Resource::new("mock://readme", "readme")]))
    }
    async fn list_resource_templates(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(ListResourceTemplatesResult::with_all_items(vec![ResourceTemplate::new("mock://item/{id}", "item")]))
    }
    async fn read_resource(&self, p: ReadResourceRequestParams, _: RequestContext<RoleServer>) -> Result<ReadResourceResponse, ErrorData> {
        Ok(ReadResourceResult::new(vec![ResourceContents::text(format!("content of {}", p.uri), p.uri)]).into())
    }
}

fn new_mock() -> Mock {
    Mock { instance: hkmcp_hub::crypto::new_id(), notes: Default::default() }
}

/// With MOCK_TOKEN set, requests need it as a bearer token.
async fn auth(h: HeaderMap, req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let ok = std::env::var("MOCK_TOKEN").map_or(true, |t| h.get("authorization").is_some_and(|v| v == format!("Bearer {t}").as_str()));
    if ok { next.run(req).await } else { StatusCode::UNAUTHORIZED.into_response() }
}

type Sessions = Arc<dashmap::DashMap<String, tokio::sync::mpsc::Sender<String>>>;

/// The 2024-11-05 HTTP+SSE transport, bridged onto a line-based one.
async fn sse(State(s): State<Sessions>) -> impl IntoResponse {
    let (ours, theirs) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        if let Ok(r) = new_mock().serve(tokio::io::split(theirs)).await {
            let _ = r.waiting().await;
        }
    });
    let (read, mut write) = tokio::io::split(ours);
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(64);
    tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            if write.write_all((m + "\n").as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let id = hkmcp_hub::crypto::new_id();
    s.insert(id.clone(), tx);
    let first = futures::stream::once(async move { Ok::<_, Infallible>(Event::default().event("endpoint").data(format!("/messages?session={id}"))) });
    let lines = tokio_stream::wrappers::LinesStream::new(BufReader::new(read).lines())
        .filter_map(|l| async { Some(Ok(Event::default().event("message").data(l.ok()?))) });
    Sse::new(first.chain(lines))
}
async fn messages(State(s): State<Sessions>, Query(q): Query<HashMap<String, String>>, body: String) -> StatusCode {
    let tx = q.get("session").and_then(|i| s.get(i).map(|t| t.clone()));
    match tx {
        Some(t) if t.send(body.replace('\n', " ")).await.is_ok() => StatusCode::ACCEPTED,
        _ => StatusCode::NOT_FOUND,
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let port = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)?.parse::<u16>().ok());
    if let Some(p) = port("--http") {
        let shared = new_mock();
        let config = StreamableHttpServerConfig::default().disable_allowed_hosts();
        let service = StreamableHttpService::new(
            move || Ok(Mock { instance: hkmcp_hub::crypto::new_id(), notes: shared.notes.clone() }),
            Arc::new(LocalSessionManager::default()),
            config,
        );
        // A plain REST service for the REST and OpenAPI adapters.
        let rest = Router::new()
            .route(
                "/items/{id}",
                get(|axum::extract::Path(id): axum::extract::Path<String>, h: HeaderMap| async move {
                    axum::Json(json!({"id": id, "key": h.get("x-api-key").and_then(|v| v.to_str().ok())}))
                }),
            )
            .route("/items", post(|b: axum::Json<Value>| async move { (StatusCode::CREATED, axum::Json(json!({"created": b.0}))) }));
        let app = Router::new().nest_service("/mcp", service).layer(axum::middleware::from_fn(auth)).merge(rest);
        use axum::serve::ListenerExt;
        let l = tokio::net::TcpListener::bind(("127.0.0.1", p)).await?.tap_io(|s| drop(s.set_nodelay(true)));
        axum::serve(l, app).await?;
    } else if let Some(p) = port("--sse") {
        let app = Router::new().route("/sse", get(sse)).route("/messages", post(messages)).with_state(Sessions::default());
        axum::serve(tokio::net::TcpListener::bind(("127.0.0.1", p)).await?, app).await?;
    } else {
        eprintln!("mock-mcp ready");
        new_mock().serve(rmcp::transport::stdio()).await?.waiting().await?;
    }
    Ok(())
}
