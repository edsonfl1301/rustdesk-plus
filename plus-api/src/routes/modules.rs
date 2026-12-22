//! CRUD and public distribution endpoints for TeamViewer-style Custom Modules
//! (`host` and `quicksupport`). Public endpoints live under `/api/modules/:slug/*`
//! so no Caddyfile changes are required.

use axum::{
    body::{Body, Bytes},
    extract::{Path, State},
    http::{
        header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE},
        HeaderMap, Response,
    },
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    config,
    error::AppError,
    module_builder::{self, ModuleBuildSpec},
    pe_icon,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/admin/modules",
            get(list_modules).post(create_module),
        )
        .route(
            "/admin/modules/:id",
            put(update_module).delete(delete_module),
        )
        .route(
            "/admin/modules/:id/logo",
            post(upload_logo).delete(delete_logo),
        )
        .route(
            "/admin/modules/:id/icon",
            post(upload_icon).delete(delete_icon),
        )
        .route("/api/modules/:slug/meta", get(public_meta))
        .route("/api/modules/:slug/logo.png", get(public_logo))
        .route("/api/modules/:slug/icon.png", get(public_icon))
        .route("/api/modules/:slug/download", get(public_download))
        .route("/api/modules/:slug/install.ps1", get(public_install_ps1))
        .route("/api/modules/:slug/checkin", post(public_checkin))
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
struct CustomModuleRow {
    id: Uuid,
    tenant_id: Uuid,
    branch_id: Option<Uuid>,
    module_type: String,
    name: String,
    slug: String,
    file_name: String,
    title: String,
    welcome_text: String,
    company_name: String,
    support_url: String,
    header_color: String,
    accent_color: String,
    password_mode: String,
    has_logo: bool,
    has_icon: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
struct ModulePayload {
    module_type: String,
    name: String,
    slug: String,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    welcome_text: String,
    #[serde(default)]
    company_name: String,
    #[serde(default)]
    support_url: String,
    #[serde(default = "default_header_color")]
    header_color: String,
    #[serde(default = "default_accent_color")]
    accent_color: String,
    #[serde(default = "default_password_mode")]
    password_mode: String,
    branch_id: Option<Uuid>,
}

fn default_header_color() -> String {
    "#0F172A".to_string()
}

fn default_accent_color() -> String {
    "#2563EB".to_string()
}

fn default_password_mode() -> String {
    "tenant".to_string()
}

fn effective_tenant(auth: &AuthUser, headers: &HeaderMap) -> Result<Uuid, AppError> {
    let override_tid = headers
        .get("x-tenant-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| Uuid::parse_str(v).ok());
    auth.effective_tenant(override_tid)
}

pub fn normalize_slug(raw: &str) -> Result<String, AppError> {
    let slug = raw.trim().to_ascii_lowercase();
    if slug.len() < 3 || slug.len() > 64 {
        return Err(AppError::BadRequest(
            "o slug deve ter entre 3 e 64 caracteres".to_string(),
        ));
    }
    let bytes = slug.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return Err(AppError::BadRequest(
            "o slug deve começar e terminar com letra ou número".to_string(),
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(AppError::BadRequest(
            "o slug aceita apenas letras minúsculas, números e hífen (-)".to_string(),
        ));
    }
    Ok(slug)
}

pub fn validate_hex_color(raw: &str) -> Result<String, AppError> {
    let c = raw.trim();
    if c.len() != 7 || !c.starts_with('#') || !c[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::BadRequest(
            "cor inválida; use o formato #RRGGBB".to_string(),
        ));
    }
    Ok(c.to_ascii_uppercase())
}

pub fn sanitize_file_name(raw: &str, fallback_slug: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE");
    let clean: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    if clean.is_empty() {
        fallback_slug.to_string()
    } else {
        clean.chars().take(60).collect()
    }
}

fn validate_module_type(raw: &str) -> Result<String, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "host" => Ok("host".to_string()),
        "quicksupport" => Ok("quicksupport".to_string()),
        _ => Err(AppError::BadRequest(
            "tipo inválido; use 'host' ou 'quicksupport'".to_string(),
        )),
    }
}

