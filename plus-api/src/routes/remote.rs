//! Authenticated WebSocket bridge for in-browser RustDesk sessions.
//!
//! Security model:
//! - Only `super_admin`, `admin`, and `operator` may request a web session ticket (`viewer` -> 403).
//! - Tickets are random 32-byte single-use tokens with a 30s TTL; JWT is never passed in WS URL.
//! - The tenant's `rustdesk_password` stays on the backend and is never sent to the browser.
//! - Every web session is recorded in `connection_audit` (`connecting` -> `active` -> `closed`).
use axum::{
    extract::{
        ws::{Message as WsMessage, WebSocket, WebSocketUpgrade},
        ConnectInfo, Path, Query, State,
    },
    http::HeaderMap,
    response::Response,
    routing::{get, post},
    Json, Router,
};
use plus_api::rustdesk::{
    client::{
        login_file_transfer, open_relay_and_handshake, LoginOutcome, PendingLoginSession,
        RustDeskSession,
    },
    input,
    proto::{self, file_response, message, misc, video_frame},
};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};
use tokio::time::{interval, timeout};
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    config,
    error::AppError,
    state::{AppState, RemoteTicket},
};

const TICKET_TTL: Duration = Duration::from_secs(30);
const AUTH_PROMPT_TIMEOUT: Duration = Duration::from_secs(120);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const WS_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
const PEER_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);

pub const PKT_VIDEO: u8 = 0x01;
pub const PKT_CURSOR_DATA: u8 = 0x02;
pub const PKT_CURSOR_POS: u8 = 0x03;
pub const PKT_AUDIO: u8 = 0x04;
pub const PKT_FILE_BLOCK: u8 = 0x05;
pub const PKT_FILE_UPLOAD_CHUNK: u8 = 0x06;

pub const CODEC_VP9: u8 = 0;
pub const CODEC_VP8: u8 = 1;
pub const CODEC_H264: u8 = 2;
pub const CODEC_H265: u8 = 3;
pub const CODEC_AV1: u8 = 4;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/admin/devices/:device_id/web-session",
            post(create_device_web_session),
        )
        .route(
            "/admin/remote/web-session",
            post(create_quick_web_session),
        )
        .route("/ws/remote/ws", get(remote_ws))
}

fn effective_tenant(auth: &AuthUser, headers: &HeaderMap) -> Result<Uuid, AppError> {
    let override_tid = headers
        .get("x-tenant-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| Uuid::parse_str(v).ok());
    auth.effective_tenant(override_tid)
}

fn extract_client_ip(headers: &HeaderMap, connect_info: Option<&ConnectInfo<SocketAddr>>) -> Option<String> {
    let candidates = [
        headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim),
        headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next())
            .map(str::trim),
    ];
    for cand in candidates.into_iter().flatten() {
        if let Ok(ip) = cand.parse::<IpAddr>() {
            return Some(ip.to_string());
        }
    }
    connect_info.map(|ci| ci.0.ip().to_string())
}

fn generate_ticket() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_valid_rustdesk_id(id: &str) -> bool {
    let len = id.len();
    (5..=15).contains(&len) && id.bytes().all(|b| b.is_ascii_digit())
}

