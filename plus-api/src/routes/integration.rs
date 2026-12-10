use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{error::AppError, state::AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/integration/devices", get(list_devices))
        .route("/integration/devices/:id", get(get_device))
        .route("/integration/devices/:id/connect", post(register_launch))
}

#[derive(Deserialize)]
struct DeviceFilter {
    search: Option<String>,
    online: Option<bool>,
}

#[derive(Serialize, sqlx::FromRow)]
struct IntegrationDevice {
    id: Uuid,
    rustdesk_id: String,
    uuid: String,
    hostname: Option<String>,
    ip_address: Option<String>,
    online: bool,
    last_seen_at: Option<DateTime<Utc>>,
    alias: Option<String>,
}

#[derive(Serialize)]
struct LaunchResponse {
    ok: bool,
    audit_id: Uuid,
}

fn authenticate(headers: &HeaderMap) -> Result<Uuid, AppError> {
    let token = std::env::var("GLPI_INTEGRATION_TOKEN").unwrap_or_default();
    let tenant = std::env::var("GLPI_INTEGRATION_TENANT_ID").unwrap_or_default();
    authenticate_config(headers, &token, &tenant)
}

fn authenticate_config(
    headers: &HeaderMap,
    configured_token: &str,
    configured_tenant: &str,
) -> Result<Uuid, AppError> {
    let tenant_id = Uuid::parse_str(configured_tenant).map_err(|_| AppError::Unauthorized)?;
    let supplied = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or(AppError::Unauthorized)?;

    if configured_token.is_empty()
        || !token_matches(configured_token.as_bytes(), supplied.as_bytes())
    {
        return Err(AppError::Unauthorized);
    }

    if let Some(value) = headers.get("x-tenant-id") {
        let requested = value
            .to_str()
            .ok()
            .and_then(|value| Uuid::parse_str(value).ok())
            .ok_or(AppError::Unauthorized)?;
        if requested != tenant_id {
            return Err(AppError::Forbidden);
        }
    }
    Ok(tenant_id)
}

fn token_matches(expected: &[u8], supplied: &[u8]) -> bool {
    if expected.len() != supplied.len() {
        return false;
    }
    let mut difference = 0u8;
    for (expected_byte, supplied_byte) in expected.iter().zip(supplied) {
        difference |= expected_byte ^ supplied_byte;
    }
    difference == 0
}

async fn list_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(filter): Query<DeviceFilter>,
) -> Result<Json<Vec<IntegrationDevice>>, AppError> {
    let tenant_id = authenticate(&headers)?;
    let devices = sqlx::query_as::<_, IntegrationDevice>(
        r#"
        SELECT id, rustdesk_id, uuid, hostname, ip_address, online, last_seen_at, alias
        FROM devices
        WHERE tenant_id = $1
          AND deleted_at IS NULL
          AND ($2::text IS NULL OR hostname ILIKE '%' || $2 || '%'
                               OR rustdesk_id ILIKE '%' || $2 || '%'
                               OR alias ILIKE '%' || $2 || '%')
          AND ($3::boolean IS NULL OR online = $3)
        ORDER BY online DESC, last_seen_at DESC NULLS LAST
        "#,
    )
    .bind(tenant_id)
    .bind(filter.search)
    .bind(filter.online)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(devices))
}

async fn get_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<IntegrationDevice>, AppError> {
    let tenant_id = authenticate(&headers)?;
    let device = sqlx::query_as::<_, IntegrationDevice>(
        r#"
        SELECT id, rustdesk_id, uuid, hostname, ip_address, online, last_seen_at, alias
        FROM devices
        WHERE id = $1 AND tenant_id = $2 AND deleted_at IS NULL
        "#,
    )
    .bind(id)
    .bind(tenant_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    Ok(Json(device))
}

async fn register_launch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(device_id): Path<Uuid>,
) -> Result<Json<LaunchResponse>, AppError> {
    let tenant_id = authenticate(&headers)?;
    let audit_id = sqlx::query_scalar(
        r#"
        INSERT INTO connection_audit
            (tenant_id, device_id, target_rustdesk_id, target_uuid, status, launched_at)
        SELECT tenant_id, id, rustdesk_id, uuid, 'launched', now()
        FROM devices
        WHERE id = $1 AND tenant_id = $2 AND deleted_at IS NULL
        RETURNING id
        "#,
    )
    .bind(device_id)
    .bind(tenant_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;

    Ok(Json(LaunchResponse { ok: true, audit_id }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT: &str = "00000000-0000-4000-8000-000000000001";
    const OTHER_TENANT: &str = "00000000-0000-4000-8000-000000000002";

    fn headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        headers
    }

    #[test]
    fn valid_token_uses_configured_tenant() {
        assert_eq!(
            authenticate_config(&headers("test-key"), "test-key", TENANT).unwrap(),
            Uuid::parse_str(TENANT).unwrap()
        );
    }

    #[test]
    fn missing_invalid_and_disabled_credentials_are_rejected() {
        for result in [
            authenticate_config(&HeaderMap::new(), "test-key", TENANT),
            authenticate_config(&headers("wrongkey"), "test-key", TENANT),
            authenticate_config(&headers("test-key"), "", TENANT),
            authenticate_config(&headers("test-key"), "test-key", "invalid"),
        ] {
            assert!(matches!(result, Err(AppError::Unauthorized)));
        }
    }

    #[test]
    fn tenant_header_cannot_override_credentials() {
        let mut headers = headers("test-key");
        headers.insert("x-tenant-id", TENANT.parse().unwrap());
        assert!(authenticate_config(&headers, "test-key", TENANT).is_ok());
        headers.insert("x-tenant-id", OTHER_TENANT.parse().unwrap());
        assert!(matches!(
            authenticate_config(&headers, "test-key", TENANT),
            Err(AppError::Forbidden)
        ));
        headers.insert("x-tenant-id", "invalid".parse().unwrap());
        assert!(matches!(
            authenticate_config(&headers, "test-key", TENANT),
            Err(AppError::Unauthorized)
        ));
    }
}
