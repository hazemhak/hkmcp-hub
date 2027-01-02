//! The REST API behind the dashboard, under `/api/v1`.
//!
//! Each route is registered together with the role it needs and its documentation, so the guard
//! and `openapi.json` cannot drift apart from the routes.
mod access;
mod account;
mod computer;
mod desktop;
mod devices;
mod groups;
pub(crate) mod library;
mod market;
mod native;
mod screens;
mod servers;
mod system;
mod terminal;

use crate::{
    app::Hub,
    auth::{Role, SESSION_COOKIE, Session},
    crypto,
    error::{ApiError, ApiResult},
    net::{ClientInfo, Via},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Request, State},
    handler::Handler,
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::MethodRouter,
};
use schemars::{JsonSchema, SchemaGenerator, generate::SchemaSettings};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::sync::{Arc, OnceLock};

/// Who may call a route. `None` is open to everyone, signed in or not.
type Needs = Option<Role>;
const OPEN: Needs = None;
const VIEWER: Needs = Some(Role::Viewer);
const OPERATOR: Needs = Some(Role::Operator);
const ADMIN: Needs = Some(Role::Admin);

/// The signed-in user and the facts of the request.
#[derive(Clone)]
pub struct Ctx {
    pub hub: Arc<Hub>,
    pub user: Session,
    pub info: ClientInfo,
    pub via: Via,
}
impl Ctx {
    fn admin(&self) -> bool {
        self.user.role == Role::Admin
    }
}
impl<S: Send + Sync> FromRequestParts<S> for Ctx {
    type Rejection = ApiError;
    async fn from_request_parts(p: &mut Parts, _: &S) -> Result<Self, ApiError> {
        p.extensions.get::<Self>().cloned().ok_or_else(|| ApiError::unauthorized("Sign in first"))
    }
}

/// A JSON body whose errors read like the rest of the API's.
pub struct Body<T>(pub T);
impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body<T> {
    type Rejection = ApiError;
    async fn from_request(req: Request, s: &S) -> Result<Self, ApiError> {
        match Json::<T>::from_request(req, s).await {
            Ok(Json(v)) => Ok(Self(v)),
            Err(e) => Err(ApiError::new(e.status(), "invalid_request", e.body_text())),
        }
    }
}

/// Waits until the hub stops or this session ends.
async fn signed_out(hub: Arc<Hub>, id_hash: String) {
    let mut t = tokio::time::interval(std::time::Duration::from_secs(20));
    loop {
        tokio::select! {
            () = hub.stop.cancelled() => return,
            _ = t.tick() => {
                let ok: Result<i64, _> = sqlx::query_scalar("SELECT count(*) FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.id_hash=? AND s.expires_at>? AND u.disabled=0")
                    .bind(&id_hash).bind(crate::settings::now_ms()).fetch_one(&hub.db).await;
                if ok.is_ok_and(|n| n == 0) {
                    return;
                }
            }
        }
    }
}

/// Handlers attach this to a response to say more in the audit log.
#[derive(Clone)]
pub struct Audit(pub String);
fn audited(detail: impl Into<String>, body: Value) -> Response {
    let mut r = Json(body).into_response();
    r.extensions_mut().insert(Audit(detail.into()));
    r
}
fn done() -> Json<Value> {
    Json(json!({"ok": true}))
}

#[derive(Clone)]
struct Guard {
    hub: Arc<Hub>,
    needs: Needs,
    action: &'static str,
}

pub fn cookie(h: &HeaderMap) -> Option<&str> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(SESSION_COOKIE)?.strip_prefix('='))
}