async fn load_operator_name(state: &AppState, user_id: Uuid) -> String {
    sqlx::query_scalar::<_, String>("SELECT name FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "Operador".to_string())
}

async fn issue_ticket(
    state: &AppState,
    ticket: RemoteTicket,
    hostname: Option<String>,
    alias: Option<String>,
) -> Json<Value> {
    let token = generate_ticket();
    let now = Instant::now();
    let mut map = state.remote_tickets.lock().await;
    map.retain(|_, v| v.expires_at > now);
    map.insert(token.clone(), ticket.clone());
    drop(map);

    Json(json!({
        "ticket": token,
        "ws_url": format!("/ws/remote/ws?ticket={token}"),
        "device": {
            "id": ticket.device_id,
            "rustdesk_id": ticket.target_rustdesk_id,
            "hostname": hostname,
            "alias": alias,
        },
        "expires_in": TICKET_TTL.as_secs(),
    }))
}

async fn create_device_web_session(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    Path(device_id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    auth.require_remote_connect()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    let row: Option<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT rustdesk_id, uuid, hostname, alias FROM devices \
         WHERE id = $1 AND tenant_id = $2 AND deleted_at IS NULL",
    )
    .bind(device_id)
    .bind(tenant_id)
    .fetch_optional(&state.db)
    .await?;
    let (rustdesk_id, target_uuid, hostname, alias) = row.ok_or(AppError::NotFound)?;
    if !is_valid_rustdesk_id(rustdesk_id.trim()) {
        return Err(AppError::BadRequest(
            "dispositivo ainda não possui um ID RustDesk numérico válido".to_string(),
        ));
    }

    let operator_name = load_operator_name(&state, auth.id).await;
    let source_ip = extract_client_ip(&headers, connect_info.as_ref());
    let ticket = RemoteTicket {
        tenant_id,
        device_id: Some(device_id),
        target_rustdesk_id: rustdesk_id.trim().to_string(),
        target_uuid,
        user_id: auth.id,
        operator_name,
        source_ip,
        expires_at: Instant::now() + TICKET_TTL,
    };
    Ok(issue_ticket(&state, ticket, hostname, alias).await)
}

#[derive(Debug, Deserialize)]
struct QuickSessionRequest {
    rustdesk_id: String,
}

async fn create_quick_web_session(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    Json(body): Json<QuickSessionRequest>,
) -> Result<Json<Value>, AppError> {
    auth.require_remote_connect()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    let rustdesk_id: String = body
        .rustdesk_id
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if !is_valid_rustdesk_id(&rustdesk_id) {
        return Err(AppError::BadRequest(
            "informe um ID RustDesk numérico válido (5 a 15 dígitos)".to_string(),
        ));
    }

    let existing: Option<(Uuid, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT id, uuid, hostname, alias FROM devices \
         WHERE tenant_id = $1 AND rustdesk_id = $2 AND deleted_at IS NULL LIMIT 1",
    )
    .bind(tenant_id)
    .bind(&rustdesk_id)
    .fetch_optional(&state.db)
    .await?;

    let (device_id, target_uuid, hostname, alias) = match existing {
        Some((id, uuid, h, a)) => (Some(id), uuid, h, a),
        None => (None, format!("quick:{rustdesk_id}"), None, None),
    };

    let operator_name = load_operator_name(&state, auth.id).await;
    let source_ip = extract_client_ip(&headers, connect_info.as_ref());
    let ticket = RemoteTicket {
        tenant_id,
        device_id,
        target_rustdesk_id: rustdesk_id,
        target_uuid,
        user_id: auth.id,
        operator_name,
        source_ip,
        expires_at: Instant::now() + TICKET_TTL,
    };
    Ok(issue_ticket(&state, ticket, hostname, alias).await)
}

#[derive(Debug, Deserialize)]
struct RemoteWsParams {
    ticket: String,
}

async fn remote_ws(
    ws: WebSocketUpgrade,
    Query(params): Query<RemoteWsParams>,
    State(state): State<AppState>,
) -> Result<Response, AppError> {
    let ticket = {
        let now = Instant::now();
        let mut map = state.remote_tickets.lock().await;
        map.retain(|_, v| v.expires_at > now);
        map.remove(&params.ticket)
    }
    .ok_or(AppError::Unauthorized)?;

    Ok(ws.on_upgrade(move |socket| handle_remote_ws(socket, ticket, state)))
}

async fn load_server_key(state: &AppState) -> String {
    let key_path = std::env::var("RUSTDESK_KEY_PATH")
        .unwrap_or_else(|_| "/rustdesk-data/id_ed25519.pub".to_string());
    if let Ok(key) = tokio::fs::read_to_string(&key_path).await {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    sqlx::query_scalar::<_, String>("SELECT value FROM server_config WHERE key = 'server_key'")
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

async fn insert_audit_connecting(state: &AppState, ticket: &RemoteTicket) -> Option<Uuid> {
    let peer_name = format!("{} (Web)", ticket.operator_name);
    let res = sqlx::query_scalar::<_, Uuid>(
        r#"INSERT INTO connection_audit
           (tenant_id, device_id, target_rustdesk_id, target_uuid, peer_rustdesk_id, peer_name,
            source_ip, connection_type, initiated_by_user_id, status, launched_at, started_at)
           VALUES ($1, $2, $3, $4, 'web', $5, $6::inet, 0, $7, 'connecting', now(), now())
           RETURNING id"#,
    )
    .bind(ticket.tenant_id)
    .bind(ticket.device_id)
    .bind(&ticket.target_rustdesk_id)
    .bind(&ticket.target_uuid)
    .bind(&peer_name)
    .bind(&ticket.source_ip)
    .bind(ticket.user_id)
    .fetch_one(&state.db)
    .await;
    match res {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::warn!("failed to create web session audit row: {e}");
            None
        }
    }
}

async fn mark_audit_active(state: &AppState, audit_id: Option<Uuid>) {
    if let Some(id) = audit_id {
        let _ = sqlx::query(
            "UPDATE connection_audit SET status = 'active', updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .execute(&state.db)
        .await;
    }
}

async fn mark_audit_closed(state: &AppState, audit_id: Option<Uuid>) {
    if let Some(id) = audit_id {
        let _ = sqlx::query(
            "UPDATE connection_audit SET status = 'closed', ended_at = now(), updated_at = now() \
             WHERE id = $1 AND ended_at IS NULL",
        )
        .bind(id)
        .execute(&state.db)
        .await;
    }
}

async fn send_json(socket: &mut WebSocket, val: Value) -> bool {
    socket.send(WsMessage::Text(val.to_string())).await.is_ok()
}

pub fn encode_video_packet(codec_id: u8, key: bool, display: i32, pts: i64, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    out.push(PKT_VIDEO);
    out.push(codec_id);
    out.push(if key { 1 } else { 0 });
    out.push(display.clamp(0, 255) as u8);
    out.extend_from_slice(&pts.to_be_bytes());
    out.extend_from_slice(data);
    out
}

pub fn encode_cursor_data_packet(cd: &proto::CursorData) -> Vec<u8> {
    let mut out = Vec::with_capacity(25 + cd.colors.len());
    out.push(PKT_CURSOR_DATA);
    out.extend_from_slice(&cd.id.to_be_bytes());
    out.extend_from_slice(&cd.hotx.to_be_bytes());
    out.extend_from_slice(&cd.hoty.to_be_bytes());
    out.extend_from_slice(&cd.width.to_be_bytes());
    out.extend_from_slice(&cd.height.to_be_bytes());
    out.extend_from_slice(&cd.colors);
    out
}

pub fn encode_cursor_pos_packet(cp: &proto::CursorPosition) -> Vec<u8> {
    let mut out = Vec::with_capacity(9);
    out.push(PKT_CURSOR_POS);
    out.extend_from_slice(&cp.x.to_be_bytes());
    out.extend_from_slice(&cp.y.to_be_bytes());
    out
}

pub fn encode_audio_packet(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + data.len());
    out.push(PKT_AUDIO);
    out.extend_from_slice(data);
    out
}

pub fn encode_file_block_packet(job_id: i32, blk_id: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(9 + data.len());
    out.push(PKT_FILE_BLOCK);
    out.extend_from_slice(&job_id.to_be_bytes());
    out.extend_from_slice(&blk_id.to_be_bytes());
    out.extend_from_slice(data);
    out
}

async fn next_file_msg(
    opt: &mut Option<RustDeskSession>,
) -> anyhow::Result<Option<proto::Message>> {
    match opt.as_mut() {
        Some(session) => session.next_message().await,
        None => std::future::pending().await,
    }
}

struct FileTransferCtx<'a> {
    hbbs_addr: &'a str,
    hbbr_addr: &'a str,
    server_key: &'a str,
    peer_id: &'a str,
    password: &'a str,
    operator_name: &'a str,
    session: Option<RustDeskSession>,
}

impl<'a> FileTransferCtx<'a> {
    async fn ensure_connected(&mut self, socket: &mut WebSocket) -> Option<&mut RustDeskSession> {
        if self.session.is_none() {
            match login_file_transfer(
                self.hbbs_addr,
                self.hbbr_addr,
                self.server_key,
                self.peer_id,
                self.password,
                self.operator_name,
            )
            .await
            {
                Ok(s) => {
                    self.session = Some(s);
                }
                Err(e) => {
                    let _ = send_json(
                        socket,
                        json!({
                            "type": "file_error",
                            "id": 0,
                            "error": format!("Falha ao abrir canal de arquivos: {e}"),
                        }),
                    )
                    .await;
                    return None;
                }
            }
        }
        self.session.as_mut()
    }
}

enum AuthWaitResult {
    Password(String),
    AcceptedByPeer(RustDeskSession),
    Rejected(String),
    Cancelled,
}

async fn recv_pending_peer(
    pending: &mut Option<PendingLoginSession>,
) -> anyhow::Result<Option<proto::Message>> {
    match pending.as_mut() {
        Some(p) => p.stream.recv_message().await,
        None => std::future::pending().await,
    }
}

async fn wait_for_auth_or_peer_accept(
    socket: &mut WebSocket,
    pending: &mut Option<PendingLoginSession>,
) -> AuthWaitResult {
    let fut = async {
        let mut peer_ping = interval(PEER_KEEPALIVE_INTERVAL);
        peer_ping.tick().await;
        let wait_started = Instant::now();
        loop {
            tokio::select! {
                _ = peer_ping.tick() => {
                    if let Some(p) = pending.as_mut() {
                        let td = input::build_client_test_delay(
                            wait_started.elapsed().as_millis() as i64,
                        );
                        let _ = p.stream.send_proto(&td).await;
                    }
                }
                ws_res = socket.recv() => {
                    match ws_res {
                        Some(Ok(WsMessage::Text(text))) => {
                            if let Ok(val) = serde_json::from_str::<Value>(&text) {
                                match val.get("type").and_then(|v| v.as_str()) {
                                    Some("auth_submit") => {
                                        if let Some(pwd) = val
                                            .get("password")
                                            .and_then(|v| v.as_str())
                                            .map(|s| s.to_string())
                                        {
                                            return AuthWaitResult::Password(pwd);
                                        }
                                    }
                                    Some("ping") => {
                                        let _ = send_json(socket, json!({ "type": "pong" })).await;
                                    }
                                    Some("disconnect") => return AuthWaitResult::Cancelled,
                                    _ => {}
                                }
                            }
                        }
                        Some(Ok(WsMessage::Ping(p))) => {
                            let _ = socket.send(WsMessage::Pong(p)).await;
                        }
                        Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => {
                            return AuthWaitResult::Cancelled;
                        }
                        _ => {}
                    }
                }
                peer_res = recv_pending_peer(pending) => {
                    match peer_res {
                        Ok(Some(msg)) => match msg.union {
                            Some(message::Union::Hash(h)) => {
                                if let Some(p) = pending.as_mut() {
                                    p.hash = h;
                                }
                            }
                            Some(message::Union::LoginResponse(lr)) => match lr.union {
                                Some(proto::login_response::Union::PeerInfo(pi)) => {
                                    if let Some(p) = pending.take() {
                                        return AuthWaitResult::AcceptedByPeer(RustDeskSession {
                                            stream: p.stream,
                                            peer_info: pi,
                                            secured: p.secured,
                                            kx_version: p.kx_version,
                                        });
                                    }
                                }
                                Some(proto::login_response::Union::Error(e)) => {
                                    return AuthWaitResult::Rejected(e);
                                }
                                None => {}
                            },
                            Some(message::Union::Misc(m)) => {
                                if let Some(misc::Union::CloseReason(r)) = m.union {
                                    let reason = if r.is_empty() {
                                        "Conexão recusada pelo host remoto.".to_string()
                                    } else {
                                        r
                                    };
                                    return AuthWaitResult::Rejected(reason);
                                }
                            }
                            Some(message::Union::TestDelay(t)) if !t.from_client => {
                                if let Some(p) = pending.as_mut() {
                                    let echo = input::build_test_delay_echo(t);
                                    let _ = p.stream.send_proto(&echo).await;
                                }
                            }
                            _ => {}
                        },
                        Ok(None) | Err(_) => {
                            *pending = None;
                        }
                    }
                }
            }
        }
    };
    timeout(AUTH_PROMPT_TIMEOUT, fut)
        .await
        .unwrap_or(AuthWaitResult::Cancelled)
}

async fn handle_remote_ws(mut socket: WebSocket, ticket: RemoteTicket, state: AppState) {
    let audit_id = insert_audit_connecting(&state, &ticket).await;
    let hbbs_addr = std::env::var("HBBS_ADDR").unwrap_or_else(|_| "hbbs:21116".to_string());
    let hbbr_addr = std::env::var("HBBR_ADDR").unwrap_or_else(|_| "hbbr:21117".to_string());
    let server_key = load_server_key(&state).await;
    let qs_session_password = {
        let now = Instant::now();
        let key = format!("{}:{}", ticket.tenant_id, ticket.target_rustdesk_id);
        let mut map = state.qs_passwords.lock().await;
        map.retain(|_, (_, exp)| *exp > now);
        map.get(&key).map(|(pwd, _)| pwd.clone())
    };
    let tenant_password = match qs_session_password {
        Some(pwd) => pwd,
        None => config::load_tenant_password(&state.db, ticket.tenant_id)
            .await
            .unwrap_or_default(),
    };

    let session_result = run_auth_flow(
        &mut socket,
        &hbbs_addr,
        &hbbr_addr,
        &server_key,
        &ticket.target_rustdesk_id,
        &tenant_password,
        &ticket.operator_name,
    )
    .await;

    let (mut session, session_password) = match session_result {
        Ok(Some(pair)) => pair,
        Ok(None) => {
            mark_audit_closed(&state, audit_id).await;
            return;
        }
        Err(e) => {
            tracing::warn!(
                target_id = %ticket.target_rustdesk_id,
                tenant = %ticket.tenant_id,
                "web remote connection failed: {e:#}"
            );
            let _ = send_json(
                &mut socket,
                json!({ "type": "status", "state": "error", "message": e.to_string() }),
            )
            .await;
            mark_audit_closed(&state, audit_id).await;
            return;
        }
    };

    mark_audit_active(&state, audit_id).await;

    let current_display = session.peer_info.current_display;
    let _ = send_json(
        &mut socket,
        json!({
            "type": "peer_info",
            "secured": session.secured,
            "kx_version": session.kx_version,
            "peer": input::peer_info_to_json(&session.peer_info),
        }),
    )
    .await;
    let _ = send_json(&mut socket, json!({ "type": "status", "state": "connected" })).await;

    let _ = session.capture_displays(vec![current_display]).await;
    let _ = session.refresh_video(Some(current_display)).await;

    tracing::info!(
        target_id = %ticket.target_rustdesk_id,
        tenant = %ticket.tenant_id,
        user = %ticket.user_id,
        "web remote session active"
    );

    let mut keepalive = interval(WS_KEEPALIVE_INTERVAL);
    keepalive.tick().await;
    let mut peer_keepalive = interval(PEER_KEEPALIVE_INTERVAL);
    peer_keepalive.tick().await;
    let session_started = Instant::now();
    let mut last_activity = Instant::now();
    let mut audio_enabled = false;
    let mut close_reason = "unknown";
    let mut ft_ctx = FileTransferCtx {
        hbbs_addr: &hbbs_addr,
        hbbr_addr: &hbbr_addr,
        server_key: &server_key,
        peer_id: &ticket.target_rustdesk_id,
        password: &session_password,
        operator_name: &ticket.operator_name,
        session: None,
    };

    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                if last_activity.elapsed() > IDLE_TIMEOUT {
                    let _ = send_json(
                        &mut socket,
                        json!({ "type": "status", "state": "closed", "message": "Sessão encerrada por inatividade." }),
                    ).await;
                    close_reason = "idle_timeout";
                    break;
                }
                if socket.send(WsMessage::Ping(Vec::new())).await.is_err() {
                    close_reason = "ws_ping_error";
                    break;
                }
            }
            _ = peer_keepalive.tick() => {
                let elapsed_ms = session_started.elapsed().as_millis() as i64;
                let td = input::build_client_test_delay(elapsed_ms);
                if let Err(e) = session.send_message(&td).await {
                    tracing::warn!("peer keepalive send failed: {e:#}");
                    close_reason = "peer_keepalive_error";
                    let _ = send_json(
                        &mut socket,
                        json!({ "type": "status", "state": "closed", "message": "Conexão encerrada pelo host remoto." }),
                    ).await;
                    break;
                }
                if let Some(ft) = ft_ctx.session.as_mut() {
                    if ft.send_message(&td).await.is_err() {
                        ft_ctx.session = None;
                    }
                }
            }
            peer_res = session.next_message() => {
                match peer_res {
                    Ok(Some(msg)) => {
                        if !handle_peer_message(&mut socket, &mut session, msg, audio_enabled).await {
                            close_reason = "peer_close_reason_or_ws_send_error";
                            break;
                        }
                    }
                    Ok(None) => {
                        let _ = send_json(
                            &mut socket,
                            json!({ "type": "status", "state": "closed", "message": "Conexão encerrada pelo host remoto." }),
                        ).await;
                        close_reason = "peer_eof";
                        break;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if msg.contains("unexpected EOF with ") {
                            tracing::debug!("peer closed connection mid-frame: {e:#}");
                            let _ = send_json(
                                &mut socket,
                                json!({ "type": "status", "state": "closed", "message": "Conexão encerrada pelo host remoto." }),
                            ).await;
                            close_reason = "peer_eof_mid_frame";
                        } else {
                            tracing::warn!("peer stream error: {e:#}");
                            let _ = send_json(
                                &mut socket,
                                json!({ "type": "status", "state": "error", "message": msg }),
                            ).await;
                            close_reason = "peer_stream_error";
                        }
                        break;
                    }
                }
            }
            ft_res = next_file_msg(&mut ft_ctx.session) => {
                match ft_res {
                    Ok(Some(msg)) => {
                        handle_file_message(&mut socket, &mut ft_ctx.session, msg).await;
                    }
                    Ok(None) => {
                        ft_ctx.session = None;
                        let _ = send_json(
                            &mut socket,
                            json!({ "type": "file_error", "id": 0, "error": "Canal de arquivos encerrado pelo host." }),
                        ).await;
                    }
                    Err(e) => {
                        tracing::warn!("file transfer stream error: {e:#}");
                        ft_ctx.session = None;
                        let _ = send_json(
                            &mut socket,
                            json!({ "type": "file_error", "id": 0, "error": format!("Erro no canal de arquivos: {e}") }),
                        ).await;
                    }
                }
            }
            ws_msg = socket.recv() => {
                match ws_msg {
                    Some(Ok(WsMessage::Text(text))) => {
                        last_activity = Instant::now();
                        if !handle_browser_command(
                            &mut socket,
                            &mut session,
                            &mut ft_ctx,
                            &mut audio_enabled,
                            &text,
                        ).await {
                            close_reason = "browser_disconnect_or_peer_send_error";
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Binary(bytes))) => {
                        last_activity = Instant::now();
                        handle_browser_binary(&mut socket, &mut ft_ctx, &bytes).await;
                    }
                    Some(Ok(WsMessage::Ping(p))) => {
                        if socket.send(WsMessage::Pong(p)).await.is_err() {
                            close_reason = "ws_pong_error";
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Pong(_))) => {}
                    Some(Ok(WsMessage::Close(_))) | None => {
                        close_reason = "ws_closed";
                        break;
                    }
                    Some(Err(_)) => {
                        close_reason = "ws_error";
                        break;
                    }
                }
            }
        }
    }

    mark_audit_closed(&state, audit_id).await;
    tracing::info!(
        target_id = %ticket.target_rustdesk_id,
        tenant = %ticket.tenant_id,
        user = %ticket.user_id,
        reason = close_reason,
        "web remote session closed"
    );
}

