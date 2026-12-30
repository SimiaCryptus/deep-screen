use crate::plugins::PluginRegistry;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, post, put},
    Json, Router,
};
use dscr_chat::{discover_providers, list_provider_models, run_chat_turn};
use dscr_core::{
    new_id, new_secret_token, AttachContinuationRequest, BulkSubmitGraphRequest, DscrError,
    LogStream, LsofQuery, PolicyEffect, PollEventsRequest, Principal, PsQuery,
    RequestPreauthorizationRequest, SubmitOperationRequest, TopQuery, WrapperDefinition,
};
use dscr_graph::Engine;
use dscr_mcp::handle_jsonrpc;
use dscr_policy::PolicyRule;
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio_stream::wrappers::{ReceiverStream, UnboundedReceiverStream};
use tokio_util::sync::CancellationToken;
use tower_http::cors::{AllowOrigin, CorsLayer};

include!(concat!(env!("OUT_DIR"), "/dscr_assets.rs"));

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<Engine>,
    pub started_at_ms: i64,
    pub chat_cancels: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// Ephemeral per-daemon secret proving a request came from the local interactive TTY CLI.
    pub human_session_token: String,
    /// Single-use one-time passwords (OTPs) that can be exchanged for a browser session cookie.
    pub pending_otps: Arc<Mutex<HashSet<String>>>,
    /// Active browser session cookie keys issued in exchange for a valid OTP or login.
    pub human_session_cookies: Arc<Mutex<HashSet<String>>>,
    /// Explicit escape hatch for test harnesses; false by default.
    pub allow_unauthenticated_human: bool,
    /// Mounted static UI plugins configured via `dscr daemon start --plugin`.
    pub plugins: Arc<PluginRegistry>,
    /// Optional plugin id served at `/` instead of the built-in Deep Screen UI.
    pub default_ui: Option<String>,
}

pub fn generate_human_session_token() -> String {
    new_secret_token("dscr_human")
}

pub fn generate_login_otp() -> String {
    new_secret_token("dscr_otp")
}

pub fn build_router(state: AppState) -> Router {
    // Only allow loopback origins for CORS; never expose authenticated endpoints to arbitrary origins.
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| {
            origin.to_str().is_ok_and(|o| {
                o.starts_with("http://127.0.0.1:")
                    || o == "http://127.0.0.1"
                    || o.starts_with("http://localhost:")
                    || o == "http://localhost"
                    || o.starts_with("http://[::1]:")
                    || o == "http://[::1]"
            })
        }))
        .allow_methods([
            axum::http::Method::GET,
            axum::http::Method::POST,
            axum::http::Method::PUT,
            axum::http::Method::DELETE,
            axum::http::Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::HeaderName::from_static(HUMAN_TOKEN_HEADER),
            header::HeaderName::from_static(AGENT_KEY_HEADER),
            header::HeaderName::from_static(MCP_SESSION_HEADER),
            header::HeaderName::from_static(PLUGIN_HEADER),
        ]);

    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/plugins", get(list_plugins))
        .route("/api/v1/auth/login", post(auth_login))
        .route("/api/v1/auth/logout", post(auth_logout))
        .route("/api/v1/workspaces", get(list_workspaces))
        .route("/api/v1/presets", get(discover_presets))
        .route("/api/v1/environment", get(inspect_environment))
        .route(
            "/api/v1/operations",
            get(list_operations).post(submit_operation),
        )
        .route(
            "/api/v1/operations/{id}",
            get(get_operation).delete(cancel_operation),
        )
        .route(
            "/api/v1/operations/{id}/continuations",
            post(attach_continuation),
        )
        .route("/api/v1/operations/{id}/retry", post(retry_operation))
        .route("/api/v1/graphs", get(list_graphs))
        .route("/api/v1/graphs/submit", post(submit_graph_bulk))
        .route("/api/v1/graphs/{id}", get(get_graph))
        .route("/api/v1/graphs/{id}/pause", post(pause_graph))
        .route("/api/v1/graphs/{id}/resume", post(resume_graph))
        .route("/api/v1/graphs/{id}/cancel", post(cancel_graph))
        .route("/api/v1/graphs/{id}/retry-failed", post(retry_graph_failed))
        .route("/api/v1/pools", get(get_pool_metrics))
        .route("/api/v1/executions/{id}/signal", post(signal_execution))
        .route("/api/v1/executions/{id}/input", post(send_input))
        .route("/api/v1/executions/{id}/control", post(control_execution))
        .route("/api/v1/executions/{id}/logs", get(get_logs))
        .route("/api/v1/executions/{id}/trace", get(get_trace))
        .route("/api/v1/executions/{id}/pids", get(get_execution_pids))
        .route("/api/v1/executions/{id}/proc", get(get_execution_proc))
        .route("/api/v1/executions/{id}/lsof", get(get_execution_lsof))
        .route("/api/v1/executions/{id}/attach", get(ws_attach))
        .route("/api/v1/proc/{pid}", get(get_proc_pid))
        .route("/api/v1/ps", get(get_ps))
        .route("/api/v1/top", get(get_top))
        .route("/api/v1/lsof", get(get_lsof))
        .route("/api/v1/traces", get(list_traces))
        .route("/api/v1/wrappers", get(list_wrappers).post(upsert_wrapper))
        .route("/api/v1/wrappers/reset", post(reset_wrappers))
        .route(
            "/api/v1/wrappers/{id}",
            get(get_wrapper).put(update_wrapper).delete(delete_wrapper),
        )
        .route("/api/v1/events/poll", post(poll_events))
        .route("/api/v1/events/stream", get(sse_events))
        .route("/api/v1/approvals", get(list_approvals))
        .route("/api/v1/approvals/{id}/decide", post(decide_approval))
        .route("/api/v1/policy/evaluate", post(evaluate_policy))
        .route(
            "/api/v1/policy/rules",
            get(list_policy_rules).post(add_policy_rule),
        )
        .route(
            "/api/v1/policy/rules/{id}",
            put(update_policy_rule).delete(delete_policy_rule),
        )
        .route(
            "/api/v1/policy/requests",
            get(list_policy_requests).post(create_policy_request),
        )
        .route("/api/v1/policy/requests/{id}", get(get_policy_request))
        .route(
            "/api/v1/policy/requests/{id}/decide",
            post(decide_policy_request),
        )
        .route("/api/v1/tokens", get(list_tokens).post(create_token))
        .route("/api/v1/tokens/{id}", delete(revoke_token))
        .route("/api/v1/export", get(export_bundle))
        // Optional built-in `genai` chat endpoints (root/human only)
        .route("/api/v1/chat/providers", get(chat_providers))
        .route("/api/v1/chat/models", get(chat_models))
        .route(
            "/api/v1/chat/sessions",
            get(list_chat_sessions).post(create_chat_session),
        )
        .route(
            "/api/v1/chat/sessions/{id}",
            get(get_chat_session).delete(delete_chat_session),
        )
        .route(
            "/api/v1/chat/sessions/{id}/messages",
            post(post_chat_message),
        )
        .route("/api/v1/chat/sessions/{id}/cancel", post(cancel_chat_turn))
        // MCP Streamable HTTP endpoint
        .route("/mcp", post(mcp_http_post))
        // Always-reachable built-in Deep Screen UI under /_dscr/
        .route("/_dscr", get(redirect_dscr_slash))
        .route("/_dscr/", get(serve_embedded_ui_prefixed_root))
        .route("/_dscr/{*path}", get(serve_embedded_ui_prefixed))
        // Mounted UI plugins under /plugins/{id}/
        .route("/plugins/{id}", get(redirect_plugin_slash))
        .route("/plugins/{id}/", get(serve_plugin_ui_root))
        .route("/plugins/{id}/{*path}", get(serve_plugin_ui))
        // Root UI fallback (default plugin if configured, else embedded UI)
        .fallback(get(serve_root_ui))
        .layer(cors)
        .with_state(state)
}

const HUMAN_SESSION_COOKIE: &str = "dscr_human_session";
pub const HUMAN_TOKEN_HEADER: &str = "x-dscr-human-token";
pub const AGENT_KEY_HEADER: &str = "x-dscr-agent-key";
pub const MCP_SESSION_HEADER: &str = "mcp-session-id";
pub const PRINCIPAL_ID_HEADER: &str = "x-dscr-principal-id";
pub const PLUGIN_HEADER: &str = "x-dscr-plugin";

const PLUGIN_HTML_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self' ws://127.0.0.1:* ws://localhost:*; frame-ancestors 'self'";

fn extract_plugin_tag(headers: &HeaderMap, state: &AppState) -> Option<String> {
    let raw = headers.get(PLUGIN_HEADER)?.to_str().ok()?.trim();
    if state.plugins.get(raw).is_some() {
        Some(format!("plugin:{raw}"))
    } else {
        None
    }
}

fn local_human_principal() -> Principal {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "local".into());
    Principal::human(user)
}

fn extract_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                return Some(v.trim());
            }
        }
    }
    None
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn has_valid_human_session(headers: &HeaderMap, state: &AppState) -> bool {
    if let Some(tok) = headers
        .get(HUMAN_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    {
        if constant_time_eq(tok, &state.human_session_token) {
            return true;
        }
    }
    if let Some(cookie_tok) = extract_cookie(headers, HUMAN_SESSION_COOKIE) {
        // Reject cross-site requests carrying cookies even if SameSite were bypassed.
        if let Some(sfs) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
            if sfs != "same-origin" && sfs != "none" {
                return false;
            }
        }
        let cookies = state.human_session_cookies.lock().unwrap();
        if cookies.iter().any(|c| constant_time_eq(cookie_tok, c)) {
            return true;
        }
    }
    false
}

fn consume_otp(state: &AppState, candidate: &str) -> bool {
    let candidate = candidate.trim();
    if candidate.is_empty() {
        return false;
    }
    let mut otps = state.pending_otps.lock().unwrap();
    let matched = otps
        .iter()
        .find(|o| constant_time_eq(candidate, o))
        .cloned();
    if let Some(m) = matched {
        otps.remove(&m);
        true
    } else {
        false
    }
}

fn issue_human_session_cookie(state: &AppState) -> String {
    let cookie_key = new_secret_token("dscr_sess");
    state
        .human_session_cookies
        .lock()
        .unwrap()
        .insert(cookie_key.clone());
    format!("{HUMAN_SESSION_COOKIE}={cookie_key}; HttpOnly; SameSite=Strict; Path=/")
}

fn extract_agent_key(
    headers: &HeaderMap,
    accept_mcp_session: bool,
) -> Result<Option<&str>, Response> {
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let Some(tok) = auth.strip_prefix("Bearer ").map(str::trim) else {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unsupported Authorization scheme; expected Bearer token" })),
            )
                .into_response());
        };
        if tok.is_empty() {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "empty Bearer token" })),
            )
                .into_response());
        }
        return Ok(Some(tok));
    }
    if let Some(tok) = headers
        .get(AGENT_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(Some(tok));
    }
    if accept_mcp_session {
        if let Some(tok) = headers
            .get(MCP_SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(tok));
        }
    }
    Ok(None)
}

fn resolve_agent_token(
    headers: &HeaderMap,
    state: &AppState,
    accept_mcp_session: bool,
) -> Result<Option<Principal>, Response> {
    let Some(tok) = extract_agent_key(headers, accept_mcp_session)? else {
        return Ok(None);
    };
    match state.engine.store.lookup_token(tok) {
        Ok(Some(p)) => Ok(Some(p)),
        Ok(None) => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid or revoked agent key" })),
        )
            .into_response()),
        Err(e) => Err(map_err(e)),
    }
}

/// Resolve the caller principal for `/api/v1/*` endpoints.
/// Strictly fail-closed: requires either a valid agent Bearer/key token or a valid
/// local human session cookie/token. Unauthenticated requests return `401 Unauthorized`.
fn resolve_api_principal(headers: &HeaderMap, state: &AppState) -> Result<Principal, Response> {
    if let Some(p) = resolve_agent_token(headers, state, false)? {
        return Ok(p);
    }
    if has_valid_human_session(headers, state) || state.allow_unauthenticated_human {
        return Ok(local_human_principal());
    }
    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "authentication required: open the one-time login link from `dscr daemon start` or present a valid agent key"
        })),
    )
        .into_response())
}

/// Require an authenticated root/human principal.
fn require_human_principal(headers: &HeaderMap, state: &AppState) -> Result<Principal, Response> {
    let principal = resolve_api_principal(headers, state)?;
    if !principal.is_human() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "root human session required for this action" })),
        )
            .into_response());
    }
    Ok(principal)
}

fn sanitize_agent_hint(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    if cleaned.is_empty() {
        "mcp".into()
    } else {
        cleaned.to_ascii_lowercase()
    }
}