async fn guard(State(g): State<Guard>, mut req: Request, next: Next) -> Response {
    let info = req.extensions().get::<ClientInfo>().cloned().expect("set by the screening layer");
    let via = req.extensions().get::<Via>().copied();
    let write = !matches!(*req.method(), Method::GET | Method::HEAD);
    let target = req.uri().path().to_string();
    let mut user = None;
    if let Some(needs) = g.needs {
        let Some(token) = cookie(req.headers()) else { return ApiError::unauthorized("Sign in first").into_response() };
        let Some(s) = g.hub.auth.session(token).await else { return ApiError::unauthorized("Your session has ended. Sign in again.").into_response() };
        if write {
            let sent = req.headers().get("x-csrf-token").and_then(|v| v.to_str().ok()).unwrap_or("");
            if !crypto::ct_eq(sent, &s.csrf) {
                return ApiError::new(StatusCode::FORBIDDEN, "csrf", "Reload the page and try again").into_response();
            }
        }
        if s.role < needs {
            if write {
                g.hub.audit(Some(&s.username), g.action, &target, "refused: not enough rights", Some(info.ip), false).await;
            }
            return ApiError::forbidden(format!("This needs the {} role", needs.as_str())).into_response();
        }
        user = Some(s.username.clone());
        let via = via.unwrap_or(Via { serves: crate::net::Serves::Both, tls: info.https, addr: ([0, 0, 0, 0], 0).into() });
        req.extensions_mut().insert(Ctx { hub: g.hub.clone(), user: s, info: info.clone(), via });
    }
    let mut res = next.run(req).await;
    res.headers_mut().entry(header::CACHE_CONTROL).or_insert(header::HeaderValue::from_static("no-store"));
    // Open routes write their own entries, because only they know who was involved.
    if write && user.is_some() && !g.action.is_empty() {
        let detail = res.extensions().get::<Audit>().map_or(String::new(), |a| a.0.clone());
        let ok = res.status().is_success();
        let detail = if ok || !detail.is_empty() { detail } else { format!("HTTP {}", res.status().as_u16()) };
        g.hub.audit(user.as_deref(), g.action, &target, &detail, Some(info.ip), ok).await;
    }
    res
}

/// Routes and their documentation, collected side by side.
struct Api {
    hub: Arc<Hub>,
    router: Router<Arc<Hub>>,
    paths: Map<String, Value>,
    schemas: SchemaGenerator,
    tag: &'static str,
}

impl Api {
    /// `action` names the audit entry of a change; reads leave it empty.
    fn add(
        &mut self,
        method: Method,
        path: &'static str,
        needs: Needs,
        action: &'static str,
        summary: &str,
        body: Option<Value>,
        route: MethodRouter<Arc<Hub>>,
    ) {
        let g = Guard { hub: self.hub.clone(), needs, action };
        let route = route.route_layer(axum::middleware::from_fn_with_state(g, guard));
        self.router = std::mem::take(&mut self.router).route(path, route);
        let params: Vec<Value> = path
            .split('/')
            .filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'))
            .map(|n| json!({"name": n, "in": "path", "required": true, "schema": {"type": "string"}}))
            .collect();
        let mut op = json!({
            "tags": [self.tag], "summary": summary, "parameters": params,
            "operationId": format!("{}{}", method.as_str().to_lowercase(), path.replace(['/', '{', '}', '-', '.'], "_")),
            "responses": {"200": {"description": "Success", "content": {"application/json": {"schema": {}}}}, "default": {"$ref": "#/components/responses/Error"}},
        });
        if let Some(b) = body {
            op["requestBody"] = json!({"required": true, "content": {"application/json": {"schema": b}}});
        }
        match needs {
            None => op["security"] = json!([]),
            Some(r) => {
                op["description"] = json!(format!("Needs the {} role.", r.as_str()));
                op["security"] = if method == Method::GET { json!([{"session": []}]) } else { json!([{"session": [], "csrf": []}]) };
            }
        }
        self.paths.entry(path).or_insert_with(|| json!({}))[method.as_str().to_lowercase()] = op;
    }
    fn get<H: Handler<T, Arc<Hub>>, T: 'static>(&mut self, path: &'static str, needs: Needs, summary: &str, h: H) {
        self.add(Method::GET, path, needs, "", summary, None, axum::routing::get(h));
    }
    fn write<B: JsonSchema, H: Handler<T, Arc<Hub>>, T: 'static>(
        &mut self,
        m: Method,
        path: &'static str,
        needs: Needs,
        action: &'static str,
        summary: &str,
        h: H,
    ) {
        let schema = self.schemas.subschema_for::<B>();
        let body = (std::any::TypeId::of::<()>() != type_id::<B>()).then(|| schema.to_value());
        let r = match m {
            Method::PUT => axum::routing::put(h),
            Method::PATCH => axum::routing::patch(h),
            Method::DELETE => axum::routing::delete(h),
            _ => axum::routing::post(h),
        };
        self.add(m, path, needs, action, summary, body, r);
    }
    fn post<B: JsonSchema, H: Handler<T, Arc<Hub>>, T: 'static>(&mut self, path: &'static str, needs: Needs, action: &'static str, summary: &str, h: H) {
        self.write::<B, H, T>(Method::POST, path, needs, action, summary, h);
    }
    fn delete<H: Handler<T, Arc<Hub>>, T: 'static>(&mut self, path: &'static str, needs: Needs, action: &'static str, summary: &str, h: H) {
        self.write::<(), H, T>(Method::DELETE, path, needs, action, summary, h);
    }
}
fn type_id<B: JsonSchema>() -> std::any::TypeId {
    // `()` is the only type without a body; its schema id tells it apart without requiring 'static.
    if B::schema_id() == <()>::schema_id() { std::any::TypeId::of::<()>() } else { std::any::TypeId::of::<u8>() }
}