async fn run_auth_flow(
    socket: &mut WebSocket,
    hbbs_addr: &str,
    hbbr_addr: &str,
    server_key: &str,
    peer_id: &str,
    tenant_password: &str,
    operator_name: &str,
) -> anyhow::Result<Option<(RustDeskSession, String)>> {
    if server_key.trim().is_empty() {
        anyhow::bail!("Chave pública do servidor RustDesk não configurada.");
    }
    if !send_json(socket, json!({ "type": "status", "state": "connecting" })).await {
        return Ok(None);
    }

    let mut pending: Option<PendingLoginSession> =
        Some(open_relay_and_handshake(hbbs_addr, hbbr_addr, server_key, peer_id).await?);

    let mut next_password: Option<String> = if !tenant_password.is_empty() {
        Some(tenant_password.to_string())
    } else {
        None
    };

    let mut prompt_reason =
        "Digite a senha de acesso remoto ou aguarde o usuário clicar em Aceitar na tela remota."
            .to_string();

    for _attempt in 0..4 {
        let password = match next_password.take() {
            Some(p) => p,
            None => {
                if !send_json(
                    socket,
                    json!({ "type": "auth_required", "reason": prompt_reason }),
                )
                .await
                {
                    return Ok(None);
                }
                match wait_for_auth_or_peer_accept(socket, &mut pending).await {
                    AuthWaitResult::Password(p) => p,
                    AuthWaitResult::AcceptedByPeer(session) => {
                        return Ok(Some((session, String::new())));
                    }
                    AuthWaitResult::Rejected(reason) => anyhow::bail!(reason),
                    AuthWaitResult::Cancelled => return Ok(None),
                }
            }
        };

        if !send_json(
            socket,
            json!({ "type": "status", "state": "authenticating" }),
        )
        .await
        {
            return Ok(None);
        }

        let current = match pending.take() {
            Some(p) => p,
            None => open_relay_and_handshake(hbbs_addr, hbbr_addr, server_key, peer_id).await?,
        };

        match current.attempt_login(&password, operator_name).await {
            Ok((LoginOutcome::Success(session), _)) => return Ok(Some((session, password))),
            Ok((LoginOutcome::AuthRequired(reason), kept)) => {
                prompt_reason = format!(
                    "{reason} — digite a senha ou aguarde o usuário clicar em Aceitar."
                );
                pending = kept;
            }
            Ok((LoginOutcome::Error(msg), _)) => anyhow::bail!(msg),
            Err(e) => {
                let err_str = e.to_string();
                if err_str.contains("closed connection") {
                    prompt_reason = "Senha incorreta ou sessão encerrada pelo host. Tente novamente.".to_string();
                    pending = None;
                } else {
                    return Err(e);
                }
            }
        }
    }

    anyhow::bail!("Limite de tentativas de autenticação excedido.");
}