/// Resolve or auto-assign an agent principal for `POST /mcp`.
/// Never resolves to a human principal. If no key is provided, mints and persists a unique
/// auto-assigned agent key so command approvals and ownership isolation are enforced securely.
fn resolve_or_assign_mcp_principal(
    headers: &HeaderMap,
    state: &AppState,
    body: &Value,
) -> Result<(Principal, Option<String>), Response> {
    if let Some(p) = resolve_agent_token(headers, state, true)? {
        if p.is_human() {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "human principals are not permitted on /mcp" })),
            )
                .into_response());
        }
        return Ok((p, None));
    }

    // No key supplied: auto-assign a fresh cryptographically random agent key and unique principal.
    let hint = body
        .pointer("/params/clientInfo/name")
        .and_then(Value::as_str)
        .map(sanitize_agent_hint)
        .unwrap_or_else(|| "mcp".into());
    let principal = Principal::agent(hint.clone(), Some(new_id("auto")));
    let raw_key = new_secret_token("dscr_tok");
    let label = format!("Auto-assigned MCP agent ({hint})");
    if let Err(e) =
        state
            .engine
            .store
            .store_token_with_meta(&raw_key, &principal, Some(label), "auto")
    {
        return Err(map_err(e));
    }
    Ok((principal, Some(raw_key)))
}

fn check_loopback_host(headers: &HeaderMap) -> Result<(), Response> {
    if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        let h = host.split(':').next().unwrap_or(host);
        if h != "127.0.0.1" && h != "localhost" && h != "[::1]" && h != "::1" {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": format!("disallowed Host header: {host}") })),
            )
                .into_response());
        }
    }
    Ok(())
}

fn map_err(e: DscrError) -> Response {
    let status = match e {
        DscrError::NotFound(_) => StatusCode::NOT_FOUND,
        DscrError::Conflict(_) | DscrError::CycleDetected(_) => StatusCode::CONFLICT,
        DscrError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
        DscrError::PolicyDenied(_) => StatusCode::FORBIDDEN,
        DscrError::Locked(_) => StatusCode::LOCKED,
        DscrError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": e.to_string() }))).into_response()
}

async fn health(headers: HeaderMap, State(state): State<AppState>) -> impl IntoResponse {
    let caller = resolve_api_principal(&headers, &state).ok();
    let authenticated = caller.is_some();
    let is_human = caller.as_ref().is_some_and(Principal::is_human);
    let principal_id = caller.as_ref().map(|p| p.id.clone());

    let active_count = match caller {
        Some(ref p) if p.is_human() => state
            .engine
            .store
            .list_active_executions(None)
            .map(|v| v.len())
            .unwrap_or(0),
        Some(ref p) => state
            .engine
            .store
            .list_active_executions(None)
            .map(|v| {
                v.into_iter()
                    .filter(|(_, op)| p.can_access(&op.created_by))
                    .count()
            })
            .unwrap_or(0),
        None => 0,
    };
    let chat_available = if is_human {
        discover_providers().iter().any(|p| p.configured)
    } else {
        false
    };
    let default_workspace = if authenticated {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };
    let plugins_list = if authenticated {
        state.plugins.list_info(state.default_ui.as_deref())
    } else {
        Vec::new()
    };
    Json(json!({
        "ok": true,
        "service": "deep-screen",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_ms": dscr_core::now_ms() - state.started_at_ms,
        "active_executions": active_count,
        "embedded_ui": EMBEDDED_UI_AVAILABLE,
        "chat_available": chat_available,
        "default_workspace": default_workspace,
        "authenticated": authenticated,
        "is_human": is_human,
        "principal_id": principal_id,
        "plugins": plugins_list,
        "default_ui": if authenticated { state.default_ui.clone() } else { None },
    }))
}

async fn list_plugins(headers: HeaderMap, State(state): State<AppState>) -> Response {
    if let Err(r) = resolve_api_principal(&headers, &state) {
        return r;
    }
    let plugins = state.plugins.list_info(state.default_ui.as_deref());
    Json(json!({
        "plugins": plugins,
        "default_ui": state.default_ui,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct AuthLoginBody {
    otp: Option<String>,
    token: Option<String>,
}

async fn auth_login(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(body): Json<AuthLoginBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let ok_otp = body.otp.as_deref().is_some_and(|o| consume_otp(&state, o));
    let ok_tok = body
        .token
        .as_deref()
        .map(str::trim)
        .is_some_and(|t| !t.is_empty() && constant_time_eq(t, &state.human_session_token));

    if !ok_otp && !ok_tok {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid or already-used one-time password or human token" })),
        )
            .into_response();
    }
    let cookie = issue_human_session_cookie(&state);
    let mut resp = Json(json!({
        "ok": true,
        "principal_id": local_human_principal().id,
    }))
    .into_response();
    if let Ok(val) = header::HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    resp
}

async fn auth_logout(headers: HeaderMap, State(state): State<AppState>) -> Response {
    if let Some(cookie_tok) = extract_cookie(&headers, HUMAN_SESSION_COOKIE) {
        let mut cookies = state.human_session_cookies.lock().unwrap();
        let matched = cookies
            .iter()
            .find(|c| constant_time_eq(cookie_tok, c))
            .cloned();
        if let Some(m) = matched {
            cookies.remove(&m);
        }
    }
    let mut resp = Json(json!({ "ok": true })).into_response();
    if let Ok(val) = header::HeaderValue::from_str(&format!(
        "{HUMAN_SESSION_COOKIE}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0"
    )) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    resp
}

async fn list_workspaces(headers: HeaderMap, State(state): State<AppState>) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if !principal.is_human() {
        let ops = state
            .engine
            .store
            .list_operations(None, 500)
            .unwrap_or_default();
        let mut ws: Vec<String> = ops
            .into_iter()
            .filter(|op| principal.can_access(&op.created_by))
            .map(|op| op.workspace)
            .collect();
        ws.sort();
        ws.dedup();
        return Json(json!({ "workspaces": ws })).into_response();
    }
    let mut ws = state.engine.store.list_workspaces().unwrap_or_default();
    let cwd = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .to_string_lossy()
        .into_owned();
    if !ws.contains(&cwd) {
        ws.insert(0, cwd);
    }
    Json(json!({ "workspaces": ws })).into_response()
}

#[derive(Deserialize)]
struct WorkspaceQuery {
    workspace: Option<String>,
    include_external: Option<bool>,
}

async fn discover_presets(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<WorkspaceQuery>,
) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    let ws = q.workspace.unwrap_or_else(|| {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .to_string_lossy()
            .into_owned()
    });
    let root = PathBuf::from(&ws);
    let mut presets: Vec<Value> = Vec::new();

    // Detect package.json scripts
    if let Ok(raw) = std::fs::read_to_string(root.join("package.json")) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(scripts) = val.get("scripts").and_then(Value::as_object) {
                for (name, cmd) in scripts.iter().take(12) {
                    presets.push(json!({
                        "source": "package.json",
                        "label": format!("npm run {name}"),
                        "command": ["npm", "run", name],
                        "description": cmd.as_str().unwrap_or(""),
                    }));
                }
            }
        }
    }
    // Detect Cargo.toml
    if root.join("Cargo.toml").is_file() {
        presets.push(json!({ "source": "Cargo.toml", "label": "cargo check", "command": ["cargo", "check"], "description": "Check Rust workspace" }));
        presets.push(json!({ "source": "Cargo.toml", "label": "cargo test", "command": ["cargo", "test"], "description": "Run Rust test suite" }));
        presets.push(json!({ "source": "Cargo.toml", "label": "cargo build", "command": ["cargo", "build"], "description": "Build Rust workspace" }));
    }
    // Detect Makefile targets
    if let Ok(raw) = std::fs::read_to_string(root.join("Makefile")) {
        for line in raw.lines() {
            if let Some((target, _)) = line.split_once(':') {
                let t = target.trim();
                if !t.is_empty()
                    && !t.starts_with('.')
                    && !t.contains(' ')
                    && !t.contains('$')
                    && presets.len() < 24
                {
                    presets.push(json!({
                        "source": "Makefile",
                        "label": format!("make {t}"),
                        "command": ["make", t],
                        "description": format!("Makefile target {t}"),
                    }));
                }
            }
        }
    }
    Json(json!({ "workspace": ws, "presets": presets })).into_response()
}