static SPEC: OnceLock<Value> = OnceLock::new();
async fn openapi() -> Json<&'static Value> {
    Json(SPEC.get().expect("built with the router"))
}

pub fn router(hub: Arc<Hub>) -> Router<Arc<Hub>> {
    let schemas = SchemaSettings::draft2020_12().with(|s| s.definitions_path = "/components/schemas".into()).into_generator();
    let mut a = Api { hub, router: Router::new(), paths: Map::new(), schemas, tag: "" };
    account::routes(&mut a);
    servers::routes(&mut a);
    groups::routes(&mut a);
    market::routes(&mut a);
    library::routes(&mut a);
    native::routes(&mut a);
    computer::routes(&mut a);
    devices::routes(&mut a);
    terminal::routes(&mut a);
    desktop::routes(&mut a);
    screens::routes(&mut a);
    access::routes(&mut a);
    system::routes(&mut a);
    a.tag = "system";
    a.get("/openapi.json", OPEN, "This document", openapi);
    let (paths, defs) = (std::mem::take(&mut a.paths), a.schemas.take_definitions(true));
    SPEC.get_or_init(|| {
        json!({
            "openapi": "3.1.0",
            "info": {"title": "HKMCP Hub API", "version": env!("CARGO_PKG_VERSION"),
                "description": "Sign in with POST /auth/login. Send the session cookie with every request, and the returned csrf value in X-CSRF-Token with every change. MCP clients do not use this API; they use the MCP endpoints with an API key."},
            "servers": [{"url": "/api/v1"}],
            "paths": paths,
            "components": {
                "schemas": defs,
                "securitySchemes": {
                    "session": {"type": "apiKey", "in": "cookie", "name": SESSION_COOKIE},
                    "csrf": {"type": "apiKey", "in": "header", "name": "X-CSRF-Token"},
                },
                "responses": {"Error": {"description": "Error", "content": {"application/json": {"schema": {"type": "object", "properties": {
                    "error": {"type": "object", "properties": {"code": {"type": "string"}, "message": {"type": "string"}}}}}}}}},
            },
        })
    });
    a.router.layer(DefaultBodyLimit::max(16 << 20))
}