async fn handle_peer_message(
    socket: &mut WebSocket,
    session: &mut RustDeskSession,
    msg: proto::Message,
    audio_enabled: bool,
) -> bool {
    match msg.union {
        Some(message::Union::VideoFrame(vf)) => {
            let (codec_id, frames) = match vf.union {
                Some(video_frame::Union::Vp9s(v)) => (CODEC_VP9, v.frames),
                Some(video_frame::Union::Vp8s(v)) => (CODEC_VP8, v.frames),
                Some(video_frame::Union::H264s(v)) => (CODEC_H264, v.frames),
                Some(video_frame::Union::H265s(v)) => (CODEC_H265, v.frames),
                Some(video_frame::Union::Av1s(v)) => (CODEC_AV1, v.frames),
                _ => return true,
            };
            for f in frames {
                if f.data.is_empty() {
                    continue;
                }
                let pkt = encode_video_packet(codec_id, f.key, vf.display, f.pts, &f.data);
                if socket.send(WsMessage::Binary(pkt)).await.is_err() {
                    return false;
                }
            }
            let _ = session.send_video_received().await;
            true
        }
        Some(message::Union::AudioFrame(af)) => {
            if audio_enabled && !af.data.is_empty() {
                let pkt = encode_audio_packet(&af.data);
                if socket.send(WsMessage::Binary(pkt)).await.is_err() {
                    return false;
                }
            }
            true
        }
        Some(message::Union::CursorData(cd)) => {
            let pkt = encode_cursor_data_packet(&cd);
            socket.send(WsMessage::Binary(pkt)).await.is_ok()
        }
        Some(message::Union::CursorPosition(cp)) => {
            let pkt = encode_cursor_pos_packet(&cp);
            socket.send(WsMessage::Binary(pkt)).await.is_ok()
        }
        Some(message::Union::CursorId(id)) => {
            send_json(socket, json!({ "type": "cursor_id", "id": id.to_string() })).await
        }
        Some(message::Union::Clipboard(c)) => {
            if c.format == proto::ClipboardFormat::Text as i32 {
                let raw = if c.compress {
                    match input::decompress_zstd(&c.content) {
                        Ok(d) => d,
                        Err(e) => {
                            tracing::warn!("clipboard zstd decompress failed: {e}");
                            return true;
                        }
                    }
                } else {
                    c.content
                };
                if let Ok(text) = String::from_utf8(raw) {
                    return send_json(socket, json!({ "type": "clipboard", "text": text })).await;
                }
            }
            true
        }
        Some(message::Union::TestDelay(t)) => {
            if !t.from_client {
                let echo = input::build_test_delay_echo(t);
                let _ = session.send_message(&echo).await;
            }
            true
        }
        Some(message::Union::PeerInfo(pi)) => {
            send_json(
                socket,
                json!({
                    "type": "peer_info",
                    "secured": session.secured,
                    "kx_version": session.kx_version,
                    "peer": input::peer_info_to_json(&pi),
                }),
            )
            .await
        }
        Some(message::Union::Misc(m)) => match m.union {
            Some(misc::Union::CloseReason(reason)) => {
                tracing::info!(reason = %reason, "peer sent CloseReason");
                let _ = send_json(
                    socket,
                    json!({ "type": "status", "state": "closed", "message": reason }),
                )
                .await;
                false
            }
            Some(misc::Union::ChatMessage(c)) => {
                send_json(socket, json!({ "type": "chat", "text": c.text })).await
            }
            Some(misc::Union::AudioFormat(af)) => {
                send_json(
                    socket,
                    json!({
                        "type": "audio_format",
                        "sample_rate": af.sample_rate,
                        "channels": af.channels,
                    }),
                )
                .await
            }
            _ => true,
        },
        _ => true,
    }
}

