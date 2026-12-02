//! Estado caliente en DynamoDB (CONVENTIONS §3, §4, §7).
//!
//! | Tabla (env)            | pk                                   | Uso |
//! |------------------------|--------------------------------------|-----|
//! | `KL_DDB_SESSIONS`      | `USER#{tenant}#{user}`               | sesión única (`session_version`) |
//! |                        | `OVR#{tenant}#{user}`                | autorización de gerente (TTL 5 min) |
//! | `KL_DDB_DIRECTORY`     | `SLUG#{slug}` / `TENANT#{id}`        | directorio de tenants (célula, estado, plan) |
//! | `KL_DDB_USAGE`         | `RL#{tenant}#{ventana}`              | rate limit por tenant (TTL) |
//! | `KL_DDB_CONNECTIONS`   | `{connectionId}` (GSI `topic-index`) | conexiones WebSocket (TTL) |
//!
//! En local se usa DynamoDB Local con `AWS_ENDPOINT_URL=http://127.0.0.1:38000`.

use aws_sdk_dynamodb::Client;
use aws_sdk_dynamodb::types::AttributeValue;
use kl_core::{AppError, Plan, Result, TenantId, UserId};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn ddb_err<E: std::fmt::Display>(e: E) -> AppError {
    AppError::internal(format!("dynamodb: {e}"))
}

fn env_table(var: &str) -> Result<String> {
    std::env::var(var).map_err(|_| AppError::internal(format!("falta {var}")))
}

fn s(v: impl Into<String>) -> AttributeValue {
    AttributeValue::S(v.into())
}
fn n(v: i64) -> AttributeValue {
    AttributeValue::N(v.to_string())
}
fn get_s(item: &HashMap<String, AttributeValue>, k: &str) -> Option<String> {
    item.get(k).and_then(|v| v.as_s().ok()).cloned()
}
fn get_n(item: &HashMap<String, AttributeValue>, k: &str) -> Option<i64> {
    item.get(k)
        .and_then(|v| v.as_n().ok())
        .and_then(|x| x.parse().ok())
}

/// Cliente compartido.
#[derive(Clone)]
pub struct Ddb {
    pub client: Client,
}

impl Ddb {
    pub async fn from_env() -> Self {
        let conf = aws_config::load_from_env().await;
        Self {
            client: Client::new(&conf),
        }
    }
}

// ───────────────────────────── Sesión única ─────────────────────────────

pub struct Sessions {
    ddb: Ddb,
    table: String,
}

impl Sessions {
    pub fn new(ddb: Ddb, table: String) -> Self {
        Self { ddb, table }
    }
    pub fn from_env(ddb: Ddb) -> Result<Self> {
        Ok(Self::new(ddb, env_table("KL_DDB_SESSIONS")?))
    }

    fn pk(t: TenantId, u: UserId) -> String {
        format!("USER#{t}#{}", u.0)
    }

    /// Versión actual (0 si nunca inició sesión).
    pub async fn current(&self, t: TenantId, u: UserId) -> Result<i64> {
        let out = self
            .ddb
            .client
            .get_item()
            .table_name(&self.table)
            .key("pk", s(Self::pk(t, u)))
            .consistent_read(true)
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(out
            .item()
            .and_then(|i| get_n(i, "session_version"))
            .unwrap_or(0))
    }

    /// Nuevo inicio de sesión: incrementa atómicamente e invalida las sesiones anteriores.
    pub async fn bump(&self, t: TenantId, u: UserId) -> Result<i64> {
        let out = self
            .ddb
            .client
            .update_item()
            .table_name(&self.table)
            .key("pk", s(Self::pk(t, u)))
            .update_expression("ADD session_version :one SET updated_at = :now")
            .expression_attribute_values(":one", n(1))
            .expression_attribute_values(":now", s(chrono::Utc::now().to_rfc3339()))
            .return_values(aws_sdk_dynamodb::types::ReturnValue::UpdatedNew)
            .send()
            .await
            .map_err(ddb_err)?;
        out.attributes()
            .and_then(|a| get_n(a, "session_version"))
            .ok_or_else(|| AppError::internal("bump sin versión"))
    }

    /// Cierra sesión en todos los dispositivos (incrementa sin emitir token).
    pub async fn revoke(&self, t: TenantId, u: UserId) -> Result<()> {
        self.bump(t, u).await.map(|_| ())
    }

    /// Autorización temporal de gerente para un mesero (verify_manager).
    pub async fn grant_override(
        &self,
        t: TenantId,
        waiter: UserId,
        manager: UserId,
        ttl_secs: i64,
    ) -> Result<i64> {
        let exp = chrono::Utc::now().timestamp() + ttl_secs;
        self.ddb
            .client
            .put_item()
            .table_name(&self.table)
            .item("pk", s(format!("OVR#{t}#{}", waiter.0)))
            .item("manager_id", n(manager.0))
            .item("expires_at", n(exp))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(exp)
    }