fn validate_password_mode(raw: &str) -> Result<String, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "tenant" => Ok("tenant".to_string()),
        "one_time" => Ok("one_time".to_string()),
        _ => Err(AppError::BadRequest(
            "modo de senha inválido; use 'tenant' ou 'one_time'".to_string(),
        )),
    }
}

fn validate_support_url(raw: &str) -> Result<String, AppError> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        Ok(s.to_string())
    } else {
        Err(AppError::BadRequest(
            "o link de suporte deve começar com https:// ou http://".to_string(),
        ))
    }
}

async fn ensure_branch_belongs(
    db: &sqlx::PgPool,
    tenant_id: Uuid,
    branch_id: Option<Uuid>,
) -> Result<(), AppError> {
    if let Some(bid) = branch_id {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM branches WHERE id = $1 AND tenant_id = $2)",
        )
        .bind(bid)
        .bind(tenant_id)
        .fetch_one(db)
        .await?;
        if !exists {
            return Err(AppError::BadRequest("filial não encontrada para este cliente".to_string()));
        }
    }
    Ok(())
}

async fn list_modules(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
) -> Result<Json<Value>, AppError> {
    auth.require_admin()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    let rows = sqlx::query_as::<_, CustomModuleRow>(
        r#"SELECT id, tenant_id, branch_id, module_type, name, slug, file_name,
                  title, welcome_text, company_name, support_url, header_color,
                  accent_color, password_mode,
                  (logo_png IS NOT NULL AND octet_length(logo_png) > 0) AS has_logo,
                  (icon_png IS NOT NULL AND octet_length(icon_png) > 0) AS has_icon,
                  created_at, updated_at
           FROM custom_modules
           WHERE tenant_id = $1
           ORDER BY created_at DESC"#,
    )
    .bind(tenant_id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!(rows)))
}

async fn create_module(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Json(body): Json<ModulePayload>,
) -> Result<Json<Value>, AppError> {
    auth.require_admin()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    let module_type = validate_module_type(&body.module_type)?;
    let slug = normalize_slug(&body.slug)?;
    let name = body.name.trim();
    if name.is_empty() {
        return Err(AppError::BadRequest("informe o nome do módulo".to_string()));
    }
    let header_color = validate_hex_color(&body.header_color)?;
    let accent_color = validate_hex_color(&body.accent_color)?;
    let password_mode = if module_type == "host" {
        "tenant".to_string()
    } else {
        validate_password_mode(&body.password_mode)?
    };
    let support_url = validate_support_url(&body.support_url)?;
    let file_name = sanitize_file_name(&body.file_name, &slug);
    ensure_branch_belongs(&state.db, tenant_id, body.branch_id).await?;

    let row = sqlx::query_as::<_, CustomModuleRow>(
        r#"INSERT INTO custom_modules
           (tenant_id, branch_id, module_type, name, slug, file_name, title,
            welcome_text, company_name, support_url, header_color, accent_color, password_mode)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
           RETURNING id, tenant_id, branch_id, module_type, name, slug, file_name,
                     title, welcome_text, company_name, support_url, header_color,
                     accent_color, password_mode,
                     (logo_png IS NOT NULL AND octet_length(logo_png) > 0) AS has_logo,
                     (icon_png IS NOT NULL AND octet_length(icon_png) > 0) AS has_icon,
                     created_at, updated_at"#,
    )
    .bind(tenant_id)
    .bind(body.branch_id)
    .bind(module_type)
    .bind(name)
    .bind(slug)
    .bind(file_name)
    .bind(body.title.trim())
    .bind(body.welcome_text.trim())
    .bind(body.company_name.trim())
    .bind(support_url)
    .bind(header_color)
    .bind(accent_color)
    .bind(password_mode)
    .fetch_one(&state.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            AppError::BadRequest("este link (slug) já está em uso por outro módulo".to_string())
        }
        _ => AppError::Db(e),
    })?;
    Ok(Json(json!(row)))
}