async fn handle_file_message(
    socket: &mut WebSocket,
    file_session: &mut Option<RustDeskSession>,
    msg: proto::Message,
) {
    let fr = match msg.union {
        Some(message::Union::TestDelay(t)) => {
            if !t.from_client {
                if let Some(s) = file_session.as_mut() {
                    let echo = input::build_test_delay_echo(t);
                    let _ = s.send_message(&echo).await;
                }
            }
            return;
        }
        Some(message::Union::FileResponse(fr)) => fr,
        _ => return,
    };
    match fr.union {
        Some(file_response::Union::Dir(dir)) => {
            let _ = send_json(
                socket,
                json!({ "type": "file_dir", "dir": input::file_dir_to_json(&dir) }),
            )
            .await;
        }
        Some(file_response::Union::Digest(d)) => {
            if let Some(s) = file_session.as_mut() {
                let confirm = input::build_file_send_confirm(d.id, d.file_num, 0);
                let _ = s.send_message(&confirm).await;
            }
            if d.is_upload {
                let _ = send_json(
                    socket,
                    json!({
                        "type": "file_upload_ready",
                        "id": d.id,
                        "file_num": d.file_num,
                    }),
                )
                .await;
            } else {
                let _ = send_json(
                    socket,
                    json!({
                        "type": "file_download_start",
                        "id": d.id,
                        "file_num": d.file_num,
                        "size": d.file_size,
                    }),
                )
                .await;
            }
        }
        Some(file_response::Union::Block(b)) => {
            let raw = if b.compressed {
                match input::decompress_zstd(&b.data) {
                    Ok(d) => d,
                    Err(e) => {
                        let _ = send_json(
                            socket,
                            json!({
                                "type": "file_error",
                                "id": b.id,
                                "error": format!("Erro ao descompactar bloco: {e}"),
                            }),
                        )
                        .await;
                        return;
                    }
                }
            } else {
                b.data
            };
            let pkt = encode_file_block_packet(b.id, b.blk_id, &raw);
            let _ = socket.send(WsMessage::Binary(pkt)).await;
        }
        Some(file_response::Union::Done(d)) => {
            let _ = send_json(
                socket,
                json!({ "type": "file_done", "id": d.id, "file_num": d.file_num }),
            )
            .await;
        }
        Some(file_response::Union::Error(e)) => {
            let _ = send_json(
                socket,
                json!({ "type": "file_error", "id": e.id, "error": e.error }),
            )
            .await;
        }
        _ => {}
    }
}

