use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{mpsc::UnboundedSender, Mutex};
use uuid::Uuid;

pub type AgentTx = UnboundedSender<String>;

#[derive(Debug, Clone)]
pub struct RemoteTicket {
    pub tenant_id: Uuid,
    pub device_id: Option<Uuid>,
    pub target_rustdesk_id: String,
    pub target_uuid: String,
    pub user_id: Uuid,
    pub operator_name: String,
    pub source_ip: Option<String>,
    pub expires_at: Instant,
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    /// "{tenant_id}:{device_uuid}" → WebSocket sender (comandos para o agente)
    pub agents: Arc<Mutex<HashMap<String, AgentTx>>>,
    pub installer_build: Arc<Mutex<()>>,
    /// Single-use ephemeral tickets for `/ws/remote/ws?ticket=...`
    pub remote_tickets: Arc<Mutex<HashMap<String, RemoteTicket>>>,
    /// Ephemeral Easy-Access session passwords reported by QuickSupport (`"{tenant_id}:{rustdesk_id}"` → `(password, expires_at)`).
    pub qs_passwords: Arc<Mutex<HashMap<String, (String, Instant)>>>,
}

impl AppState {
    pub fn new(db: PgPool) -> Self {
        Self {
            db,
            agents: Arc::new(Mutex::new(HashMap::new())),
            installer_build: Arc::new(Mutex::new(())),
            remote_tickets: Arc::new(Mutex::new(HashMap::new())),
            qs_passwords: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

/// Chave composta usada no mapa de agentes para evitar colisão entre tenants.
pub fn agent_key(tenant_id: uuid::Uuid, device_uuid: &str) -> String {
    format!("{tenant_id}:{device_uuid}")
}