async fn update_module(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<ModulePayload>,
) -> Result<Json<Value>, AppError> {
    auth.require_admin()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    let module_type = validate_module_type(&body.module_type)?;
    let slug = normalize_slug(&body.slug)?;
    let name = body.name.trim();
    if name.is_empty() {
        return Err(AppError::BadRequest("informe o nome do módulo".to_string()));
    }
    let header_color = validate_hex_color(&body.header_color)?;
    let accent_color = validate_hex_color(&body.accent_color)?;
    let password_mode = if module_type == "host" {
        "tenant".to_string()
    } else {
        validate_password_mode(&body.password_mode)?
    };
    let support_url = validate_support_url(&body.support_url)?;
    let file_name = sanitize_file_name(&body.file_name, &slug);
    ensure_branch_belongs(&state.db, tenant_id, body.branch_id).await?;

    let row = sqlx::query_as::<_, CustomModuleRow>(
        r#"UPDATE custom_modules
           SET branch_id = $3, module_type = $4, name = $5, slug = $6, file_name = $7,
               title = $8, welcome_text = $9, company_name = $10, support_url = $11,
               header_color = $12, accent_color = $13, password_mode = $14, updated_at = now()
           WHERE id = $1 AND tenant_id = $2
           RETURNING id, tenant_id, branch_id, module_type, name, slug, file_name,
                     title, welcome_text, company_name, support_url, header_color,
                     accent_color, password_mode,
                     (logo_png IS NOT NULL AND octet_length(logo_png) > 0) AS has_logo,
                     (icon_png IS NOT NULL AND octet_length(icon_png) > 0) AS has_icon,
                     created_at, updated_at"#,
    )
    .bind(id)
    .bind(tenant_id)
    .bind(body.branch_id)
    .bind(module_type)
    .bind(name)
    .bind(slug)
    .bind(file_name)
    .bind(body.title.trim())
    .bind(body.welcome_text.trim())
    .bind(body.company_name.trim())
    .bind(support_url)
    .bind(header_color)
    .bind(accent_color)
    .bind(password_mode)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            AppError::BadRequest("este link (slug) já está em uso por outro módulo".to_string())
        }
        _ => AppError::Db(e),
    })?
    .ok_or(AppError::NotFound)?;
    Ok(Json(json!(row)))
}