    /// Devuelve el gerente que autorizó, si la autorización sigue vigente.
    pub async fn active_override(&self, t: TenantId, waiter: UserId) -> Result<Option<i64>> {
        let out = self
            .ddb
            .client
            .get_item()
            .table_name(&self.table)
            .key("pk", s(format!("OVR#{t}#{}", waiter.0)))
            .consistent_read(true)
            .send()
            .await
            .map_err(ddb_err)?;
        let now = chrono::Utc::now().timestamp();
        Ok(out.item().and_then(|i| {
            let exp = get_n(i, "expires_at")?;
            (exp > now).then(|| get_n(i, "manager_id")).flatten()
        }))
    }
}

// ─────────────────────────── Directorio de tenants ───────────────────────────

impl Sessions {
    /// Nonce de un solo uso para el login facial vía Cognito CUSTOM_AUTH (TTL corto).
    pub async fn put_face_nonce(&self, username: &str, nonce: &str, ttl_secs: i64) -> Result<()> {
        let exp = chrono::Utc::now().timestamp() + ttl_secs;
        self.ddb
            .client
            .put_item()
            .table_name(&self.table)
            .item("pk", s(format!("FACE#{username}#{nonce}")))
            .item("expires_at", n(exp))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(())
    }

    /// Consume el nonce (borrado condicional: solo una vez y sin expirar).
    pub async fn consume_face_nonce(&self, username: &str, nonce: &str) -> Result<bool> {
        let now = chrono::Utc::now().timestamp();
        let r = self
            .ddb
            .client
            .delete_item()
            .table_name(&self.table)
            .key("pk", s(format!("FACE#{username}#{nonce}")))
            .condition_expression("attribute_exists(pk) AND expires_at > :now")
            .expression_attribute_values(":now", n(now))
            .send()
            .await;
        match r {
            Ok(_) => Ok(true),
            Err(e) => {
                let svc = e.into_service_error();
                if svc.is_conditional_check_failed_exception() {
                    Ok(false)
                } else {
                    Err(ddb_err(svc))
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TenantEntry {
    pub tenant_id: TenantId,
    pub slug: String,
    pub cell: String,
    pub status: String,
    pub plan: Plan,
}

impl TenantEntry {
    /// Estados en los que se permite operar (GRACE = pago vencido dentro del periodo de gracia).
    pub fn is_operational(&self) -> bool {
        matches!(self.status.as_str(), "ACTIVE" | "GRACE")
    }
}

/// Directorio con caché en memoria (por contenedor Lambda) de 60 s.
pub struct Directory {
    ddb: Ddb,
    table: String,
    cache: Mutex<HashMap<String, (Instant, Option<TenantEntry>)>>,
    ttl: Duration,
}

impl Directory {
    pub fn new(ddb: Ddb, table: String) -> Self {
        Self {
            ddb,
            table,
            cache: Mutex::new(HashMap::new()),
            ttl: Duration::from_secs(60),
        }
    }
    pub fn from_env(ddb: Ddb) -> Result<Self> {
        Ok(Self::new(ddb, env_table("KL_DDB_DIRECTORY")?))
    }

    async fn get(&self, pk: String) -> Result<Option<TenantEntry>> {
        if let Some((at, v)) = self.cache.lock().unwrap().get(&pk)
            && at.elapsed() < self.ttl
        {
            return Ok(v.clone());
        }
        let out = self
            .ddb
            .client
            .get_item()
            .table_name(&self.table)
            .key("pk", s(pk.clone()))
            .send()
            .await
            .map_err(ddb_err)?;
        let entry = out.item().and_then(|i| {
            let tenant_id = get_s(i, "tenant_id")
                .or_else(|| pk.strip_prefix("TENANT#").map(str::to_string))?
                .parse()
                .ok()?;
            Some(TenantEntry {
                tenant_id,
                slug: get_s(i, "slug")
                    .or_else(|| pk.strip_prefix("SLUG#").map(str::to_string))
                    .unwrap_or_default(),
                cell: get_s(i, "cell").unwrap_or_else(|| "c1".into()),
                status: get_s(i, "status").unwrap_or_else(|| "ACTIVE".into()),
                plan: get_s(i, "plan")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(Plan::Trial),
            })
        });
        self.cache
            .lock()
            .unwrap()
            .insert(pk, (Instant::now(), entry.clone()));
        Ok(entry)
    }

    pub async fn by_slug(&self, slug: &str) -> Result<Option<TenantEntry>> {
        self.get(format!("SLUG#{}", slug.to_ascii_lowercase()))
            .await
    }

    pub async fn by_id(&self, id: TenantId) -> Result<Option<TenantEntry>> {
        self.get(format!("TENANT#{id}")).await
    }

    /// Alta/actualización (provisioning, cambios de estado y plan). Escribe ambas llaves.
    pub async fn put(&self, e: &TenantEntry) -> Result<()> {
        for (pk, extra) in [
            (
                format!("SLUG#{}", e.slug),
                ("tenant_id", e.tenant_id.to_string()),
            ),
            (format!("TENANT#{}", e.tenant_id), ("slug", e.slug.clone())),
        ] {
            self.ddb
                .client
                .put_item()
                .table_name(&self.table)
                .item("pk", s(pk.clone()))
                .item(extra.0, s(extra.1))
                .item("cell", s(e.cell.clone()))
                .item("status", s(e.status.clone()))
                .item("plan", s(e.plan.as_str()))
                .send()
                .await
                .map_err(ddb_err)?;
            self.cache.lock().unwrap().remove(&pk);
        }
        Ok(())
    }

    pub async fn delete(&self, e: &TenantEntry) -> Result<()> {
        for pk in [
            format!("SLUG#{}", e.slug),
            format!("TENANT#{}", e.tenant_id),
        ] {
            self.ddb
                .client
                .delete_item()
                .table_name(&self.table)
                .key("pk", s(pk))
                .send()
                .await
                .map_err(ddb_err)?;
        }
        Ok(())
    }
}

// ───────────────────────────── Rate limit por tenant ─────────────────────────────

/// Ventana fija de 10 s por tenant. Límite = `rps * 10` (+ ráfaga). Una escritura por petición.
pub struct RateLimiter {
    ddb: Ddb,
    table: String,
}

pub const RL_WINDOW_SECS: i64 = 10;

/// Llave de ventana (separada para poder probarla).
pub fn rl_key(t: TenantId, now_epoch: i64) -> (String, i64) {
    let window = now_epoch / RL_WINDOW_SECS;
    (format!("RL#{t}#{window}"), (window + 2) * RL_WINDOW_SECS)
}

impl RateLimiter {
    pub fn new(ddb: Ddb, table: String) -> Self {
        Self { ddb, table }
    }
    pub fn from_env(ddb: Ddb) -> Result<Self> {
        Ok(Self::new(ddb, env_table("KL_DDB_USAGE")?))
    }

    /// `Ok(())` si se permite; `TooManyRequests` si se excedió.
    pub async fn check(&self, t: TenantId, plan: Plan) -> Result<()> {
        let lim = plan.limits();
        let max = (lim.rps as i64) * RL_WINDOW_SECS + lim.burst as i64;
        let (pk, ttl) = rl_key(t, chrono::Utc::now().timestamp());
        let res = self
            .ddb
            .client
            .update_item()
            .table_name(&self.table)
            .key("pk", s(pk))
            .update_expression("ADD hits :one SET expires_at = :ttl")
            .condition_expression("attribute_not_exists(hits) OR hits < :max")
            .expression_attribute_values(":one", n(1))
            .expression_attribute_values(":ttl", n(ttl))
            .expression_attribute_values(":max", n(max))
            .send()
            .await;
        match res {
            Ok(_) => Ok(()),
            Err(e) => {
                let svc = e.into_service_error();
                if svc.is_conditional_check_failed_exception() {
                    Err(AppError::too_many_requests())
                } else {
                    // Si DynamoDB falla, no se bloquea la operación del restaurante (fail-open)
                    // pero se registra para alarma.
                    tracing::warn!(error = %svc, "rate limiter no disponible (fail-open)");
                    Ok(())
                }
            }
        }
    }
}

// ───────────────────────────── Conexiones WebSocket ─────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Connection {
    pub connection_id: String,
    pub topic: String,
    pub tenant_id: String,
    pub user_id: i64,
}

pub struct Connections {
    ddb: Ddb,
    table: String,
}

/// TTL de una conexión (API Gateway WebSocket cierra conexiones a las 2 h).
pub const CONNECTION_TTL_SECS: i64 = 2 * 3600 + 300;

impl Connections {
    pub fn new(ddb: Ddb, table: String) -> Self {
        Self { ddb, table }
    }
    pub fn from_env(ddb: Ddb) -> Result<Self> {
        Ok(Self::new(ddb, env_table("KL_DDB_CONNECTIONS")?))
    }

    /// Registra la conexión en $connect (sin topic aún).
    pub async fn register(
        &self,
        conn_id: &str,
        tenant: &str,
        branch: i32,
        user: i64,
        role: &str,
    ) -> Result<()> {
        let exp = chrono::Utc::now().timestamp() + CONNECTION_TTL_SECS;
        self.ddb
            .client
            .put_item()
            .table_name(&self.table)
            .item("pk", s(conn_id))
            .item("tenant_id", s(tenant))
            .item("branch_id", n(branch as i64))
            .item("user_id", n(user))
            .item("role", s(role))
            .item("expires_at", n(exp))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(())
    }

    /// Datos registrados en $connect.
    pub async fn meta(&self, conn_id: &str) -> Result<Option<HashMap<String, AttributeValue>>> {
        let out = self
            .ddb
            .client
            .get_item()
            .table_name(&self.table)
            .key("pk", s(conn_id))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(out.item().cloned())
    }

    /// Suscribe la conexión a un topic: un ítem por (conexión, topic) con pk `conn#topic`.
    pub async fn subscribe(
        &self,
        conn_id: &str,
        topic: &str,
        tenant: &str,
        user: i64,
    ) -> Result<()> {
        let exp = chrono::Utc::now().timestamp() + CONNECTION_TTL_SECS;
        self.ddb
            .client
            .put_item()
            .table_name(&self.table)
            .item("pk", s(format!("{conn_id}#{topic}")))
            .item("connection_id", s(conn_id))
            .item("topic", s(topic))
            .item("tenant_id", s(tenant))
            .item("user_id", n(user))
            .item("expires_at", n(exp))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(())
    }

    /// Conexiones suscritas a un topic (GSI `topic-index`).
    pub async fn by_topic(&self, topic: &str) -> Result<Vec<Connection>> {
        let mut out = Vec::new();
        let mut start: Option<HashMap<String, AttributeValue>> = None;
        loop {
            let res = self
                .ddb
                .client
                .query()
                .table_name(&self.table)
                .index_name("topic-index")
                .key_condition_expression("topic = :t")
                .expression_attribute_values(":t", s(topic))
                .set_exclusive_start_key(start.take())
                .send()
                .await
                .map_err(ddb_err)?;
            let now = chrono::Utc::now().timestamp();
            for i in res.items() {
                if get_n(i, "expires_at").unwrap_or(0) < now {
                    continue; // TTL de DynamoDB no es inmediato
                }
                out.push(Connection {
                    connection_id: get_s(i, "connection_id").unwrap_or_default(),
                    topic: topic.to_string(),
                    tenant_id: get_s(i, "tenant_id").unwrap_or_default(),
                    user_id: get_n(i, "user_id").unwrap_or(0),
                });
            }
            match res.last_evaluated_key() {
                Some(k) if !k.is_empty() => start = Some(k.clone()),
                _ => break,
            }
        }
        Ok(out)
    }

    /// Elimina la conexión y sus suscripciones ($disconnect o 410 GoneException).
    pub async fn remove(&self, conn_id: &str, topics: &[String]) -> Result<()> {
        let mut keys = vec![conn_id.to_string()];
        keys.extend(topics.iter().map(|t| format!("{conn_id}#{t}")));
        for k in keys {
            self.ddb
                .client
                .delete_item()
                .table_name(&self.table)
                .key("pk", s(k))
                .send()
                .await
                .map_err(ddb_err)?;
        }
        Ok(())
    }

    /// Topics registrados para una conexión (se guardan en el ítem principal).
    pub async fn add_topic_to_meta(&self, conn_id: &str, topic: &str) -> Result<()> {
        self.ddb
            .client
            .update_item()
            .table_name(&self.table)
            .key("pk", s(conn_id))
            .update_expression("ADD topics :t")
            .expression_attribute_values(":t", AttributeValue::Ss(vec![topic.to_string()]))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(())
    }
}

/// Topics guardados en el ítem principal.
pub fn meta_topics(meta: &HashMap<String, AttributeValue>) -> Vec<String> {
    meta.get("topics")
        .and_then(|v| v.as_ss().ok())
        .cloned()
        .unwrap_or_default()
}

pub fn meta_str(meta: &HashMap<String, AttributeValue>, k: &str) -> Option<String> {
    get_s(meta, k)
}

pub fn meta_num(meta: &HashMap<String, AttributeValue>, k: &str) -> Option<i64> {
    get_n(meta, k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_window_key() {
        let t: TenantId = "6f1c2b9e-1111-4222-8333-944455556666".parse().unwrap();
        let (k1, ttl1) = rl_key(t, 1_000_005);
        let (k2, _) = rl_key(t, 1_000_009);
        let (k3, _) = rl_key(t, 1_000_010);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
        assert!(ttl1 > 1_000_009);
    }

    #[test]
    fn operational_states() {
        let mut e = TenantEntry {
            tenant_id: TenantId::generate(),
            slug: "x".into(),
            cell: "c1".into(),
            status: "ACTIVE".into(),
            plan: Plan::Pro,
        };
        assert!(e.is_operational());
        e.status = "GRACE".into();
        assert!(e.is_operational());
        e.status = "SUSPENDED".into();
        assert!(!e.is_operational());
    }
}