async fn handle_browser_binary(
    socket: &mut WebSocket,
    ft_ctx: &mut FileTransferCtx<'_>,
    bytes: &[u8],
) {
    if bytes.len() < 9 || bytes[0] != PKT_FILE_UPLOAD_CHUNK {
        return;
    }
    let job_id = i32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    let blk_id = u32::from_be_bytes([bytes[5], bytes[6], bytes[7], bytes[8]]);
    let payload = bytes[9..].to_vec();
    if let Some(s) = ft_ctx.ensure_connected(socket).await {
        let msg = input::build_file_block(job_id, 0, blk_id, payload);
        if let Err(e) = s.send_message(&msg).await {
            ft_ctx.session = None;
            let _ = send_json(
                socket,
                json!({ "type": "file_error", "id": job_id, "error": format!("Falha ao enviar bloco: {e}") }),
            )
            .await;
        }
    }
}

async fn handle_browser_command(
    socket: &mut WebSocket,
    session: &mut RustDeskSession,
    ft_ctx: &mut FileTransferCtx<'_>,
    audio_enabled: &mut bool,
    text: &str,
) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(text) else {
        return true;
    };
    let Some(cmd_type) = val.get("type").and_then(|v| v.as_str()) else {
        return true;
    };
    let mods: Vec<String> = val
        .get("modifiers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let maybe_msg = match cmd_type {
        "mouse" => {
            let event = val.get("event").and_then(|v| v.as_str()).unwrap_or("move");
            let button = val.get("button").and_then(|v| v.as_str());
            let x = val.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y = val.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            input::build_mouse_event(event, button, x, y, &mods).ok()
        }
        "key" => {
            let down = val.get("down").and_then(|v| v.as_bool()).unwrap_or(false);
            let press = val.get("press").and_then(|v| v.as_bool()).unwrap_or(false);
            let control_key = val.get("control_key").and_then(|v| v.as_str());
            let unicode = val
                .get("unicode")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32);
            let seq = val.get("seq").and_then(|v| v.as_str());
            input::build_key_event(down, press, control_key, unicode, seq, &mods).ok()
        }
        "ctrl_alt_del" => Some(input::build_ctrl_alt_del()),
        "lock_screen" => Some(input::build_lock_screen()),
        "clipboard" => val
            .get("text")
            .and_then(|v| v.as_str())
            .map(input::build_clipboard),
        "chat" => val
            .get("text")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(input::build_chat_message),
        "audio" => {
            let enabled = val.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            *audio_enabled = enabled;
            Some(input::build_audio_option(!enabled))
        }
        "switch_display" => val
            .get("display")
            .and_then(|v| v.as_i64())
            .map(|d| input::build_switch_display(d as i32)),
        "refresh_video" => {
            let d = val
                .get("display")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32);
            Some(input::build_refresh_video(d))
        }
        "quality" => Some(input::build_quality_option(
            val.get("level").and_then(|v| v.as_str()),
            val.get("view_only").and_then(|v| v.as_bool()),
            val.get("show_remote_cursor").and_then(|v| v.as_bool()),
            val.get("disable_clipboard").and_then(|v| v.as_bool()),
            val.get("custom_fps")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32),
        )),
        "file_list" => {
            let path = val.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let include_hidden = val
                .get("include_hidden")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(s) = ft_ctx.ensure_connected(socket).await {
                if let Err(e) = s
                    .send_message(&input::build_file_read_dir(path, include_hidden))
                    .await
                {
                    ft_ctx.session = None;
                    let _ = send_json(
                        socket,
                        json!({ "type": "file_error", "id": 0, "error": format!("Falha ao listar diretório: {e}") }),
                    )
                    .await;
                }
            }
            return true;
        }
        "file_download" => {
            let id = val.get("id").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
            let Some(path) = val.get("path").and_then(|v| v.as_str()) else {
                return true;
            };
            if let Some(s) = ft_ctx.ensure_connected(socket).await {
                if let Err(e) = s
                    .send_message(&input::build_file_send_request(id, path))
                    .await
                {
                    ft_ctx.session = None;
                    let _ = send_json(
                        socket,
                        json!({ "type": "file_error", "id": id, "error": format!("Falha ao solicitar download: {e}") }),
                    )
                    .await;
                }
            }
            return true;
        }
        "file_upload_start" => {
            let id = val.get("id").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
            let Some(path) = val.get("path").and_then(|v| v.as_str()) else {
                return true;
            };
            let size = val.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            let mtime = val
                .get("modified_time")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if let Some(s) = ft_ctx.ensure_connected(socket).await {
                if let Err(e) = s
                    .send_message(&input::build_file_receive_request(id, path, size, mtime))
                    .await
                {
                    ft_ctx.session = None;
                    let _ = send_json(
                        socket,
                        json!({ "type": "file_error", "id": id, "error": format!("Falha ao iniciar upload: {e}") }),
                    )
                    .await;
                }
            }
            return true;
        }
        "file_upload_end" => {
            let id = val.get("id").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
            if let Some(s) = ft_ctx.session.as_mut() {
                if let Err(e) = s.send_message(&input::build_file_done(id, 0)).await {
                    ft_ctx.session = None;
                    let _ = send_json(
                        socket,
                        json!({ "type": "file_error", "id": id, "error": format!("Falha ao finalizar upload: {e}") }),
                    )
                    .await;
                }
            }
            return true;
        }
        "file_mkdir" => {
            let id = val.get("id").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
            let Some(path) = val.get("path").and_then(|v| v.as_str()) else {
                return true;
            };
            if let Some(s) = ft_ctx.ensure_connected(socket).await {
                if let Err(e) = s
                    .send_message(&input::build_file_create_dir(id, path))
                    .await
                {
                    ft_ctx.session = None;
                    let _ = send_json(
                        socket,
                        json!({ "type": "file_error", "id": id, "error": format!("Falha ao criar pasta: {e}") }),
                    )
                    .await;
                }
            }
            return true;
        }
        "file_delete" => {
            let id = val.get("id").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
            let Some(path) = val.get("path").and_then(|v| v.as_str()) else {
                return true;
            };
            let is_dir = val.get("is_dir").and_then(|v| v.as_bool()).unwrap_or(false);
            let msg = if is_dir {
                input::build_file_remove_dir(id, path, true)
            } else {
                input::build_file_remove_file(id, path)
            };
            if let Some(s) = ft_ctx.ensure_connected(socket).await {
                if let Err(e) = s.send_message(&msg).await {
                    ft_ctx.session = None;
                    let _ = send_json(
                        socket,
                        json!({ "type": "file_error", "id": id, "error": format!("Falha ao excluir item: {e}") }),
                    )
                    .await;
                }
            }
            return true;
        }
        "ping" => {
            return send_json(socket, json!({ "type": "pong", "ts": val.get("ts") })).await;
        }
        "disconnect" => return false,
        _ => None,
    };

    if let Some(msg) = maybe_msg {
        if let Err(e) = session.send_message(&msg).await {
            tracing::warn!("failed forwarding browser command '{cmd_type}': {e:#}");
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_video_cursor_and_position_packets() {
        let vpkt = encode_video_packet(CODEC_VP9, true, 1, 0x0102_0304_0506_0708, &[9, 8, 7]);
        assert_eq!(vpkt[0], PKT_VIDEO);
        assert_eq!(vpkt[1], CODEC_VP9);
        assert_eq!(vpkt[2], 1);
        assert_eq!(vpkt[3], 1);
        assert_eq!(&vpkt[4..12], &0x0102_0304_0506_0708i64.to_be_bytes());
        assert_eq!(&vpkt[12..], &[9, 8, 7]);

        let cd = proto::CursorData {
            id: 65539,
            hotx: 1,
            hoty: 2,
            width: 32,
            height: 32,
            colors: vec![0xaa, 0xbb],
        };
        let cpkt = encode_cursor_data_packet(&cd);
        assert_eq!(cpkt[0], PKT_CURSOR_DATA);
        assert_eq!(&cpkt[1..9], &65539u64.to_be_bytes());
        assert_eq!(&cpkt[9..13], &1i32.to_be_bytes());
        assert_eq!(&cpkt[13..17], &2i32.to_be_bytes());
        assert_eq!(&cpkt[17..21], &32i32.to_be_bytes());
        assert_eq!(&cpkt[21..25], &32i32.to_be_bytes());
        assert_eq!(&cpkt[25..], &[0xaa, 0xbb]);

        let pos = encode_cursor_pos_packet(&proto::CursorPosition { x: 123, y: -45 });
        assert_eq!(pos[0], PKT_CURSOR_POS);
        assert_eq!(&pos[1..5], &123i32.to_be_bytes());
        assert_eq!(&pos[5..9], &(-45i32).to_be_bytes());
    }

    #[test]
    fn validates_numeric_rustdesk_ids() {
        assert!(is_valid_rustdesk_id("434203790"));
        assert!(is_valid_rustdesk_id("47683762"));
        assert!(!is_valid_rustdesk_id("agent:PC01"));
        assert!(!is_valid_rustdesk_id("1234"));
    }

    #[test]
    fn encodes_audio_and_file_block_packets() {
        let apkt = encode_audio_packet(&[1, 2, 3, 4]);
        assert_eq!(apkt, vec![PKT_AUDIO, 1, 2, 3, 4]);

        let fpkt = encode_file_block_packet(42, 7, &[0xde, 0xad]);
        assert_eq!(fpkt[0], PKT_FILE_BLOCK);
        assert_eq!(&fpkt[1..5], &42i32.to_be_bytes());
        assert_eq!(&fpkt[5..9], &7u32.to_be_bytes());
        assert_eq!(&fpkt[9..], &[0xde, 0xad]);
    }
}