async fn delete_module(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    auth.require_admin()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    let res = sqlx::query("DELETE FROM custom_modules WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(tenant_id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    module_builder::remove_cached_module(id);
    Ok(Json(json!({ "ok": true })))
}

async fn upload_logo(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Result<Json<Value>, AppError> {
    auth.require_admin()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    pe_icon::validate_png(&body, 1024)
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    let res = sqlx::query(
        "UPDATE custom_modules SET logo_png = $3, updated_at = now() WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(body.to_vec())
    .execute(&state.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

async fn delete_logo(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    auth.require_admin()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    sqlx::query(
        "UPDATE custom_modules SET logo_png = NULL, updated_at = now() WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(tenant_id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn upload_icon(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Result<Json<Value>, AppError> {
    auth.require_admin()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    pe_icon::validate_png(&body, 256)
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    let res = sqlx::query(
        "UPDATE custom_modules SET icon_png = $3, updated_at = now() WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(body.to_vec())
    .execute(&state.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

async fn delete_icon(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    auth.require_admin()?;
    let tenant_id = effective_tenant(&auth, &headers)?;
    sqlx::query(
        "UPDATE custom_modules SET icon_png = NULL, updated_at = now() WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(tenant_id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "ok": true })))
}

// ── Public endpoints (/api/modules/:slug/*) ───────────────────────────────────

async fn public_meta(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let row = sqlx::query_as::<_, CustomModuleRow>(
        r#"SELECT id, tenant_id, branch_id, module_type, name, slug, file_name,
                  title, welcome_text, company_name, support_url, header_color,
                  accent_color, password_mode,
                  (logo_png IS NOT NULL AND octet_length(logo_png) > 0) AS has_logo,
                  (icon_png IS NOT NULL AND octet_length(icon_png) > 0) AS has_icon,
                  created_at, updated_at
           FROM custom_modules
           WHERE slug = $1"#,
    )
    .bind(slug.trim().to_ascii_lowercase())
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;

    let server = config::load(&state.db).await?;
    Ok(Json(json!({
        "slug": row.slug,
        "module_type": row.module_type,
        "name": row.name,
        "file_name": row.file_name,
        "title": row.title,
        "welcome_text": row.welcome_text,
        "company_name": row.company_name,
        "support_url": row.support_url,
        "header_color": row.header_color,
        "accent_color": row.accent_color,
        "password_mode": row.password_mode,
        "has_logo": row.has_logo,
        "has_icon": row.has_icon,
        "server_ip": server.server_ip,
        "server_key": server.server_key,
        "tenant_id": row.tenant_id,
        "updated_at": row.updated_at,
    })))
}

async fn public_logo(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Response<Body>, AppError> {
    serve_module_image(&state, &slug, "logo_png").await
}

async fn public_icon(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Response<Body>, AppError> {
    serve_module_image(&state, &slug, "icon_png").await
}

async fn serve_module_image(
    state: &AppState,
    slug: &str,
    col: &str,
) -> Result<Response<Body>, AppError> {
    let query = format!("SELECT {col} FROM custom_modules WHERE slug = $1");
    let row: Option<(Option<Vec<u8>>,)> = sqlx::query_as(&query)
        .bind(slug.trim().to_ascii_lowercase())
        .fetch_optional(&state.db)
        .await?;
    let bytes = row
        .and_then(|r| r.0)
        .filter(|b| !b.is_empty())
        .ok_or(AppError::NotFound)?;
    Response::builder()
        .header(CONTENT_TYPE, "image/png")
        .header(CONTENT_LENGTH, bytes.len().to_string())
        .body(Body::from(bytes))
        .map_err(|e| anyhow::Error::new(e).into())
}

#[derive(sqlx::FromRow)]
struct FullModuleRow {
    id: Uuid,
    tenant_id: Uuid,
    module_type: String,
    slug: String,
    file_name: String,
    title: String,
    welcome_text: String,
    company_name: String,
    support_url: String,
    header_color: String,
    accent_color: String,
    password_mode: String,
    logo_png: Option<Vec<u8>>,
    icon_png: Option<Vec<u8>>,
}

async fn public_download(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Response<Body>, AppError> {
    let row = sqlx::query_as::<_, FullModuleRow>(
        r#"SELECT id, tenant_id, module_type, slug, file_name, title, welcome_text,
                  company_name, support_url, header_color, accent_color, password_mode,
                  logo_png, icon_png
           FROM custom_modules
           WHERE slug = $1"#,
    )
    .bind(slug.trim().to_ascii_lowercase())
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;

    let server = config::load(&state.db).await?;
    let fname = sanitize_file_name(&row.file_name, &row.slug);

    // TeamViewer model: every QuickSupport module shares the SINGLE immutable binary.
    // The slug is carried in the download filename so the binary loads branding via HTTPS.
    let (exe_path, download_name) = if row.module_type == "quicksupport" {
        let server_clone = server.clone();
        let path = tokio::task::spawn_blocking(move || {
            module_builder::build_quicksupport_base(&server_clone)
        })
        .await
        .map_err(anyhow::Error::new)??;
        let dl = if fname.eq_ignore_ascii_case(&row.slug) {
            format!("{}.exe", row.slug)
        } else {
            format!("{}--{}.exe", fname, row.slug)
        };
        (path, dl)
    } else {
        let password = config::load_tenant_password(&state.db, row.tenant_id).await?;
        let install_code = config::ensure_tenant_install_code(&state.db, row.tenant_id).await?;
        let path = tokio::task::spawn_blocking(move || {
            module_builder::build_module(&ModuleBuildSpec {
                server: &server,
                tenant_id: row.tenant_id,
                install_code: &install_code,
                rustdesk_password: &password,
                module_id: row.id,
                module_type: &row.module_type,
                slug: &row.slug,
                title: &row.title,
                welcome_text: &row.welcome_text,
                company_name: &row.company_name,
                support_url: &row.support_url,
                header_color: &row.header_color,
                accent_color: &row.accent_color,
                password_mode: &row.password_mode,
                logo_png: row.logo_png.as_deref(),
                icon_png: row.icon_png.as_deref(),
            })
        })
        .await
        .map_err(anyhow::Error::new)??;
        (path, format!("{fname}.exe"))
    };

    let bytes = tokio::fs::read(&exe_path)
        .await
        .map_err(anyhow::Error::new)?;
    Response::builder()
        .header(
            CONTENT_TYPE,
            "application/vnd.microsoft.portable-executable",
        )
        .header(
            CONTENT_DISPOSITION,
            format!("attachment; filename=\"{download_name}\""),
        )
        .header(CONTENT_LENGTH, bytes.len().to_string())
        .body(Body::from(bytes))
        .map_err(|e| anyhow::Error::new(e).into())
}

async fn public_install_ps1(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Response<Body>, AppError> {
    let clean_slug = slug.trim().to_ascii_lowercase();
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT module_type, file_name FROM custom_modules WHERE slug = $1",
    )
    .bind(&clean_slug)
    .fetch_optional(&state.db)
    .await?;
    let (module_type, file_name) = row.ok_or(AppError::NotFound)?;
    if module_type != "host" {
        return Err(AppError::BadRequest(
            "instalação silenciosa disponível apenas para módulos Host".to_string(),
        ));
    }
    let server = config::load(&state.db).await?;
    let api_base = server.api_url.trim_end_matches('/');
    let fname = sanitize_file_name(&file_name, &clean_slug);
    let script = format!(
        "[Net.ServicePointManager]::SecurityProtocol = 'Tls12'\n\
         $dst = Join-Path $env:TEMP '{fname}.exe'\n\
         Invoke-WebRequest -Uri '{api_base}/api/modules/{clean_slug}/download' -OutFile $dst\n\
         Start-Process -FilePath $dst -ArgumentList '--silent' -Wait\n"
    );
    Response::builder()
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(script))
        .map_err(|e| anyhow::Error::new(e).into())
}

#[derive(Debug, Deserialize)]
struct CheckinPayload {
    rustdesk_id: String,
    hostname: Option<String>,
    username: Option<String>,
    os: Option<String>,
    #[serde(default)]
    session_password: Option<String>,
}

async fn public_checkin(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Json(body): Json<CheckinPayload>,
) -> Result<Json<Value>, AppError> {
    let rd_id = body.rustdesk_id.trim();
    if rd_id.len() < 5 || rd_id.len() > 15 || !rd_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::BadRequest("rustdesk_id inválido".to_string()));
    }
    let mod_row: Option<(Uuid, Option<Uuid>, String, String)> = sqlx::query_as(
        "SELECT tenant_id, branch_id, module_type, password_mode FROM custom_modules WHERE slug = $1",
    )
    .bind(slug.trim().to_ascii_lowercase())
    .fetch_optional(&state.db)
    .await?;
    let (tenant_id, branch_id, module_type, password_mode) = mod_row.ok_or(AppError::NotFound)?;

    if module_type == "quicksupport" && password_mode == "tenant" {
        if let Some(pwd) = body
            .session_password
            .as_deref()
            .map(str::trim)
            .filter(|s| (4..=64).contains(&s.len()))
        {
            let now = std::time::Instant::now();
            let key = format!("{tenant_id}:{rd_id}");
            let mut map = state.qs_passwords.lock().await;
            map.retain(|_, (_, exp)| *exp > now);
            map.insert(
                key,
                (
                    pwd.to_string(),
                    now + std::time::Duration::from_secs(8 * 3600),
                ),
            );
        }
    }

    let hbbs_addr =
        std::env::var("HBBS_PRESENCE_ADDR").unwrap_or_else(|_| "hbbs:21115".to_string());
    let hbbs_online = crate::presence::query(&hbbs_addr, &[rd_id.to_string()])
        .await
        .ok()
        .and_then(|v| v.first().copied())
        .unwrap_or(false);

    let placeholder_uuid = format!("mod-{rd_id}");
    let device_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM devices WHERE tenant_id = $1 AND rustdesk_id = $2 AND deleted_at IS NULL \
         ORDER BY last_seen_at DESC NULLS LAST LIMIT 1",
    )
    .bind(tenant_id)
    .bind(rd_id)
    .fetch_optional(&state.db)
    .await?;

    let target_id = if let Some(id) = device_id {
        sqlx::query(
            "UPDATE devices SET online = $5, last_seen_at = now(), \
             online_since = CASE WHEN $5 AND devices.online = false THEN now() ELSE devices.online_since END, \
             hostname = COALESCE(NULLIF($2, ''), hostname), \
             os = COALESCE(NULLIF($3, ''), os), \
             branch_id = COALESCE(branch_id, $4) \
             WHERE id = $1",
        )
        .bind(id)
        .bind(body.hostname.as_deref().unwrap_or(""))
        .bind(body.os.as_deref().unwrap_or("windows"))
        .bind(branch_id)
        .bind(hbbs_online)
        .execute(&state.db)
        .await?;
        id
    } else {
        sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO devices (rustdesk_id, uuid, hostname, os, alias, branch_id, tenant_id, online, online_since, last_seen_at) \
             VALUES ($1, $2, NULLIF($3, ''), NULLIF($4, ''), NULLIF($5, ''), $6, $7, $8, CASE WHEN $8 THEN now() ELSE NULL END, now()) \
             ON CONFLICT (tenant_id, uuid) DO UPDATE SET online = EXCLUDED.online, last_seen_at = now() \
             RETURNING id",
        )
        .bind(rd_id)
        .bind(&placeholder_uuid)
        .bind(body.hostname.as_deref().unwrap_or(""))
        .bind(body.os.as_deref().unwrap_or("windows"))
        .bind(body.username.as_deref().unwrap_or(""))
        .bind(branch_id)
        .bind(tenant_id)
        .bind(hbbs_online)
        .fetch_one(&state.db)
        .await?
    };

    if module_type == "quicksupport" {
        let tag_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM tags WHERE tenant_id = $1 AND LOWER(name) = 'quicksupport' LIMIT 1",
        )
        .bind(tenant_id)
        .fetch_optional(&state.db)
        .await?;
        let tag_id = match tag_id {
            Some(id) => Some(id),
            None => sqlx::query_scalar::<_, Uuid>(
                "INSERT INTO tags (tenant_id, name, color) VALUES ($1, 'QuickSupport', '#0891B2') \
                 RETURNING id",
            )
            .bind(tenant_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten(),
        };
        if let Some(tid) = tag_id {
            let _ = sqlx::query(
                "INSERT INTO device_tags (device_id, tag_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            )
            .bind(target_id)
            .bind(tid)
            .execute(&state.db)
            .await;
        }
    }

    Ok(Json(json!({
        "ok": true,
        "device_id": target_id,
        "hbbs_online": hbbs_online,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_slugs_colors_and_filenames() {
        assert_eq!(normalize_slug("Central-Medica-01").unwrap(), "central-medica-01");
        assert!(normalize_slug("ab").is_err());
        assert!(normalize_slug("-bad").is_err());
        assert!(normalize_slug("has space").is_err());

        assert_eq!(validate_hex_color("#0f172a").unwrap(), "#0F172A");
        assert!(validate_hex_color("0F172A").is_err());
        assert!(validate_hex_color("#GGG").is_err());

        assert_eq!(sanitize_file_name("Suporte Alfa.exe", "fallback"), "Suporte-Alfa");
        assert_eq!(sanitize_file_name("!!!", "meu-slug"), "meu-slug");
    }
}