async fn inspect_environment(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<WorkspaceQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let ws = q.workspace.unwrap_or_else(|| {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .to_string_lossy()
            .into_owned()
    });
    match state
        .engine
        .inspect_environment(&principal, &ws, q.include_external.unwrap_or(true))
    {
        Ok(snap) => Json(snap).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct ListOpsQuery {
    workspace: Option<String>,
    limit: Option<usize>,
}

async fn list_operations(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<ListOpsQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state
        .engine
        .store
        .list_operations(q.workspace.as_deref(), q.limit.unwrap_or(100))
    {
        Ok(ops) => {
            let filtered: Vec<_> = ops
                .into_iter()
                .filter(|op| principal.can_access(&op.created_by))
                .collect();
            Json(json!({ "operations": filtered })).into_response()
        }
        Err(e) => map_err(e),
    }
}

async fn submit_operation(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(mut req): Json<SubmitOperationRequest>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Some(tag) = extract_plugin_tag(&headers, &state) {
        if !req.intent.tags.contains(&tag) {
            req.intent.tags.push(tag);
        }
    }
    match state.engine.submit_operation(&principal, req) {
        Ok(res) => (StatusCode::CREATED, Json(res)).into_response(),
        Err(e) => map_err(e),
    }
}

async fn get_operation(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match (
        state.engine.get_operation_for_principal(&principal, &id),
        state.engine.store.list_executions_for_op(&id),
    ) {
        (Ok(op), Ok(execs)) => {
            Json(json!({ "operation": op, "executions": execs })).into_response()
        }
        (Err(e), _) | (_, Err(e)) => map_err(e),
    }
}

async fn cancel_operation(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.cancel_operation(&principal, &id) {
        Ok(op) => Json(op).into_response(),
        Err(e) => map_err(e),
    }
}

async fn attach_continuation(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<AttachContinuationRequest>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.attach_continuation(&principal, &id, req) {
        Ok(res) => (StatusCode::CREATED, Json(res)).into_response(),
        Err(e) => map_err(e),
    }
}

async fn retry_operation(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.retry_operation(&principal, &id) {
        Ok(exec) => Json(exec).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct ListGraphsQuery {
    workspace: Option<String>,
    tag: Option<String>,
    limit: Option<usize>,
}

async fn list_graphs(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<ListGraphsQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let limit = q.limit.unwrap_or(30).clamp(1, 200);
    match state.engine.list_graphs_for_principal(
        &principal,
        q.workspace.as_deref(),
        q.tag.as_deref(),
        limit,
    ) {
        Ok(graphs) => Json(json!({ "graphs": graphs })).into_response(),
        Err(e) => map_err(e),
    }
}

async fn submit_graph_bulk(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(mut req): Json<BulkSubmitGraphRequest>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Some(tag) = extract_plugin_tag(&headers, &state) {
        for node in &mut req.nodes {
            if !node.operation.intent.tags.contains(&tag) {
                node.operation.intent.tags.push(tag.clone());
            }
        }
    }
    match state.engine.submit_graph_bulk(&principal, req) {
        Ok(res) => (StatusCode::CREATED, Json(res)).into_response(),
        Err(e) => map_err(e),
    }
}

async fn pause_graph(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.pause_graph(&principal, &id) {
        Ok(paused) => Json(json!({ "graph_id": id, "paused": paused })).into_response(),
        Err(e) => map_err(e),
    }
}

async fn resume_graph(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.resume_graph(&principal, &id) {
        Ok(paused) => Json(json!({ "graph_id": id, "paused": paused })).into_response(),
        Err(e) => map_err(e),
    }
}

async fn cancel_graph(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.cancel_graph(&principal, &id) {
        Ok(cancelled) => Json(json!({ "graph_id": id, "cancelled": cancelled })).into_response(),
        Err(e) => map_err(e),
    }
}

async fn retry_graph_failed(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.retry_graph_failed(&principal, &id) {
        Ok(retried) => Json(json!({ "graph_id": id, "retried": retried })).into_response(),
        Err(e) => map_err(e),
    }
}

async fn get_pool_metrics(headers: HeaderMap, State(state): State<AppState>) -> Response {
    if let Err(r) = resolve_api_principal(&headers, &state) {
        return r;
    }
    Json(state.engine.pool_metrics()).into_response()
}

async fn get_graph(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.get_graph_for_principal(&principal, &id) {
        Ok(g) => Json(g).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct SignalBody {
    #[serde(default = "default_sigterm")]
    signal: String,
}
fn default_sigterm() -> String {
    "SIGTERM".into()
}

async fn signal_execution(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SignalBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.signal_execution(&principal, &id, &body.signal) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct InputBody {
    input: String,
}

async fn send_input(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<InputBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Err(e) = state.engine.get_execution_for_principal(&principal, &id) {
        return map_err(e);
    }
    match state
        .engine
        .supervisor
        .write_input(
            &id,
            &principal.id,
            principal.is_human(),
            body.input.into_bytes(),
        )
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct ControlBody {
    action: String, // "take" | "release"
}

async fn control_execution(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ControlBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if !principal.is_human() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "human session required to take/release interactive PTY control"
            })),
        )
            .into_response();
    }
    let res = match body.action.as_str() {
        "take" => state.engine.supervisor.take_control(&id, &principal.id),
        "release" => state.engine.supervisor.release_control(&id),
        other => Err(DscrError::InvalidInput(format!("unknown action: {other}"))),
    };
    match res {
        Ok(()) => {
            if let Ok(ex) = state.engine.store.get_execution(&id) {
                if let Ok(op) = state.engine.store.get_operation(&ex.op_id) {
                    let _ = state.engine.store.emit_event(
                        &op.workspace,
                        Some(&op.graph_id),
                        Some(&op.id),
                        Some(&id),
                        &principal.id,
                        if body.action == "take" {
                            "pty.control_taken"
                        } else {
                            "pty.control_released"
                        },
                        json!({ "principal": principal.id }),
                    );
                }
            }
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct LogsQuery {
    stream: Option<String>,
    offset: Option<u64>,
    limit: Option<usize>,
    tail_bytes: Option<usize>,
}

async fn get_logs(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<LogsQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Err(e) = state.engine.get_execution_for_principal(&principal, &id) {
        return map_err(e);
    }
    let stream = LogStream::parse(q.stream.as_deref().unwrap_or("stdout"));
    let res = if let Some(off) = q.offset {
        state
            .engine
            .store
            .logs()
            .read_range(&id, stream, off, q.limit.unwrap_or(65536))
    } else {
        state
            .engine
            .store
            .logs()
            .read_tail(&id, stream, q.tail_bytes.unwrap_or(65536))
    };
    match res {
        Ok(chunk) => Json(json!({
            "exec_id": id,
            "stream": stream.as_str(),
            "offset": chunk.offset,
            "next_offset": chunk.next_offset,
            "total_bytes": chunk.total_bytes,
            "text": String::from_utf8_lossy(&chunk.data),
        }))
        .into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct TraceQuery {
    offset: Option<u64>,
    limit: Option<usize>,
    tail_bytes: Option<usize>,
    download: Option<bool>,
}

async fn get_trace(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<TraceQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (exec, _op) = match state.engine.get_execution_for_principal(&principal, &id) {
        Ok(pair) => pair,
        Err(e) => return map_err(e),
    };
    let res = if let Some(off) = q.offset {
        state
            .engine
            .store
            .logs()
            .read_range(&id, LogStream::Trace, off, q.limit.unwrap_or(131072))
    } else if q.download.unwrap_or(false) {
        state
            .engine
            .store
            .logs()
            .read_range(&id, LogStream::Trace, 0, q.limit.unwrap_or(4 * 1024 * 1024))
    } else {
        state
            .engine
            .store
            .logs()
            .read_tail(&id, LogStream::Trace, q.tail_bytes.unwrap_or(131072))
    };
    match res {
        Ok(chunk) => {
            if q.download.unwrap_or(false) {
                let mut resp = (StatusCode::OK, chunk.data).into_response();
                resp.headers_mut().insert(
                    header::CONTENT_TYPE,
                    header::HeaderValue::from_static("text/plain; charset=utf-8"),
                );
                if let Ok(cd) = header::HeaderValue::from_str(&format!(
                    "attachment; filename=\"{id}.trace.log\""
                )) {
                    resp.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
                }
                return resp;
            }
            Json(json!({
                "exec_id": id,
                "op_id": exec.op_id,
                "wrapper_id": exec.wrapper_id,
                "has_trace": exec.wrapper_id.is_some() || chunk.total_bytes > 0,
                "offset": chunk.offset,
                "next_offset": chunk.next_offset,
                "total_bytes": chunk.total_bytes,
                "text": String::from_utf8_lossy(&chunk.data),
            }))
            .into_response()
        }
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct ListTracesQuery {
    workspace: Option<String>,
    wrapper_id: Option<String>,
    limit: Option<usize>,
}

async fn list_traces(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<ListTracesQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    match state
        .engine
        .store
        .list_traces(q.workspace.as_deref(), q.wrapper_id.as_deref(), limit)
    {
        Ok(traces) => {
            let filtered: Vec<_> = traces
                .into_iter()
                .filter(|t| principal.can_access(&t.created_by))
                .collect();
            Json(json!({ "traces": filtered })).into_response()
        }
        Err(e) => map_err(e),
    }
}

async fn list_wrappers(headers: HeaderMap, State(state): State<AppState>) -> Response {
    if let Err(r) = resolve_api_principal(&headers, &state) {
        return r;
    }
    Json(json!({ "wrappers": state.engine.wrappers().list() })).into_response()
}

async fn get_wrapper(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = resolve_api_principal(&headers, &state) {
        return r;
    }
    match state.engine.wrappers().get_status(&id) {
        Some(w) => Json(json!({ "wrapper": w })).into_response(),
        None => map_err(DscrError::NotFound(format!("wrapper '{id}'"))),
    }
}

async fn upsert_wrapper(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(def): Json<WrapperDefinition>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state.engine.wrappers().upsert(def, true) {
        Ok(w) => (StatusCode::CREATED, Json(json!({ "wrapper": w }))).into_response(),
        Err(e) => map_err(e),
    }
}

async fn update_wrapper(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(mut def): Json<WrapperDefinition>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    def.id = id;
    match state.engine.wrappers().upsert(def, true) {
        Ok(w) => Json(json!({ "wrapper": w })).into_response(),
        Err(e) => map_err(e),
    }
}

async fn delete_wrapper(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state.engine.wrappers().remove(&id, true) {
        Ok(true) => Json(json!({ "ok": true, "deleted": id })).into_response(),
        Ok(false) => map_err(DscrError::NotFound(format!("wrapper '{id}'"))),
        Err(e) => map_err(e),
    }
}

async fn reset_wrappers(headers: HeaderMap, State(state): State<AppState>) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state.engine.wrappers().reset_defaults(true) {
        Ok(wrappers) => Json(json!({ "wrappers": wrappers })).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct ProcQuery {
    include_env: Option<bool>,
}

async fn get_proc_pid(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(pid): Path<u32>,
    Query(q): Query<ProcQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let eng = state.engine.clone();
    let include_env = q.include_env.unwrap_or(false);
    match tokio::task::spawn_blocking(move || eng.inspect_proc(&principal, pid, include_env)).await
    {
        Ok(Ok(snap)) => Json(snap).into_response(),
        Ok(Err(e)) => map_err(e),
        Err(e) => map_err(DscrError::Internal(e.to_string())),
    }
}

async fn get_execution_pids(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let eng = state.engine.clone();
    let eid = id.clone();
    match tokio::task::spawn_blocking(move || eng.get_execution_pids(&principal, &eid)).await {
        Ok(Ok(pids)) => Json(json!({ "exec_id": id, "pids": pids })).into_response(),
        Ok(Err(e)) => map_err(e),
        Err(e) => map_err(DscrError::Internal(e.to_string())),
    }
}

async fn get_execution_proc(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<ProcQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let eng = state.engine.clone();
    let eid = id.clone();
    let include_env = q.include_env.unwrap_or(false);
    match tokio::task::spawn_blocking(move || {
        eng.inspect_execution_proc(&principal, &eid, include_env)
    })
    .await
    {
        Ok(Ok(processes)) => Json(json!({ "exec_id": id, "processes": processes })).into_response(),
        Ok(Err(e)) => map_err(e),
        Err(e) => map_err(DscrError::Internal(e.to_string())),
    }
}

async fn get_execution_lsof(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(mut q): Query<LsofQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Err(e) = state.engine.get_execution_for_principal(&principal, &id) {
        return map_err(e);
    }
    q.exec_id = Some(id);
    let eng = state.engine.clone();
    match tokio::task::spawn_blocking(move || eng.query_lsof(&principal, &q)).await {
        Ok(Ok(resp)) => Json(resp).into_response(),
        Ok(Err(e)) => map_err(e),
        Err(e) => map_err(DscrError::Internal(e.to_string())),
    }
}

async fn get_ps(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<PsQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let eng = state.engine.clone();
    match tokio::task::spawn_blocking(move || eng.query_ps(&principal, &q)).await {
        Ok(Ok(resp)) => Json(resp).into_response(),
        Ok(Err(e)) => map_err(e),
        Err(e) => map_err(DscrError::Internal(e.to_string())),
    }
}

async fn get_top(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<TopQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let eng = state.engine.clone();
    match tokio::task::spawn_blocking(move || eng.query_top(&principal, &q)).await {
        Ok(Ok(resp)) => Json(resp).into_response(),
        Ok(Err(e)) => map_err(e),
        Err(e) => map_err(DscrError::Internal(e.to_string())),
    }
}

async fn get_lsof(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<LsofQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let eng = state.engine.clone();
    match tokio::task::spawn_blocking(move || eng.query_lsof(&principal, &q)).await {
        Ok(Ok(resp)) => Json(resp).into_response(),
        Ok(Err(e)) => map_err(e),
        Err(e) => map_err(DscrError::Internal(e.to_string())),
    }
}

async fn ws_attach(
    headers: HeaderMap,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(exec_id): Path<String>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Err(e) = state
        .engine
        .get_execution_for_principal(&principal, &exec_id)
    {
        return map_err(e);
    }
    ws.on_upgrade(move |socket| handle_ws_attach(socket, state, exec_id, principal))
}

async fn handle_ws_attach(
    socket: WebSocket,
    state: AppState,
    exec_id: String,
    principal: Principal,
) {
    let (mut sender, mut receiver) = socket.split();
    let sub = state.engine.supervisor.subscribe_output(&exec_id);
    let (replay, mut rx, interactive) = match sub {
        Ok(v) => v,
        Err(_) => {
            // Fall back to historical log replay for settled executions
            let text = state
                .engine
                .store
                .logs()
                .read_tail(&exec_id, LogStream::Pty, 65536)
                .ok()
                .filter(|c| !c.data.is_empty())
                .or_else(|| {
                    state
                        .engine
                        .store
                        .logs()
                        .read_tail(&exec_id, LogStream::Stdout, 65536)
                        .ok()
                })
                .map(|c| String::from_utf8_lossy(&c.data).into_owned())
                .unwrap_or_default();
            let _ = sender
                .send(Message::Text(
                    json!({ "type": "replay", "data": text, "live": false })
                        .to_string()
                        .into(),
                ))
                .await;
            return;
        }
    };

    let _ = sender
        .send(Message::Text(
            json!({
                "type": "replay",
                "data": String::from_utf8_lossy(&replay),
                "live": true,
                "interactive": interactive,
            })
            .to_string()
            .into(),
        ))
        .await;

    let send_task = tokio::spawn(async move {
        while let Ok(frame) = rx.recv().await {
            let msg = json!({
                "type": "output",
                "stream": frame.stream.as_str(),
                "data": String::from_utf8_lossy(&frame.data),
                "offset": frame.offset,
            });
            if sender
                .send(Message::Text(msg.to_string().into()))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(txt) = msg {
            if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                match val.get("type").and_then(Value::as_str) {
                    Some("input") => {
                        if let Some(data) = val.get("data").and_then(Value::as_str) {
                            let _ = state
                                .engine
                                .supervisor
                                .write_input(
                                    &exec_id,
                                    &principal.id,
                                    principal.is_human(),
                                    data.as_bytes().to_vec(),
                                )
                                .await;
                        }
                    }
                    Some("resize") => {
                        if let (Some(c), Some(r)) = (
                            val.get("cols").and_then(Value::as_u64),
                            val.get("rows").and_then(Value::as_u64),
                        ) {
                            let _ = state
                                .engine
                                .supervisor
                                .resize_pty(&exec_id, c as u16, r as u16)
                                .await;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    send_task.abort();
}

async fn poll_events(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(req): Json<PollEventsRequest>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.poll_events(&principal, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct SseQuery {
    after_event: Option<i64>,
    workspace: Option<String>,
}

async fn sse_events(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<SseQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<SseEvent, Infallible>>(128);
    let after = q.after_event.unwrap_or(0);
    let ws_filter = q.workspace.clone();
    let engine = state.engine.clone();

    tokio::spawn(async move {
        // Backlog (principal-filtered)
        if let Ok(backlog) = engine
            .store
            .query_events(after, ws_filter.as_deref(), None, 200)
        {
            for ev in backlog {
                if !engine.can_access_event(&principal, &ev) {
                    continue;
                }
                if let Ok(s) = serde_json::to_string(&ev) {
                    if tx
                        .send(Ok(SseEvent::default().event("event").data(s)))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
        let mut sub = engine.store.subscribe_events();
        while let Ok(ev) = sub.recv().await {
            if ws_filter.as_deref().is_some_and(|w| w != ev.workspace) {
                continue;
            }
            if !engine.can_access_event(&principal, &ev) {
                continue;
            }
            if let Ok(s) = serde_json::to_string(&ev) {
                if tx
                    .send(Ok(SseEvent::default().event("event").data(s)))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    });

    Sse::new(ReceiverStream::new(rx))
        .keep_alive(KeepAlive::default())
        .into_response()
}

#[derive(Deserialize)]
struct ApprovalsQuery {
    pending_only: Option<bool>,
}

async fn list_approvals(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<ApprovalsQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state
        .engine
        .store
        .list_approvals(q.pending_only.unwrap_or(false))
    {
        Ok(list) => {
            let enriched: Vec<Value> = list
                .into_iter()
                .filter(|a| principal.can_access(&a.requested_by))
                .map(|a| {
                    let op = state.engine.store.get_operation(&a.op_id).ok();
                    json!({ "approval": a, "operation": op })
                })
                .collect();
            Json(json!({ "approvals": enriched })).into_response()
        }
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct DecideBody {
    approve: bool,
    note: Option<String>,
    #[serde(default)]
    save_rule: bool,
    #[serde(default)]
    require_wrapper: Option<String>,
}

async fn decide_approval(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DecideBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if !principal.is_human() && !principal.has_scope("approve") {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "human session required to decide approvals (use the Web UI or an interactive terminal 'dscr approve')"
            })),
        )
            .into_response();
    }
    match state.engine.decide_approval(
        &principal,
        &id,
        body.approve,
        body.note,
        body.save_rule,
        body.require_wrapper,
    ) {
        Ok(apr) => Json(apr).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct PolicyEvalBody {
    principal_id: String,
    workspace: String,
    command: Vec<String>,
    #[serde(default)]
    interactive: bool,
}

async fn evaluate_policy(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(body): Json<PolicyEvalBody>,
) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    let p = if body.principal_id.starts_with("human:") {
        Principal::human(body.principal_id)
    } else {
        let rest = body
            .principal_id
            .strip_prefix("agent:")
            .unwrap_or(&body.principal_id);
        let mut parts = rest.splitn(2, ':');
        let platform = parts.next().unwrap_or("unknown");
        let session = parts.next().map(str::to_string);
        Principal::agent(platform, session)
    };
    let dec =
        state
            .engine
            .policy
            .evaluate_execute(&p, &body.workspace, &body.command, body.interactive);
    Json(dec).into_response()
}

// --- Policy Rule Management (Root / Human Only) ---

async fn list_policy_rules(headers: HeaderMap, State(state): State<AppState>) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    let rules = state.engine.policy.list_rules();
    Json(json!({ "rules": rules })).into_response()
}

#[derive(Deserialize)]
struct AddPolicyRuleBody {
    id: Option<String>,
    effect: PolicyEffect,
    #[serde(default)]
    principals: Vec<String>,
    #[serde(default)]
    workspaces: Vec<String>,
    #[serde(default)]
    command_prefix: Vec<Vec<String>>,
    #[serde(default)]
    command_regex: Option<String>,
    #[serde(default)]
    interactive: Option<bool>,
    #[serde(default)]
    require_wrapper: Option<String>,
    #[serde(default)]
    require_wrapper_args: Vec<String>,
    #[serde(default)]
    reason: Option<String>,
}

async fn add_policy_rule(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(body): Json<AddPolicyRuleBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    let rule = PolicyRule {
        id: body
            .id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| new_id("rule")),
        effect: body.effect,
        principals: body.principals,
        workspaces: body.workspaces,
        command_prefix: body.command_prefix,
        command_regex: body.command_regex.filter(|s| !s.trim().is_empty()),
        interactive: body.interactive,
        require_wrapper: body
            .require_wrapper
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        require_wrapper_args: body.require_wrapper_args,
        reason: body.reason.filter(|s| !s.trim().is_empty()),
    };
    match state.engine.policy.add_rule(rule.clone(), true) {
        Ok(()) => (StatusCode::CREATED, Json(json!({ "rule": rule }))).into_response(),
        Err(e) => map_err(e),
    }
}

async fn update_policy_rule(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<AddPolicyRuleBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    let rule = PolicyRule {
        id: id.clone(),
        effect: body.effect,
        principals: body.principals,
        workspaces: body.workspaces,
        command_prefix: body.command_prefix,
        command_regex: body.command_regex.filter(|s| !s.trim().is_empty()),
        interactive: body.interactive,
        require_wrapper: body
            .require_wrapper
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        require_wrapper_args: body.require_wrapper_args,
        reason: body.reason.filter(|s| !s.trim().is_empty()),
    };
    match state.engine.policy.update_rule(&id, rule.clone(), true) {
        Ok(true) => Json(json!({ "rule": rule })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("policy rule '{id}' not found") })),
        )
            .into_response(),
        Err(e) => map_err(e),
    }
}

async fn delete_policy_rule(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state.engine.policy.remove_rule(&id, true) {
        Ok(true) => Json(json!({ "ok": true, "deleted": id })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("policy rule '{id}' not found") })),
        )
            .into_response(),
        Err(e) => map_err(e),
    }
}

// --- Preauthorization Policy Requests (Agents/Scripts request; Root Human approves) ---

async fn list_policy_requests(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<ApprovalsQuery>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state
        .engine
        .store
        .list_policy_requests(q.pending_only.unwrap_or(false))
    {
        Ok(list) => {
            let filtered: Vec<_> = list
                .into_iter()
                .filter(|r| principal.can_access(&r.requested_by))
                .collect();
            Json(json!({ "requests": filtered })).into_response()
        }
        Err(e) => map_err(e),
    }
}

async fn get_policy_request(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.store.get_policy_request(&id) {
        Ok(req) => {
            if !principal.can_access(&req.requested_by) {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "cannot access another principal's policy request" })),
                )
                    .into_response();
            }
            Json(req).into_response()
        }
        Err(e) => map_err(e),
    }
}

async fn create_policy_request(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(body): Json<RequestPreauthorizationRequest>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match resolve_api_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.request_preauthorization(&principal, body) {
        Ok(preq) => (StatusCode::CREATED, Json(preq)).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct DecidePolicyRequestBody {
    approve: bool,
    note: Option<String>,
    #[serde(default)]
    require_wrapper: Option<String>,
}

async fn decide_policy_request(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DecidePolicyRequestBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let principal = match require_human_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match state.engine.decide_policy_request(
        &principal,
        &id,
        body.approve,
        body.note,
        body.require_wrapper,
    ) {
        Ok(updated) => Json(updated).into_response(),
        Err(e) => map_err(e),
    }
}

// --- Agent Key Coining & Management (Root / Human Only) ---

async fn list_tokens(headers: HeaderMap, State(state): State<AppState>) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state.engine.store.list_tokens() {
        Ok(tokens) => Json(json!({ "tokens": tokens })).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct PreauthRuleSpec {
    command_prefix: Vec<String>,
    #[serde(default)]
    workspaces: Vec<String>,
    #[serde(default)]
    require_wrapper: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct CreateTokenBody {
    agent_platform: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    preauthorizations: Vec<PreauthRuleSpec>,
}

async fn create_token(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(body): Json<CreateTokenBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let human = match require_human_principal(&headers, &state) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let platform = sanitize_agent_hint(&body.agent_platform);
    let session_id = body
        .session_id
        .as_deref()
        .map(sanitize_agent_hint)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| new_id("key"));
    let principal = Principal::agent(platform, Some(session_id));
    let raw_token = new_secret_token("dscr_tok");
    let record = match state.engine.store.store_token_with_meta(
        &raw_token,
        &principal,
        body.label.filter(|s| !s.trim().is_empty()),
        "ui",
    ) {
        Ok(r) => r,
        Err(e) => return map_err(e),
    };

    let mut created_rules = Vec::new();
    for pre in body.preauthorizations {
        let prefix: Vec<String> = pre
            .command_prefix
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if prefix.is_empty() {
            continue;
        }
        let rule = PolicyRule {
            id: new_id("preauth"),
            effect: PolicyEffect::Allow,
            principals: vec![principal.id.clone()],
            workspaces: pre.workspaces,
            command_prefix: vec![prefix],
            command_regex: None,
            interactive: None,
            require_wrapper: pre
                .require_wrapper
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            require_wrapper_args: vec![],
            reason: pre.reason.filter(|s| !s.trim().is_empty()).or_else(|| {
                Some(format!(
                    "Preauthorized for {} by {}",
                    principal.id, human.id
                ))
            }),
        };
        if state.engine.policy.add_rule(rule.clone(), true).is_ok() {
            created_rules.push(rule);
        }
    }

    (
        StatusCode::CREATED,
        Json(json!({
            "token": raw_token,
            "record": record,
            "principal": principal,
            "rules_created": created_rules,
        })),
    )
        .into_response()
}

async fn revoke_token(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state.engine.store.revoke_token(&id) {
        Ok(true) => Json(json!({ "ok": true, "revoked": id })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("active token '{id}' not found") })),
        )
            .into_response(),
        Err(e) => map_err(e),
    }
}

async fn export_bundle(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<WorkspaceQuery>,
) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state
        .engine
        .store
        .export_audit_bundle(q.workspace.as_deref())
    {
        Ok(b) => Json(b).into_response(),
        Err(e) => map_err(e),
    }
}

// --- Built-in `genai` Chat Endpoints (Root / Human Only) ---

async fn chat_providers(headers: HeaderMap, State(state): State<AppState>) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    let providers = discover_providers();
    let any_configured = providers.iter().any(|p| p.configured);
    Json(json!({
        "available": any_configured,
        "providers": providers,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ChatModelsQuery {
    provider: String,
    #[serde(default)]
    refresh: bool,
}

async fn chat_models(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<ChatModelsQuery>,
) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match list_provider_models(&q.provider, q.refresh).await {
        Ok(models) => Json(json!({
            "provider": q.provider,
            "models": models,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({
                "provider": q.provider,
                "models": [],
                "error": e.to_string(),
            })),
        )
            .into_response(),
    }
}

async fn list_chat_sessions(
    headers: HeaderMap,
    State(state): State<AppState>,
    Query(q): Query<WorkspaceQuery>,
) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state
        .engine
        .store
        .list_chat_sessions(q.workspace.as_deref())
    {
        Ok(sessions) => Json(json!({ "sessions": sessions })).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct CreateChatBody {
    workspace: Option<String>,
    title: Option<String>,
    provider: String,
    model: String,
}

async fn create_chat_session(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(body): Json<CreateChatBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    let ws = body.workspace.unwrap_or_else(|| {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .to_string_lossy()
            .into_owned()
    });
    match dscr_chat::create_session(&state.engine, ws, body.title, body.provider, body.model) {
        Ok(s) => (StatusCode::CREATED, Json(s)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn get_chat_session(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match (
        state.engine.store.get_chat_session(&id),
        state.engine.store.list_chat_messages(&id),
    ) {
        (Ok(session), Ok(messages)) => {
            Json(json!({ "session": session, "messages": messages })).into_response()
        }
        (Err(e), _) | (_, Err(e)) => map_err(e),
    }
}

async fn delete_chat_session(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    match state.engine.store.delete_chat_session(&id) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => map_err(e),
    }
}

#[derive(Deserialize)]
struct PostChatMessageBody {
    text: String,
    #[serde(default = "default_max_tool_turns")]
    max_tool_turns: usize,
}
fn default_max_tool_turns() -> usize {
    12
}

async fn post_chat_message(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    Json(body): Json<PostChatMessageBody>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<SseEvent, Infallible>>();
    let cancel = CancellationToken::new();
    state
        .chat_cancels
        .lock()
        .unwrap()
        .insert(session_id.clone(), cancel.clone());
    let cancels = state.chat_cancels.clone();
    let engine = state.engine.clone();
    let sid = session_id.clone();

    tokio::spawn(async move {
        let tx_ev = tx.clone();
        let res = run_chat_turn(
            &engine,
            &sid,
            &body.text,
            body.max_tool_turns,
            cancel,
            move |ev| {
                if let Ok(data) = serde_json::to_string(&ev) {
                    let _ = tx_ev.send(Ok(SseEvent::default().event("chat").data(data)));
                }
            },
        )
        .await;
        if let Err(e) = res {
            let err_text = e.to_string();
            let err_rec = dscr_core::ChatMessageRecord {
                id: new_id("msg"),
                session_id: sid.clone(),
                seq: 0,
                role: "error".into(),
                content: json!({ "text": err_text }),
                tool_calls: None,
                tool_call_id: None,
                linked_op_id: None,
                created_at_ms: dscr_core::now_ms(),
            };
            let _ = engine.store.append_chat_message(&err_rec);
            let err_json = json!({ "type": "error", "message": err_text }).to_string();
            let _ = tx.send(Ok(SseEvent::default().event("chat").data(err_json)));
            let done_json = json!({ "type": "done" }).to_string();
            let _ = tx.send(Ok(SseEvent::default().event("chat").data(done_json)));
        }
        cancels.lock().unwrap().remove(&sid);
    });

    Sse::new(UnboundedReceiverStream::new(rx))
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn cancel_chat_turn(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    if let Err(r) = require_human_principal(&headers, &state) {
        return r;
    }
    if let Some(tok) = state.chat_cancels.lock().unwrap().remove(&id) {
        tok.cancel();
    }
    Json(json!({ "ok": true })).into_response()
}

// --- MCP Streamable HTTP ---

async fn mcp_http_post(
    headers: HeaderMap,
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Response {
    if let Err(r) = check_loopback_host(&headers) {
        return r;
    }
    let (principal, assigned_key) = match resolve_or_assign_mcp_principal(&headers, &state, &body) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let mut resp = match handle_jsonrpc(&state.engine, &principal, body).await {
        Some(mut rpc_resp) => {
            if let Some(ref key) = assigned_key {
                if let Some(result_obj) = rpc_resp.get_mut("result").and_then(Value::as_object_mut)
                {
                    result_obj.insert(
                        "_meta".into(),
                        json!({
                            "dscr_agent_key": key,
                            "principal_id": principal.id,
                        }),
                    );
                }
            }
            Json(rpc_resp).into_response()
        }
        None => StatusCode::ACCEPTED.into_response(),
    };
    if let Some(ref key) = assigned_key {
        if let Ok(val) = header::HeaderValue::from_str(key) {
            resp.headers_mut().insert(
                header::HeaderName::from_static(MCP_SESSION_HEADER),
                val.clone(),
            );
            resp.headers_mut()
                .insert(header::HeaderName::from_static(AGENT_KEY_HEADER), val);
        }
        if let Ok(pid) = header::HeaderValue::from_str(&principal.id) {
            resp.headers_mut()
                .insert(header::HeaderName::from_static(PRINCIPAL_ID_HEADER), pid);
        }
    }
    resp
}

// --- Embedded Web UI & One-Time Password Auto-Login ---

fn extract_query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn strip_otp_redirect_target(uri: &axum::http::Uri) -> String {
    let path = uri.path();
    let remaining: Vec<&str> = uri
        .query()
        .unwrap_or("")
        .split('&')
        .filter(|pair| !pair.is_empty() && !pair.starts_with("otp="))
        .collect();
    if remaining.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", remaining.join("&"))
    }
}

fn maybe_exchange_otp(
    headers: &HeaderMap,
    state: &AppState,
    uri: &axum::http::Uri,
) -> Option<Response> {
    let otp = uri.query().and_then(|q| extract_query_param(q, "otp"))?;
    if let Err(r) = check_loopback_host(headers) {
        return Some(r);
    }
    let target = strip_otp_redirect_target(uri);
    if consume_otp(state, otp) {
        let cookie = issue_human_session_cookie(state);
        let mut resp = (StatusCode::SEE_OTHER, [(header::LOCATION, target)]).into_response();
        if let Ok(val) = header::HeaderValue::from_str(&cookie) {
            resp.headers_mut().append(header::SET_COOKIE, val);
        }
        return Some(resp);
    }
    let err_loc = if target.contains('?') {
        format!("{target}&auth_error=invalid_otp")
    } else {
        format!("{target}?auth_error=invalid_otp")
    };
    Some((StatusCode::SEE_OTHER, [(header::LOCATION, err_loc)]).into_response())
}

fn render_embedded_ui_path(req_path: &str) -> Response {
    if !EMBEDDED_UI_AVAILABLE {
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            "<!doctype html><html><body style='font-family:sans-serif;padding:2rem;background:#0f172a;color:#e2e8f0'>\
             <h1>Deep Screen Daemon Running</h1>\
             <p>Web UI bundle not embedded yet. Run <code>npm run build:server && cargo build</code>.</p>\
             <p>API health: <a style='color:#38bdf8' href='/api/v1/health'>/api/v1/health</a></p>\
             </body></html>",
        )
            .into_response();
    }
    let candidate = if req_path.is_empty() || req_path == "/" {
        "/index.html"
    } else {
        req_path
    };
    if let Some((mime, bytes)) = lookup_embedded_asset(candidate) {
        return (StatusCode::OK, [(header::CONTENT_TYPE, mime)], bytes).into_response();
    }
    // SPA fallback to index.html
    if let Some((mime, bytes)) = lookup_embedded_asset("/index.html") {
        return (StatusCode::OK, [(header::CONTENT_TYPE, mime)], bytes).into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

fn render_plugin_asset(state: &AppState, plugin_id: &str, rel_path: &str) -> Response {
    match state.plugins.resolve_asset(plugin_id, rel_path) {
        Some((mime, bytes, is_html)) => {
            let mut resp = (StatusCode::OK, [(header::CONTENT_TYPE, mime)], bytes).into_response();
            if is_html {
                resp.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static("no-store"),
                );
                resp.headers_mut().insert(
                    header::CONTENT_SECURITY_POLICY,
                    header::HeaderValue::from_static(PLUGIN_HTML_CSP),
                );
            }
            resp
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn redirect_dscr_slash(uri: axum::http::Uri) -> Response {
    let target = match uri.query() {
        Some(q) if !q.is_empty() => format!("/_dscr/?{q}"),
        _ => "/_dscr/".to_string(),
    };
    (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, target)]).into_response()
}

async fn serve_embedded_ui_prefixed_root(
    headers: HeaderMap,
    State(state): State<AppState>,
    uri: axum::http::Uri,
) -> Response {
    if let Some(resp) = maybe_exchange_otp(&headers, &state, &uri) {
        return resp;
    }
    render_embedded_ui_path("/")
}

async fn serve_embedded_ui_prefixed(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(path): Path<String>,
    uri: axum::http::Uri,
) -> Response {
    if let Some(resp) = maybe_exchange_otp(&headers, &state, &uri) {
        return resp;
    }
    let normalized = format!("/{}", path.trim_start_matches('/'));
    render_embedded_ui_path(&normalized)
}

async fn redirect_plugin_slash(Path(id): Path<String>, uri: axum::http::Uri) -> Response {
    let target = match uri.query() {
        Some(q) if !q.is_empty() => format!("/plugins/{id}/?{q}"),
        _ => format!("/plugins/{id}/"),
    };
    (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, target)]).into_response()
}

async fn serve_plugin_ui_root(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: axum::http::Uri,
) -> Response {
    if let Some(resp) = maybe_exchange_otp(&headers, &state, &uri) {
        return resp;
    }
    render_plugin_asset(&state, &id, "")
}

async fn serve_plugin_ui(
    headers: HeaderMap,
    State(state): State<AppState>,
    Path((id, path)): Path<(String, String)>,
    uri: axum::http::Uri,
) -> Response {
    if let Some(resp) = maybe_exchange_otp(&headers, &state, &uri) {
        return resp;
    }
    render_plugin_asset(&state, &id, &path)
}

async fn serve_root_ui(
    headers: HeaderMap,
    State(state): State<AppState>,
    uri: axum::http::Uri,
) -> Response {
    if let Some(resp) = maybe_exchange_otp(&headers, &state, &uri) {
        return resp;
    }
    if let Some(ref def_id) = state.default_ui {
        let rel = uri.path().trim_start_matches('/');
        if state.plugins.resolve_asset(def_id, rel).is_some() {
            return render_plugin_asset(&state, def_id, rel);
        }
        // Fallback for exact embedded UI static assets (e.g. /assets/* or /logo.svg)
        if let Some((mime, bytes)) = lookup_embedded_asset(uri.path()) {
            return (StatusCode::OK, [(header::CONTENT_TYPE, mime)], bytes).into_response();
        }
        return StatusCode::NOT_FOUND.into_response();
    }
    render_embedded_ui_path(uri.path())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dscr_policy::PolicyEngine;
    use dscr_store::Store;
    use tokio::net::TcpListener;

    async fn spawn_test_server() -> (String, String, String, Arc<Engine>) {
        let dir = std::env::temp_dir().join(format!("dscr-shield-test-{}", ulid::Ulid::new()));
        let store = Arc::new(Store::open(&dir).expect("open store"));
        let policy = Arc::new(PolicyEngine::load_or_default(None).expect("default policy"));
        let engine = Engine::new(store, policy);
        let human_token = generate_human_session_token();
        let startup_otp = generate_login_otp();
        let mut pending_otps = HashSet::new();
        pending_otps.insert(startup_otp.clone());
        let state = AppState {
            engine: engine.clone(),
            started_at_ms: dscr_core::now_ms(),
            chat_cancels: Arc::new(Mutex::new(HashMap::new())),
            human_session_token: human_token.clone(),
            pending_otps: Arc::new(Mutex::new(pending_otps)),
            human_session_cookies: Arc::new(Mutex::new(HashSet::new())),
            allow_unauthenticated_human: false,
            plugins: Arc::new(PluginRegistry::default()),
            default_ui: None,
        };
        let app = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), human_token, startup_otp, engine)
    }

    #[tokio::test]
    async fn otp_auto_login_exchanges_cookie_once_and_rejects_unauthenticated_api() {
        let (base, _human_token, startup_otp, _engine) = spawn_test_server().await;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();

        // 1. Bare GET / (even with browser headers) must NEVER set a human session cookie
        let bare_get = client
            .get(format!("{base}/"))
            .header(header::ACCEPT, "text/html,application/xhtml+xml")
            .header("sec-fetch-mode", "navigate")
            .header(header::USER_AGENT, "Mozilla/5.0")
            .send()
            .await
            .expect("bare get");
        assert!(bare_get.headers().get(header::SET_COOKIE).is_none());

        // 2. Unauthenticated API calls must fail closed with 401
        let unauth_ops = client
            .get(format!("{base}/api/v1/operations"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_ops.status(), reqwest::StatusCode::UNAUTHORIZED);

        let spoofed_agent = client
            .get(format!("{base}/api/v1/operations"))
            .header("x-dscr-agent", "claude-code")
            .send()
            .await
            .unwrap();
        assert_eq!(spoofed_agent.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 3. Health reports authenticated=false before OTP login
        let health_before: Value = client
            .get(format!("{base}/api/v1/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health_before["authenticated"], false);

        // 4. GET /?otp=<startup_otp> exchanges the OTP for a fresh HttpOnly SameSite=Strict cookie & redirects to /
        let otp_resp = client
            .get(format!("{base}/?otp={startup_otp}"))
            .send()
            .await
            .expect("otp login");
        assert_eq!(otp_resp.status(), reqwest::StatusCode::SEE_OTHER);
        assert_eq!(otp_resp.headers().get(header::LOCATION).unwrap(), "/");
        let set_cookie = otp_resp
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .expect("human session cookie")
            .to_string();
        assert!(set_cookie.starts_with(&format!("{HUMAN_SESSION_COOKIE}=dscr_sess_")));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

        // 5. Reusing the exact same OTP must fail (no cookie set, redirects with error)
        let replay_resp = client
            .get(format!("{base}/?otp={startup_otp}"))
            .send()
            .await
            .expect("otp replay");
        assert_eq!(replay_resp.status(), reqwest::StatusCode::SEE_OTHER);
        assert!(replay_resp.headers().get(header::SET_COOKIE).is_none());
        assert_eq!(
            replay_resp.headers().get(header::LOCATION).unwrap(),
            "/?auth_error=invalid_otp"
        );

        // 6. The exchanged cookie authenticates as root human
        let health_after: Value = client
            .get(format!("{base}/api/v1/health"))
            .header(header::COOKIE, &cookie_pair)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health_after["authenticated"], true);
        assert_eq!(health_after["is_human"], true);
    }

    #[tokio::test]
    async fn mcp_auto_assigns_key_and_enforces_strict_principal_isolation() {
        let (base, human_token, _startup_otp, _engine) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Agent A connects to POST /mcp without a key -> server auto-assigns a unique key
        let init_a = client
            .post(format!("{base}/mcp"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "clientInfo": { "name": "agent-alpha" } }
            }))
            .send()
            .await
            .expect("init a");
        assert_eq!(init_a.status(), reqwest::StatusCode::OK);
        let key_a = init_a
            .headers()
            .get(MCP_SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .expect("auto-assigned Mcp-Session-Id")
            .to_string();
        assert!(key_a.starts_with("dscr_tok_"));
        let init_a_body: Value = init_a.json().await.unwrap();
        let principal_a = init_a_body["result"]["_meta"]["principal_id"]
            .as_str()
            .expect("principal_a")
            .to_string();
        assert!(principal_a.starts_with("agent:agent-alpha:auto_"));

        // 2. Agent A submits a command using its auto-assigned key -> awaiting_approval
        let sub_a = client
            .post(format!("{base}/mcp"))
            .header(MCP_SESSION_HEADER, &key_a)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "submit_operation",
                    "arguments": {
                        "workspace": "/tmp",
                        "command": ["echo", "secret-from-alpha"],
                        "intent_summary": "Alpha command"
                    }
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(sub_a.status(), reqwest::StatusCode::OK);
        let sub_a_json: Value = sub_a.json().await.unwrap();
        let parsed_a: Value =
            serde_json::from_str(sub_a_json["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(parsed_a["operation"]["created_by"], principal_a);
        assert_eq!(parsed_a["operation"]["state"], "awaiting_approval");
        let op_a = parsed_a["operation"]["id"].as_str().unwrap().to_string();
        let graph_a = parsed_a["operation"]["graph_id"]
            .as_str()
            .unwrap()
            .to_string();
        let apr_a = parsed_a["approval"]["id"].as_str().unwrap().to_string();

        // 3. Agent A CANNOT self-approve its own command (403)
        let self_approve = client
            .post(format!("{base}/api/v1/approvals/{apr_a}/decide"))
            .header(header::AUTHORIZATION, format!("Bearer {key_a}"))
            .json(&json!({ "approve": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(self_approve.status(), reqwest::StatusCode::FORBIDDEN);

        // 4. Root human approves Agent A's command -> runs and produces stdout
        let ok_approve = client
            .post(format!("{base}/api/v1/approvals/{apr_a}/decide"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .json(&json!({ "approve": true, "note": "verified human" }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_approve.status(), reqwest::StatusCode::OK);

        // Wait for Agent A's command to settle via Agent A's own wait_for_operation
        let wait_a: Value = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {key_a}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "wait_for_operation",
                    "arguments": { "op_id": op_a, "timeout_ms": 5000 }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let wait_a_parsed: Value =
            serde_json::from_str(wait_a["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(wait_a_parsed["operation"]["state"], "succeeded");
        let exec_a = wait_a_parsed["latest_execution"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(wait_a_parsed["stdout"]
            .as_str()
            .unwrap()
            .contains("secret-from-alpha"));

        // 5. Agent B connects without a key -> gets its OWN distinct auto-assigned key
        let init_b = client
            .post(format!("{base}/mcp"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "clientInfo": { "name": "agent-beta" } }
            }))
            .send()
            .await
            .unwrap();
        let key_b = init_b
            .headers()
            .get(MCP_SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string();
        assert_ne!(key_a, key_b);

        // 6. Agent B MUST NOT be able to access Agent A's operation, logs, graph, or events!
        let op_get_b = client
            .get(format!("{base}/api/v1/operations/{op_a}"))
            .header(header::AUTHORIZATION, format!("Bearer {key_b}"))
            .send()
            .await
            .unwrap();
        assert_eq!(op_get_b.status(), reqwest::StatusCode::FORBIDDEN);

        let logs_get_b = client
            .get(format!("{base}/api/v1/executions/{exec_a}/logs"))
            .header(header::AUTHORIZATION, format!("Bearer {key_b}"))
            .send()
            .await
            .unwrap();
        assert_eq!(logs_get_b.status(), reqwest::StatusCode::FORBIDDEN);

        let mcp_logs_b: Value = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {key_b}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "get_execution_logs", "arguments": { "exec_id": exec_a } }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(mcp_logs_b["result"]["isError"], true);

        let mcp_graph_b: Value = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {key_b}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": { "name": "get_graph", "arguments": { "graph_id": graph_a } }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(mcp_graph_b["result"]["isError"], true);

        let mcp_env_b: Value = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {key_b}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": { "name": "inspect_environment", "arguments": { "workspace": "/tmp" } }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let env_b_parsed: Value =
            serde_json::from_str(mcp_env_b["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(
            env_b_parsed["recent_completed"].as_array().unwrap().len(),
            0
        );

        // 7. Root human CAN read Agent A's operation & logs
        let root_logs = client
            .get(format!("{base}/api/v1/executions/{exec_a}/logs"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .send()
            .await
            .unwrap();
        assert_eq!(root_logs.status(), reqwest::StatusCode::OK);
    }

    #[tokio::test]
    async fn ui_coined_key_with_preauthorization_and_revocation() {
        let (base, human_token, _startup_otp, _engine) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Root user coins an agent key with a standing preauthorization for `echo` in `/tmp`
        let coin_resp = client
            .post(format!("{base}/api/v1/tokens"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .json(&json!({
                "agent_platform": "trusted-bot",
                "label": "CI Runner",
                "preauthorizations": [
                    { "command_prefix": ["echo"], "workspaces": ["/tmp"] }
                ]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(coin_resp.status(), reqwest::StatusCode::CREATED);
        let coin_json: Value = coin_resp.json().await.unwrap();
        let coined_key = coin_json["token"].as_str().unwrap().to_string();
        let token_id = coin_json["record"]["id"].as_str().unwrap().to_string();

        // 2. Agent uses coined key on /mcp to run `echo` -> preauthorized (runs immediately, no approval!)
        let sub = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {coined_key}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "submit_operation",
                    "arguments": {
                        "workspace": "/tmp",
                        "command": ["echo", "preauthorized-ok"],
                        "intent_summary": "Preauthorized test"
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let parsed: Value =
            serde_json::from_str(sub["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(parsed["decision"]["effect"], "allow");
        assert!(parsed["approval"].is_null());

        // 3. Root user revokes the key -> subsequent MCP calls return 401 Unauthorized
        let rev = client
            .delete(format!("{base}/api/v1/tokens/{token_id}"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .send()
            .await
            .unwrap();
        assert_eq!(rev.status(), reqwest::StatusCode::OK);

        let after_rev = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {coined_key}"))
            .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }))
            .send()
            .await
            .unwrap();
        assert_eq!(after_rev.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 4. Root user can list, update (PUT), and delete standing preauthorization policies
        let list_rules: Value = client
            .get(format!("{base}/api/v1/policy/rules"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let preauth_id = list_rules["rules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"].as_str().unwrap_or("").starts_with("preauth_"))
            .expect("preauth rule")["id"]
            .as_str()
            .unwrap()
            .to_string();

        let put_resp = client
            .put(format!("{base}/api/v1/policy/rules/{preauth_id}"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .json(&json!({
                "effect": "allow",
                "principals": ["agent:trusted-bot:*"],
                "workspaces": ["/tmp"],
                "command_prefix": [["echo"], ["printf"]],
                "reason": "Edited standing preauthorization"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(put_resp.status(), reqwest::StatusCode::OK);
        let put_json: Value = put_resp.json().await.unwrap();
        assert_eq!(
            put_json["rule"]["command_prefix"].as_array().unwrap().len(),
            2
        );

        let del_resp = client
            .delete(format!("{base}/api/v1/policy/rules/{preauth_id}"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .send()
            .await
            .unwrap();
        assert_eq!(del_resp.status(), reqwest::StatusCode::OK);
    }

    #[tokio::test]
    async fn agent_preauthorization_requests_require_human_approval_before_applying() {
        let (base, human_token, _startup_otp, _engine) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Agent A initializes via MCP and gets an auto-assigned key
        let init_a = client
            .post(format!("{base}/mcp"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "clientInfo": { "name": "req-agent-a" } }
            }))
            .send()
            .await
            .unwrap();
        let key_a = init_a
            .headers()
            .get(MCP_SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string();

        // Agent B gets its own distinct key
        let init_b = client
            .post(format!("{base}/mcp"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "clientInfo": { "name": "req-agent-b" } }
            }))
            .send()
            .await
            .unwrap();
        let key_b = init_b
            .headers()
            .get(MCP_SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string();

        // 2. Agent A requests a preauthorization policy via MCP `request_preauthorization`
        let req_mcp: Value = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {key_a}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "request_preauthorization",
                    "arguments": {
                        "workspace": "/tmp",
                        "command_prefix": [["echo"]],
                        "reason": "Need echo for build verification"
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(req_mcp["result"]["isError"], false);
        let preq: Value =
            serde_json::from_str(req_mcp["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(preq["status"], "pending");
        assert!(preq["applied_rule_id"].is_null());
        let preq_id = preq["id"].as_str().unwrap().to_string();

        // 3. Before approval, `echo` STILL requires approval (policy is NOT active yet)
        let sub_before: Value = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {key_a}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "submit_operation",
                    "arguments": {
                        "workspace": "/tmp",
                        "command": ["echo", "before-approval"],
                        "intent_summary": "Should still ask"
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let sub_before_parsed: Value =
            serde_json::from_str(sub_before["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(sub_before_parsed["operation"]["state"], "awaiting_approval");

        // 4. Agent A CANNOT self-approve its policy request (403)
        let self_decide = client
            .post(format!("{base}/api/v1/policy/requests/{preq_id}/decide"))
            .header(header::AUTHORIZATION, format!("Bearer {key_a}"))
            .json(&json!({ "approve": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(self_decide.status(), reqwest::StatusCode::FORBIDDEN);

        // 5. Agent B CANNOT inspect Agent A's policy request (403)
        let b_inspect = client
            .get(format!("{base}/api/v1/policy/requests/{preq_id}"))
            .header(header::AUTHORIZATION, format!("Bearer {key_b}"))
            .send()
            .await
            .unwrap();
        assert_eq!(b_inspect.status(), reqwest::StatusCode::FORBIDDEN);

        // 6. Root human approves Agent A's preauthorization request -> rule is applied
        let approve_resp = client
            .post(format!("{base}/api/v1/policy/requests/{preq_id}/decide"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .json(&json!({ "approve": true, "note": "Looks safe" }))
            .send()
            .await
            .unwrap();
        assert_eq!(approve_resp.status(), reqwest::StatusCode::OK);
        let approved_json: Value = approve_resp.json().await.unwrap();
        assert_eq!(approved_json["status"], "approved");
        assert!(approved_json["applied_rule_id"].as_str().is_some());

        // 7. After approval, Agent A's `echo` is immediately allowed without prompting!
        let sub_after: Value = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {key_a}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "submit_operation",
                    "arguments": {
                        "workspace": "/tmp",
                        "command": ["echo", "after-approval"],
                        "intent_summary": "Should be preauthorized"
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let sub_after_parsed: Value =
            serde_json::from_str(sub_after["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(sub_after_parsed["decision"]["effect"], "allow");
        assert!(sub_after_parsed["approval"].is_null());

        // 8. Agent B STILL does not get Agent A's preauthorization!
        let sub_b: Value = client
            .post(format!("{base}/mcp"))
            .header(header::AUTHORIZATION, format!("Bearer {key_b}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "submit_operation",
                    "arguments": {
                        "workspace": "/tmp",
                        "command": ["echo", "agent-b-attempt"],
                        "intent_summary": "Should still ask for B"
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let sub_b_parsed: Value =
            serde_json::from_str(sub_b["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(sub_b_parsed["operation"]["state"], "awaiting_approval");

        // 9. HTTP API POST /api/v1/policy/requests works for scripts too, and denial does NOT apply a rule
        let http_req = client
            .post(format!("{base}/api/v1/policy/requests"))
            .header(header::AUTHORIZATION, format!("Bearer {key_b}"))
            .json(&json!({
                "workspace": "/tmp",
                "command_prefix": [["printf"]],
                "reason": "Script preauth test"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(http_req.status(), reqwest::StatusCode::CREATED);
        let http_preq: Value = http_req.json().await.unwrap();
        let preq_b_id = http_preq["id"].as_str().unwrap().to_string();

        let deny_resp = client
            .post(format!("{base}/api/v1/policy/requests/{preq_b_id}/decide"))
            .header(HUMAN_TOKEN_HEADER, &human_token)
            .json(&json!({ "approve": false, "note": "Not needed" }))
            .send()
            .await
            .unwrap();
        assert_eq!(deny_resp.status(), reqwest::StatusCode::OK);
        let denied_json: Value = deny_resp.json().await.unwrap();
        assert_eq!(denied_json["status"], "rejected");
        assert!(denied_json["applied_rule_id"].is_null());
    }

    #[tokio::test]
    async fn plugin_mount_otp_redirect_and_bulk_graph_execution() {
        let tmp = std::env::temp_dir().join(format!("dscr-plugin-test-{}", ulid::Ulid::new()));
        let plugin_dir = tmp.join("my-plugin");
        let reports_dir = tmp.join("reports");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::create_dir_all(&reports_dir).unwrap();
        std::fs::write(
            plugin_dir.join("dscr-plugin.json"),
            r#"{
                "schema_version": "dscr-plugin/1",
                "id": "cbuild",
                "name": "cbuild Control Plane",
                "version": "1.0.0",
                "entry": "index.html",
                "static_mounts": [{ "url_prefix": "reports", "rel_dir": "../reports" }]
            }"#,
        )
        .unwrap();
        std::fs::write(
            plugin_dir.join("index.html"),
            "<!doctype html><h1>cbuild plugin</h1>",
        )
        .unwrap();
        std::fs::write(reports_dir.join("site-map.html"), "<h1>site map</h1>").unwrap();
        std::fs::write(tmp.join("secret.txt"), "top-secret").unwrap();

        let reg = PluginRegistry::load(&[plugin_dir.to_string_lossy().into_owned()]).unwrap();
        let store_dir = tmp.join("store");
        let store = Arc::new(Store::open(&store_dir).unwrap());
        let policy = Arc::new(PolicyEngine::load_or_default(None).unwrap());
        let engine = Engine::new(store, policy);
        let human_token = generate_human_session_token();
        let startup_otp = generate_login_otp();
        let mut pending_otps = HashSet::new();
        pending_otps.insert(startup_otp.clone());
        let state = AppState {
            engine: engine.clone(),
            started_at_ms: dscr_core::now_ms(),
            chat_cancels: Arc::new(Mutex::new(HashMap::new())),
            human_session_token: human_token.clone(),
            pending_otps: Arc::new(Mutex::new(pending_otps)),
            human_session_cookies: Arc::new(Mutex::new(HashSet::new())),
            allow_unauthenticated_human: false,
            plugins: Arc::new(reg),
            default_ui: Some("cbuild".into()),
        };
        let app = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let base = format!("http://{addr}");

        let no_redirect = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();

        // 1. OTP exchange on /plugins/cbuild/ preserves the plugin path and sets root cookie
        let otp_resp = no_redirect
            .get(format!(
                "{base}/plugins/cbuild/?otp={startup_otp}&view=mission"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(otp_resp.status(), reqwest::StatusCode::SEE_OTHER);
        assert_eq!(
            otp_resp
                .headers()
                .get(header::LOCATION)
                .unwrap()
                .to_str()
                .unwrap(),
            "/plugins/cbuild/?view=mission"
        );
        let set_cookie = otp_resp
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

        // 2. Plugin HTML includes CSP header and serves mounted static reports
        let html_resp = no_redirect
            .get(format!("{base}/plugins/cbuild/"))
            .send()
            .await
            .unwrap();
        assert_eq!(html_resp.status(), reqwest::StatusCode::OK);
        assert!(html_resp
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .is_some());
        assert!(html_resp.text().await.unwrap().contains("cbuild plugin"));

        let rep_resp = no_redirect
            .get(format!("{base}/plugins/cbuild/reports/site-map.html"))
            .send()
            .await
            .unwrap();
        assert_eq!(rep_resp.status(), reqwest::StatusCode::OK);
        assert!(rep_resp.text().await.unwrap().contains("site map"));

        // 3. Path traversal is rejected
        let trav = no_redirect
            .get(format!("{base}/plugins/cbuild/..%2Fsecret.txt"))
            .send()
            .await
            .unwrap();
        assert_eq!(trav.status(), reqwest::StatusCode::NOT_FOUND);

        // 4. Built-in UI remains reachable at /_dscr/ even with default_ui=cbuild
        let dscr_resp = no_redirect
            .get(format!("{base}/_dscr/"))
            .send()
            .await
            .unwrap();
        assert_eq!(dscr_resp.status(), reqwest::StatusCode::OK);

        // 5. Authenticated plugin UI can list plugins and submit a bulk DAG with locks
        let plugins_resp: Value = no_redirect
            .get(format!("{base}/api/v1/plugins"))
            .header(header::COOKIE, &cookie_pair)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(plugins_resp["plugins"][0]["id"], "cbuild");

        let bulk_resp = no_redirect
            .post(format!("{base}/api/v1/graphs/submit"))
            .header(header::COOKIE, &cookie_pair)
            .header(PLUGIN_HEADER, "cbuild")
            .json(&json!({
                "graph_id": "cbuild_test_run_1",
                "workspace": "/tmp",
                "nodes": [
                    {
                        "client_id": "leaf:build",
                        "operation": {
                            "command": ["echo", "leaf-ok"],
                            "cwd": "/tmp",
                            "locks": ["pool:cpu", "mutex:repo:leaf"],
                            "intent": { "summary": "leaf build", "tags": ["cbuild"] }
                        }
                    },
                    {
                        "client_id": "hub:build",
                        "operation": {
                            "command": ["echo", "hub-ok"],
                            "cwd": "/tmp",
                            "locks": ["pool:cpu", "mutex:repo:hub"],
                            "intent": { "summary": "hub build", "tags": ["cbuild"] }
                        }
                    }
                ],
                "edges": [
                    { "from_client_id": "leaf:build", "to_client_id": "hub:build", "condition": "on_success" }
                ]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(bulk_resp.status(), reqwest::StatusCode::CREATED);
        let bulk_json: Value = bulk_resp.json().await.unwrap();
        assert_eq!(bulk_json["created_count"], 2);

        // Wait for both operations to succeed
        for _ in 0..60 {
            let g: Value = no_redirect
                .get(format!("{base}/api/v1/graphs/cbuild_test_run_1"))
                .header(header::COOKIE, &cookie_pair)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let ops = g["operations"].as_array().unwrap();
            if ops.iter().all(|o| o["state"] == "succeeded") {
                // Verify X-DSCR-Plugin attribution tag was recorded
                let tags = ops[0]["intent"]["tags"].as_array().unwrap();
                assert!(tags.iter().any(|t| t == "plugin:cbuild"));
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }

        let graphs_list: Value = no_redirect
            .get(format!("{base}/api/v1/graphs?tag=cbuild"))
            .header(header::COOKIE, &cookie_pair)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(graphs_list["graphs"][0]["graph_id"], "cbuild_test_run_1");
        assert_eq!(graphs_list["graphs"][0]["counts"]["succeeded"], 2);
    }

    #[tokio::test]
    async fn wrappers_crud_and_separate_trace_capture() {
        let (base, human_tok, _otp, _engine) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Default wrappers include strace, perf_trace, bpftrace, and jai modes
        let list_resp: Value = client
            .get(format!("{base}/api/v1/wrappers"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let default_ids: Vec<&str> = list_resp["wrappers"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w["id"].as_str())
            .collect();
        assert_eq!(
            default_ids,
            vec!["strace", "perf_trace", "bpftrace", "jai", "jai_strict", "jai_bare"]
        );

        // 2. Register a custom portable tracer wrapper that writes trace output separately to {trace_file}
        let add_resp = client
            .post(format!("{base}/api/v1/wrappers"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .json(&json!({
                "id": "mock_tracer",
                "name": "Mock Tracer",
                "description": "Portable test tracer writing to {trace_file}",
                "binary": "/bin/sh",
                "args": [
                    "-c",
                    "trace=\"$1\"; tag=\"$2\"; shift 2; printf 'TRACE[%s]: %s\\n' \"$tag\" \"$*\" > \"$trace\"; exec \"$@\"",
                    "mock_tracer",
                    "{trace_file}",
                    "{extra_args}",
                    "{command}"
                ],
                "default_extra_args": ["default-tag"],
                "mode": "wrap",
                "output_mode": "file",
                "enabled": true,
                "allow_extra_args": true,
                "supports_interactive": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(add_resp.status(), reqwest::StatusCode::CREATED);

        // 3. Submit an operation wrapped with mock_tracer
        let submit_resp = client
            .post(format!("{base}/api/v1/operations"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .json(&json!({
                "command": ["echo", "clean-stdout-only"],
                "cwd": "/tmp",
                "workspace": "/tmp",
                "wrapper": { "id": "mock_tracer", "args": ["syscall-test"] },
                "intent": { "summary": "Verify separate trace capture" }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(submit_resp.status(), reqwest::StatusCode::CREATED);
        let submit_json: Value = submit_resp.json().await.unwrap();
        let op_id = submit_json["operation"]["id"].as_str().unwrap().to_string();

        // 4. Wait for completion
        let mut exec_id = String::new();
        for _ in 0..60 {
            let op_resp: Value = client
                .get(format!("{base}/api/v1/operations/{op_id}"))
                .header(HUMAN_TOKEN_HEADER, &human_tok)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if op_resp["operation"]["state"] == "succeeded" {
                let ex = &op_resp["executions"][0];
                exec_id = ex["id"].as_str().unwrap().to_string();
                assert_eq!(ex["wrapper_id"], "mock_tracer");
                assert!(ex["trace_bytes"].as_u64().unwrap() > 0);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(!exec_id.is_empty(), "operation did not settle in time");

        // 5. Stdout is completely clean (unpolluted by trace output)
        let stdout_resp: Value = client
            .get(format!("{base}/api/v1/executions/{exec_id}/logs?stream=stdout"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let stdout_text = stdout_resp["text"].as_str().unwrap();
        assert!(stdout_text.contains("clean-stdout-only"));
        assert!(!stdout_text.contains("TRACE["));

        // 6. Trace endpoint & logs?stream=trace both return the captured trace
        let trace_resp: Value = client
            .get(format!("{base}/api/v1/executions/{exec_id}/trace"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(trace_resp["has_trace"], true);
        assert_eq!(trace_resp["wrapper_id"], "mock_tracer");
        assert!(trace_resp["total_bytes"].as_u64().unwrap() > 0);
        let trace_text = trace_resp["text"].as_str().unwrap();
        assert!(trace_text.contains("TRACE[syscall-test]: echo clean-stdout-only"));

        let logs_trace_resp: Value = client
            .get(format!("{base}/api/v1/executions/{exec_id}/logs?stream=trace"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(logs_trace_resp["text"], trace_resp["text"]);

        // 7. /api/v1/traces lists the execution
        let traces_list: Value = client
            .get(format!("{base}/api/v1/traces?wrapper_id=mock_tracer"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let traces = traces_list["traces"].as_array().unwrap();
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0]["exec_id"], exec_id);
        assert_eq!(traces[0]["wrapper_id"], "mock_tracer");
        assert!(traces[0]["trace_bytes"].as_u64().unwrap() > 0);

        // 8. Delete custom wrapper and reset defaults
        let del_resp = client
            .delete(format!("{base}/api/v1/wrappers/mock_tracer"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(del_resp.status(), reqwest::StatusCode::OK);

        let reset_resp: Value = client
            .post(format!("{base}/api/v1/wrappers/reset"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reset_resp["wrappers"].as_array().unwrap().len(), 6);
    }

    #[tokio::test]
    async fn proc_ps_top_lsof_and_pid_tracking_correlate_datasets() {
        let (base, human_tok, _otp, _engine) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Launch a supervised process that spawns a child process and holds a secret env var
        let submit_resp = client
            .post(format!("{base}/api/v1/operations"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .json(&json!({
                "command": ["/bin/sh", "-c", "sleep 10 & wait"],
                "cwd": "/tmp",
                "workspace": "/tmp",
                "env_overrides": { "DEMO_SECRET_KEY": "top-secret-value-123", "VISIBLE_TAG": "ok" },
                "intent": { "summary": "Long-lived process with child for PID correlation test" }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(submit_resp.status(), reqwest::StatusCode::CREATED);
        let submit_json: Value = submit_resp.json().await.unwrap();
        let op_id = submit_json["operation"]["id"].as_str().unwrap().to_string();

        // Wait until execution is running and has spawned its child
        let mut exec_id = String::new();
        let mut root_pid = 0u32;
        for _ in 0..40 {
            let op_resp: Value = client
                .get(format!("{base}/api/v1/operations/{op_id}"))
                .header(HUMAN_TOKEN_HEADER, &human_tok)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(ex) = op_resp["executions"].as_array().and_then(|a| a.first()) {
                if let Some(pid) = ex["pid"].as_u64() {
                    exec_id = ex["id"].as_str().unwrap().to_string();
                    root_pid = pid as u32;
                    let pids_resp: Value = client
                        .get(format!("{base}/api/v1/executions/{exec_id}/pids"))
                        .header(HUMAN_TOKEN_HEADER, &human_tok)
                        .send()
                        .await
                        .unwrap()
                        .json()
                        .await
                        .unwrap();
                    if pids_resp["pids"].as_array().is_some_and(|a| a.len() >= 2) {
                        break;
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(!exec_id.is_empty() && root_pid > 0);

        // 2. Verify /executions/{id}/pids tracks root + child PIDs
        let pids_resp: Value = client
            .get(format!("{base}/api/v1/executions/{exec_id}/pids"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let pids = pids_resp["pids"].as_array().unwrap();
        assert!(pids.iter().any(|p| p["pid"] == root_pid && p["role"] == "root" && p["alive"] == true));
        assert!(pids.iter().any(|p| p["role"] == "child" && p["alive"] == true));

        // 3. Verify /api/v1/proc/{pid}?include_env=true returns /proc data with redacted secret & attribution
        let proc_resp: Value = client
            .get(format!("{base}/api/v1/proc/{root_pid}?include_env=true"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(proc_resp["pid"], root_pid);
        assert_eq!(proc_resp["attribution"]["managed"], true);
        assert_eq!(proc_resp["attribution"]["exec_id"], exec_id);
        assert_eq!(proc_resp["attribution"]["op_id"], op_id);
        assert!(proc_resp["environ"]["DEMO_SECRET_KEY"]
            .as_str()
            .unwrap()
            .starts_with("[REDACTED:sha256:"));
        assert_eq!(proc_resp["environ"]["VISIBLE_TAG"], "ok");

        // 4. Verify /api/v1/ps correlates both root and child PIDs to exec_id
        let ps_resp: Value = client
            .get(format!("{base}/api/v1/ps?exec_id={exec_id}&supervised_only=true"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let ps_procs = ps_resp["processes"].as_array().unwrap();
        assert!(ps_procs.len() >= 2);
        assert!(ps_procs.iter().all(|p| p["attribution"]["exec_id"] == exec_id));

        // 5. Verify /api/v1/top returns host summary + correlated supervised processes
        let top_resp: Value = client
            .get(format!("{base}/api/v1/top?exec_id={exec_id}&sample_ms=50&sort_by=cpu"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(top_resp["system"]["cpu_count"].as_u64().unwrap() >= 1);
        assert!(top_resp["system"]["total_memory_bytes"].as_u64().unwrap() > 0);
        assert!(!top_resp["processes"].as_array().unwrap().is_empty());

        // 6. Verify /api/v1/lsof and /api/v1/executions/{id}/lsof return open fds with attribution
        let lsof_resp: Value = client
            .get(format!("{base}/api/v1/executions/{exec_id}/lsof"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let lsof_entries = lsof_resp["entries"].as_array().unwrap();
        assert!(!lsof_entries.is_empty());
        assert!(lsof_entries.iter().all(|e| e["attribution"]["exec_id"] == exec_id));

        // 7. Cancel operation and confirm tracked PIDs are marked dead
        let cancel_resp = client
            .delete(format!("{base}/api/v1/operations/{op_id}"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(cancel_resp.status(), reqwest::StatusCode::OK);

        for _ in 0..40 {
            let pids_after: Value = client
                .get(format!("{base}/api/v1/executions/{exec_id}/pids"))
                .header(HUMAN_TOKEN_HEADER, &human_tok)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if pids_after["pids"]
                .as_array()
                .is_some_and(|a| a.iter().all(|p| p["alive"] == false))
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("expected tracked PIDs to be marked dead after cancellation");
    }

    #[tokio::test]
    async fn agent_principal_proc_ps_top_lsof_isolation_and_unmanaged_visibility() {
        let (base, human_tok, _otp, engine) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // Mint tokens for two distinct agent principals
        let agent_a = Principal::agent("agent-a", Some("sess_a".into()));
        let tok_a = new_secret_token("dscr_tok");
        engine.store.store_token(&tok_a, &agent_a).unwrap();

        let agent_b = Principal::agent("agent-b", Some("sess_b".into()));
        let tok_b = new_secret_token("dscr_tok");
        engine.store.store_token(&tok_b, &agent_b).unwrap();

        // Preauthorize `sleep` for agent-a so it runs immediately
        engine
            .policy
            .add_rule(
                PolicyRule {
                    id: "allow-agent-a-sleep".into(),
                    effect: PolicyEffect::Allow,
                    principals: vec![agent_a.id.clone()],
                    workspaces: vec!["/tmp".into()],
                    command_prefix: vec![vec!["sleep".into()]],
                    command_regex: None,
                    interactive: None,
                    require_wrapper: None,
                    require_wrapper_args: vec![],
                    reason: Some("test rule".into()),
                },
                false,
            )
            .unwrap();

        // 1. Human launches a managed execution
        let h_sub: Value = client
            .post(format!("{base}/api/v1/operations"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .json(&json!({
                "command": ["sleep", "10"],
                "cwd": "/tmp",
                "workspace": "/tmp",
                "intent": { "summary": "Human managed sleep" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let h_op_id = h_sub["operation"]["id"].as_str().unwrap().to_string();

        // 2. Agent A launches its own managed execution with a secret env var
        let a_sub: Value = client
            .post(format!("{base}/api/v1/operations"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_a}"))
            .json(&json!({
                "command": ["sleep", "10"],
                "cwd": "/tmp",
                "workspace": "/tmp",
                "env_overrides": { "AGENT_SECRET_TOKEN": "secret-val-xyz", "TAG": "a" },
                "intent": { "summary": "Agent A managed sleep" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let a_op_id = a_sub["operation"]["id"].as_str().unwrap().to_string();

        // Wait until both PIDs are assigned
        let mut h_pid = 0u32;
        let mut a_pid = 0u32;
        for _ in 0..40 {
            if h_pid == 0 {
                let r: Value = client
                    .get(format!("{base}/api/v1/operations/{h_op_id}"))
                    .header(HUMAN_TOKEN_HEADER, &human_tok)
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(p) = r["executions"][0]["pid"].as_u64() {
                    h_pid = p as u32;
                }
            }
            if a_pid == 0 {
                let r: Value = client
                    .get(format!("{base}/api/v1/operations/{a_op_id}"))
                    .header(header::AUTHORIZATION, format!("Bearer {tok_a}"))
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(p) = r["executions"][0]["pid"].as_u64() {
                    a_pid = p as u32;
                }
            }
            if h_pid > 0 && a_pid > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(h_pid > 0 && a_pid > 0);

        let self_pid = std::process::id();

        // 3. Agent B (owning NO executions) gets non-empty unmanaged host results in ps/top/lsof/proc
        let b_ps: Value = client
            .get(format!("{base}/api/v1/ps?limit=500"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_b}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let b_ps_procs = b_ps["processes"].as_array().unwrap();
        assert!(!b_ps_procs.is_empty());
        // Other principals' managed PIDs MUST NOT appear in Agent B's ps
        assert!(!b_ps_procs.iter().any(|p| p["pid"] == h_pid || p["pid"] == a_pid));

        let b_top: Value = client
            .get(format!("{base}/api/v1/top?limit=10&sample_ms=0"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_b}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(b_top["system"]["process_count"].as_u64().unwrap() > 0);
        assert!(!b_top["processes"].as_array().unwrap().is_empty());

        let b_lsof: Value = client
            .get(format!("{base}/api/v1/lsof?pid={self_pid}&limit=10"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_b}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(b_lsof["total"].as_u64().unwrap() > 0);

        // Agent B can inspect unmanaged PID without environ
        let b_proc_ok = client
            .get(format!("{base}/api/v1/proc/{self_pid}"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_b}"))
            .send()
            .await
            .unwrap();
        assert_eq!(b_proc_ok.status(), reqwest::StatusCode::OK);

        // Agent B CANNOT read environ of unmanaged PID
        let b_proc_env_denied = client
            .get(format!("{base}/api/v1/proc/{self_pid}?include_env=true"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_b}"))
            .send()
            .await
            .unwrap();
        assert_eq!(b_proc_env_denied.status(), reqwest::StatusCode::FORBIDDEN);

        // Agent B CANNOT inspect Human's or Agent A's managed PIDs
        for protected_pid in [h_pid, a_pid] {
            let denied_proc = client
                .get(format!("{base}/api/v1/proc/{protected_pid}"))
                .header(header::AUTHORIZATION, format!("Bearer {tok_b}"))
                .send()
                .await
                .unwrap();
            assert_eq!(denied_proc.status(), reqwest::StatusCode::FORBIDDEN);

            let denied_lsof = client
                .get(format!("{base}/api/v1/lsof?pid={protected_pid}"))
                .header(header::AUTHORIZATION, format!("Bearer {tok_b}"))
                .send()
                .await
                .unwrap();
            assert_eq!(denied_lsof.status(), reqwest::StatusCode::FORBIDDEN);
        }

        // 4. Agent A CAN inspect its OWN managed PID with include_env=true (redacted)
        let a_own_proc = client
            .get(format!("{base}/api/v1/proc/{a_pid}?include_env=true"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_a}"))
            .send()
            .await
            .unwrap();
        assert_eq!(a_own_proc.status(), reqwest::StatusCode::OK);
        let a_own_json: Value = a_own_proc.json().await.unwrap();
        assert_eq!(a_own_json["attribution"]["managed"], true);
        assert!(a_own_json["environ"]["AGENT_SECRET_TOKEN"]
            .as_str()
            .unwrap()
            .starts_with("[REDACTED:sha256:"));
        assert_eq!(a_own_json["environ"]["TAG"], "a");

        // Cleanup
        let _ = client
            .delete(format!("{base}/api/v1/operations/{h_op_id}"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await;
        let _ = client
            .delete(format!("{base}/api/v1/operations/{a_op_id}"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .send()
            .await;
    }

    #[tokio::test]
    async fn preauth_rule_enforces_required_wrapper_and_composes_with_tracer() {
        let (base, human_tok, _otp, engine) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Register a mock tracer wrapper (file output) and a mock sandbox wrapper (none output)
        let add_tracer = client
            .post(format!("{base}/api/v1/wrappers"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .json(&json!({
                "id": "mock_tracer",
                "name": "Mock Tracer",
                "binary": "/bin/sh",
                "args": [
                    "-c",
                    "trace=\"$1\"; shift; printf 'TRACED: %s\\n' \"$*\" > \"$trace\"; exec \"$@\"",
                    "mock_tracer",
                    "{trace_file}",
                    "{command}"
                ],
                "mode": "wrap",
                "output_mode": "file",
                "enabled": true,
                "allow_extra_args": true,
                "supports_interactive": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(add_tracer.status(), reqwest::StatusCode::CREATED);

        let add_sandbox = client
            .post(format!("{base}/api/v1/wrappers"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .json(&json!({
                "id": "mock_sandbox",
                "name": "Mock Sandbox",
                "binary": "/bin/sh",
                "args": [
                    "-c",
                    "export SANDBOXED_BY=mock_sandbox; exec \"$@\"",
                    "mock_sandbox",
                    "{command}"
                ],
                "mode": "wrap",
                "output_mode": "none",
                "enabled": true,
                "allow_extra_args": true,
                "supports_interactive": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(add_sandbox.status(), reqwest::StatusCode::CREATED);

        // 2. Mint an agent token with a preauthorization rule requiring `mock_sandbox`
        let tok_resp: Value = client
            .post(format!("{base}/api/v1/tokens"))
            .header(HUMAN_TOKEN_HEADER, &human_tok)
            .json(&json!({
                "agent_platform": "sandboxed-agent",
                "label": "Sandboxed Agent",
                "preauthorizations": [
                    {
                        "command_prefix": ["/bin/sh", "-c"],
                        "workspaces": ["/tmp"],
                        "require_wrapper": "mock_sandbox",
                        "reason": "Require sandbox wrapper automatically"
                    }
                ]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let agent_tok = tok_resp["token"].as_str().unwrap().to_string();
        assert_eq!(tok_resp["rules_created"][0]["require_wrapper"], "mock_sandbox");

        // Also remove the default `ask-shell-invocations` rule so our Allow rule wins cleanly
        let _ = engine.policy.remove_rule("ask-shell-invocations", false);

        // 3. Agent submits command requesting ONLY `mock_tracer` (not `mock_sandbox`)
        let sub_resp = client
            .post(format!("{base}/api/v1/operations"))
            .header(header::AUTHORIZATION, format!("Bearer {agent_tok}"))
            .json(&json!({
                "command": ["/bin/sh", "-c", "printf 'ENV=%s\\n' \"$SANDBOXED_BY\""],
                "cwd": "/tmp",
                "workspace": "/tmp",
                "wrappers": [{ "id": "mock_tracer" }],
                "intent": { "summary": "Test composable tracer + auto-enforced sandbox" }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(sub_resp.status(), reqwest::StatusCode::CREATED);
        let sub_json: Value = sub_resp.json().await.unwrap();
        let op_id = sub_json["operation"]["id"].as_str().unwrap().to_string();

        // Both wrappers must be present on the operation spec!
        let op_wrappers: Vec<&str> = sub_json["operation"]["spec"]["wrappers"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w["id"].as_str())
            .collect();
        assert_eq!(op_wrappers, vec!["mock_tracer", "mock_sandbox"]);

        // 4. Wait for completion and verify BOTH wrappers ran!
        let mut exec_id = String::new();
        for _ in 0..60 {
            let op_resp: Value = client
                .get(format!("{base}/api/v1/operations/{op_id}"))
                .header(header::AUTHORIZATION, format!("Bearer {agent_tok}"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if op_resp["operation"]["state"] == "succeeded" {
                let ex = &op_resp["executions"][0];
                exec_id = ex["id"].as_str().unwrap().to_string();
                let ex_wids: Vec<&str> = ex["wrapper_ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                assert_eq!(ex_wids, vec!["mock_tracer", "mock_sandbox"]);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(!exec_id.is_empty(), "operation did not settle");

        let stdout_resp: Value = client
            .get(format!("{base}/api/v1/executions/{exec_id}/logs?stream=stdout"))
            .header(header::AUTHORIZATION, format!("Bearer {agent_tok}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(stdout_resp["text"].as_str().unwrap().contains("ENV=mock_sandbox"));

        let trace_resp: Value = client
            .get(format!("{base}/api/v1/executions/{exec_id}/trace"))
            .header(header::AUTHORIZATION, format!("Bearer {agent_tok}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(trace_resp["text"].as_str().unwrap().contains("TRACED:"));
    }
}
