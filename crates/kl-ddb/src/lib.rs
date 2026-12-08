//! Estado caliente en DynamoDB (CONVENTIONS §3, §4, §7).
//!
//! | Tabla (env)            | pk                                   | Uso |
//! |------------------------|--------------------------------------|-----|
//! | `KL_DDB_SESSIONS`      | `USER#{tenant}#{user}`               | sesión única (`session_version`) |
//! |                        | `OVR#{tenant}#{user}`                | autorización de gerente (TTL 5 min) |
//! |                        | `KIOSK#{sha256(token)}` / `KIOSKVER#{tenant}` | dispositivos checador (modo kiosco) |
//! |                        | `HOLD#{tenant}#{P|M}#{id}` / `HOLDER#{tenant}#{holder}` | apartados de stock 85 (TTL 15 min) |
//! | `KL_DDB_DIRECTORY`     | `SLUG#{slug}` / `TENANT#{id}`        | directorio de tenants (célula, estado, plan) |
//! | `KL_DDB_USAGE`         | `RL#{tenant}#{ventana}`              | rate limit por tenant (TTL) |
//! | `KL_DDB_CONNECTIONS`   | `{connectionId}` (GSI `topic-index`) | conexiones WebSocket (TTL) |
//! | `KL_DDB_LEADS`         | `QUOTE` + sk `{id}`                  | cotizaciones de equipo (TTL 1 año) |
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

    /// Contador genérico de ventana fija (`key` ya trae su prefijo, p. ej. `SIGNUP#ip#…`).
    /// A diferencia de [`check`](Self::check), falla CERRADO: si DynamoDB no responde se niega,
    /// porque se usa para proteger altas públicas (crean usuarios y datos).
    pub async fn hit(&self, key: &str, window_secs: i64, max: i64) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        let window = now / window_secs;
        let res = self
            .ddb
            .client
            .update_item()
            .table_name(&self.table)
            .key("pk", s(format!("{key}#{window}")))
            .update_expression("ADD hits :one SET expires_at = :ttl")
            .condition_expression("attribute_not_exists(hits) OR hits < :max")
            .expression_attribute_values(":one", n(1))
            .expression_attribute_values(":ttl", n((window + 2) * window_secs))
            .expression_attribute_values(":max", n(max))
            .send()
            .await;
        match res {
            Ok(_) => Ok(()),
            Err(e) => {
                let svc = e.into_service_error();
                if !svc.is_conditional_check_failed_exception() {
                    tracing::warn!(error = %svc, "contador no disponible (fail-closed)");
                }
                Err(AppError::too_many_requests())
            }
        }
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

/// Apartados de stock limitado (85): lo que un mesero ya metió a su comanda sin enviar.
///
/// Un ítem por producto/modificador con stock limitado (`HOLD#…`) guarda, en JSON, cuánto aparta
/// cada "titular" (mesero + mesa) y hasta cuándo. Las escrituras son condicionales sobre `ver`
/// (concurrencia optimista con reintento): dos meseros no pueden apartar la última pieza. Un
/// índice por titular (`HOLDER#…`) permite liberar todo lo suyo al enviar o al volver a entrar.
#[derive(Clone)]
pub struct Holds {
    ddb: Ddb,
    table: String,
}

pub const HOLD_TTL_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HoldKind {
    Product,
    Modifier,
}

impl HoldKind {
    fn tag(self) -> &'static str {
        match self {
            HoldKind::Product => "P",
            HoldKind::Modifier => "M",
        }
    }
    fn parse(t: &str) -> Option<Self> {
        match t {
            "P" => Some(HoldKind::Product),
            "M" => Some(HoldKind::Modifier),
            _ => None,
        }
    }
}

/// `{titular: [cantidad, vence_epoch]}`
type HoldMap = std::collections::BTreeMap<String, (i64, i64)>;

fn hold_map(item: Option<&HashMap<String, AttributeValue>>) -> (i64, HoldMap) {
    let Some(it) = item else {
        return (0, HoldMap::new());
    };
    let map = get_s(it, "h")
        .and_then(|j| serde_json::from_str::<HoldMap>(&j).ok())
        .unwrap_or_default();
    (get_n(it, "ver").unwrap_or(0), map)
}

/// Total apartado vigente, excluyendo a `except` si se indica.
pub fn held_total(map: &HoldMap, except: Option<&str>, now: i64) -> i64 {
    map.iter()
        .filter(|(k, (_, e))| *e > now && Some(k.as_str()) != except)
        .map(|(_, (q, _))| *q)
        .sum()
}

impl Holds {
    pub fn new(ddb: Ddb, table: String) -> Self {
        Self { ddb, table }
    }
    pub fn from_env(ddb: Ddb) -> Result<Self> {
        Ok(Self::new(ddb, env_table("KL_DDB_SESSIONS")?))
    }
    fn key(t: TenantId, kind: HoldKind, id: i64) -> String {
        format!("HOLD#{t}#{}#{id}", kind.tag())
    }

    async fn read(&self, t: TenantId, kind: HoldKind, id: i64) -> Result<(i64, HoldMap)> {
        let out = self
            .ddb
            .client
            .get_item()
            .table_name(&self.table)
            .key("pk", s(Self::key(t, kind, id)))
            .consistent_read(true)
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(hold_map(out.item()))
    }

    /// Cuánto tienen apartado los demás titulares (para validar al enviar).
    pub async fn held_by_others(
        &self,
        t: TenantId,
        kind: HoldKind,
        id: i64,
        holder: &str,
    ) -> Result<i64> {
        let (_, map) = self.read(t, kind, id).await?;
        Ok(held_total(
            &map,
            Some(holder),
            chrono::Utc::now().timestamp(),
        ))
    }

    /// Fija el apartado de `holder` en `desired` (0 = liberar), limitado a lo que queda:
    /// `stock - apartado por otros`. Devuelve lo concedido.
    pub async fn set(
        &self,
        t: TenantId,
        kind: HoldKind,
        id: i64,
        holder: &str,
        desired: i64,
        stock: i64,
    ) -> Result<i64> {
        for _ in 0..6 {
            let (ver, mut map) = self.read(t, kind, id).await?;
            let now = chrono::Utc::now().timestamp();
            map.retain(|_, (_, e)| *e > now);
            let others = held_total(&map, Some(holder), now);
            let granted = desired.min(stock - others).max(0);
            if granted > 0 {
                map.insert(holder.to_string(), (granted, now + HOLD_TTL_SECS));
            } else {
                map.remove(holder);
            }
            let expires = map.values().map(|(_, e)| *e).max().unwrap_or(now) + 60;
            let r = self
                .ddb
                .client
                .put_item()
                .table_name(&self.table)
                .item("pk", s(Self::key(t, kind, id)))
                .item(
                    "h",
                    s(serde_json::to_string(&map).unwrap_or_else(|_| "{}".into())),
                )
                .item("ver", n(ver + 1))
                .item("expires_at", n(expires))
                .condition_expression("attribute_not_exists(pk) OR ver = :v")
                .expression_attribute_values(":v", n(ver))
                .send()
                .await;
            match r {
                Ok(_) => {
                    self.index(t, kind, id, holder, granted > 0).await?;
                    return Ok(granted);
                }
                Err(e) => {
                    let svc = e.into_service_error();
                    if !svc.is_conditional_check_failed_exception() {
                        return Err(ddb_err(svc));
                    }
                    // Otro mesero escribió primero: se vuelve a leer y a calcular.
                }
            }
        }
        Err(AppError::conflict(
            "HOLD_BUSY",
            "Varios meseros están tomando este producto. Intenta de nuevo.",
        ))
    }

    async fn index(
        &self,
        t: TenantId,
        kind: HoldKind,
        id: i64,
        holder: &str,
        add: bool,
    ) -> Result<()> {
        let k = format!("{}#{id}", kind.tag());
        let now = chrono::Utc::now().timestamp();
        let req = self
            .ddb
            .client
            .update_item()
            .table_name(&self.table)
            .key("pk", s(format!("HOLDER#{t}#{holder}")));
        let req = if add {
            req.update_expression("ADD ks :k SET expires_at = :e")
                .expression_attribute_values(":e", n(now + HOLD_TTL_SECS + 60))
        } else {
            req.update_expression("DELETE ks :k")
        };
        req.expression_attribute_values(":k", AttributeValue::Ss(vec![k]))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(())
    }

    /// Lo que `holder` tiene apartado (según su índice).
    pub async fn of_holder(&self, t: TenantId, holder: &str) -> Result<Vec<(HoldKind, i64)>> {
        let out = self
            .ddb
            .client
            .get_item()
            .table_name(&self.table)
            .key("pk", s(format!("HOLDER#{t}#{holder}")))
            .consistent_read(true)
            .send()
            .await
            .map_err(ddb_err)?;
        let ks = out
            .item()
            .and_then(|i| i.get("ks"))
            .and_then(|v| v.as_ss().ok())
            .cloned()
            .unwrap_or_default();
        Ok(ks
            .iter()
            .filter_map(|k| {
                let (tag, id) = k.split_once('#')?;
                Some((HoldKind::parse(tag)?, id.parse().ok()?))
            })
            .collect())
    }

    /// Libera todo lo apartado por `holder` (al enviar la comanda o al volver a abrirla).
    pub async fn release_holder(&self, t: TenantId, holder: &str) -> Result<Vec<(HoldKind, i64)>> {
        let keys = self.of_holder(t, holder).await?;
        for &(kind, id) in &keys {
            // stock irrelevante al liberar (desired = 0).
            self.set(t, kind, id, holder, 0, 0).await?;
        }
        Ok(keys)
    }

    /// Apartado vigente total por producto/modificador (para mostrar "Quedan N").
    pub async fn totals(
        &self,
        t: TenantId,
        keys: &[(HoldKind, i64)],
    ) -> Result<HashMap<(HoldKind, i64), i64>> {
        let now = chrono::Utc::now().timestamp();
        let mut out = HashMap::new();
        for chunk in keys.chunks(100) {
            let mut ka = aws_sdk_dynamodb::types::KeysAndAttributes::builder();
            for &(kind, id) in chunk {
                ka = ka.keys(HashMap::from([(
                    "pk".to_string(),
                    s(Self::key(t, kind, id)),
                )]));
            }
            let mut req: HashMap<String, aws_sdk_dynamodb::types::KeysAndAttributes> =
                HashMap::from([(self.table.clone(), ka.build().map_err(ddb_err)?)]);
            for _ in 0..5 {
                let r = self
                    .ddb
                    .client
                    .batch_get_item()
                    .set_request_items(Some(req.clone()))
                    .send()
                    .await
                    .map_err(ddb_err)?;
                for it in r
                    .responses()
                    .and_then(|m| m.get(&self.table))
                    .into_iter()
                    .flatten()
                {
                    let Some(pk) = get_s(it, "pk") else { continue };
                    let mut parts = pk.rsplitn(3, '#');
                    let (Some(id), Some(tag)) = (parts.next(), parts.next()) else {
                        continue;
                    };
                    let (Some(kind), Ok(id)) = (HoldKind::parse(tag), id.parse::<i64>()) else {
                        continue;
                    };
                    let (_, map) = hold_map(Some(it));
                    out.insert((kind, id), held_total(&map, None, now));
                }
                match r.unprocessed_keys().filter(|m| !m.is_empty()) {
                    Some(rest) => req = rest.clone(),
                    None => break,
                }
            }
        }
        Ok(out)
    }
}

/// Dispositivos en modo kiosco (checador facial sin sesión de usuario). Tabla `sessions`.
///
/// El gerente activa un dispositivo y recibe un token aleatorio de 256 bits que se guarda solo en
/// ese navegador; aquí se guarda su SHA-256. El token solo identifica tenant y sucursal para el
/// checador: no da acceso a ninguna otra API. Caduca a los `ttl` segundos y se revoca en bloque
/// subiendo la versión del tenant (`KIOSKVER#`).
#[derive(Clone)]
pub struct Kiosks {
    ddb: Ddb,
    table: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KioskDevice {
    pub tenant_id: TenantId,
    pub branch_id: i64,
    pub label: String,
}

pub fn kiosk_hash(token: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(token.as_bytes()))
}

impl Kiosks {
    pub fn new(ddb: Ddb, table: String) -> Self {
        Self { ddb, table }
    }
    pub fn from_env(ddb: Ddb) -> Result<Self> {
        Ok(Self::new(ddb, env_table("KL_DDB_SESSIONS")?))
    }

    async fn version(&self, t: TenantId) -> Result<i64> {
        let out = self
            .ddb
            .client
            .get_item()
            .table_name(&self.table)
            .key("pk", s(format!("KIOSKVER#{t}")))
            .consistent_read(true)
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(out.item().and_then(|i| get_n(i, "ver")).unwrap_or(0))
    }

    /// Devuelve el token en claro (solo esta vez).
    pub async fn activate(
        &self,
        t: TenantId,
        branch_id: i64,
        by_user: i64,
        label: &str,
        ttl_secs: i64,
    ) -> Result<String> {
        let token = hex::encode(rand::random::<[u8; 32]>());
        let now = chrono::Utc::now().timestamp();
        self.ddb
            .client
            .put_item()
            .table_name(&self.table)
            .item("pk", s(format!("KIOSK#{}", kiosk_hash(&token))))
            .item("tenant_id", s(t.to_string()))
            .item("branch_id", n(branch_id))
            .item("ver", n(self.version(t).await?))
            .item("label", s(label))
            .item("created_by", n(by_user))
            .item("created_at", n(now))
            .item("expires_at", n(now + ttl_secs))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(token)
    }

    /// `None` si el token no existe, caducó o fue revocado.
    pub async fn resolve(&self, token: &str) -> Result<Option<KioskDevice>> {
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let out = self
            .ddb
            .client
            .get_item()
            .table_name(&self.table)
            .key("pk", s(format!("KIOSK#{}", kiosk_hash(token))))
            .consistent_read(true)
            .send()
            .await
            .map_err(ddb_err)?;
        let Some(it) = out.item() else {
            return Ok(None);
        };
        let now = chrono::Utc::now().timestamp();
        if get_n(it, "expires_at").unwrap_or(0) <= now {
            return Ok(None);
        }
        let Some(t) = get_s(it, "tenant_id").and_then(|x| x.parse::<TenantId>().ok()) else {
            return Ok(None);
        };
        if get_n(it, "ver").unwrap_or(-1) != self.version(t).await? {
            return Ok(None);
        }
        Ok(Some(KioskDevice {
            tenant_id: t,
            branch_id: get_n(it, "branch_id").unwrap_or(1),
            label: get_s(it, "label").unwrap_or_default(),
        }))
    }

    pub async fn deactivate(&self, token: &str) -> Result<()> {
        self.ddb
            .client
            .delete_item()
            .table_name(&self.table)
            .key("pk", s(format!("KIOSK#{}", kiosk_hash(token))))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(())
    }

    /// Invalida todos los kioscos del tenant.
    pub async fn revoke_all(&self, t: TenantId) -> Result<()> {
        self.ddb
            .client
            .update_item()
            .table_name(&self.table)
            .key("pk", s(format!("KIOSKVER#{t}")))
            .update_expression("ADD ver :one")
            .expression_attribute_values(":one", n(1))
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(())
    }
}

/// Solicitudes de cotización de equipo (tabla `leads`, pk `QUOTE`, sk = id ordenable por fecha).
/// El documento se guarda como JSON en `doc`; `status` y `note` los edita la consola.
#[derive(Clone)]
pub struct Leads {
    ddb: Ddb,
    table: String,
}

pub const LEADS_PK: &str = "QUOTE";
pub const LEADS_TTL_SECS: i64 = 365 * 86_400;

impl Leads {
    pub fn new(ddb: Ddb, table: String) -> Self {
        Self { ddb, table }
    }
    pub fn from_env(ddb: Ddb) -> Result<Self> {
        Ok(Self::new(ddb, env_table("KL_DDB_LEADS")?))
    }

    pub async fn put(&self, id: &str, status: &str, doc: &serde_json::Value) -> Result<()> {
        let ttl = chrono::Utc::now().timestamp() + LEADS_TTL_SECS;
        self.ddb
            .client
            .put_item()
            .table_name(&self.table)
            .item("pk", s(LEADS_PK))
            .item("sk", s(id))
            .item("status", s(status))
            .item("doc", s(doc.to_string()))
            .item("expires_at", n(ttl))
            .condition_expression("attribute_not_exists(sk)")
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(())
    }

    /// Las más recientes primero.
    pub async fn list(&self, limit: i32) -> Result<Vec<serde_json::Value>> {
        let out = self
            .ddb
            .client
            .query()
            .table_name(&self.table)
            .key_condition_expression("pk = :pk")
            .expression_attribute_values(":pk", s(LEADS_PK))
            .scan_index_forward(false)
            .limit(limit)
            .send()
            .await
            .map_err(ddb_err)?;
        Ok(out
            .items()
            .iter()
            .map(|it| {
                let mut v: serde_json::Value = get_s(it, "doc")
                    .and_then(|d| serde_json::from_str(&d).ok())
                    .unwrap_or_else(|| serde_json::json!({}));
                v["id"] = get_s(it, "sk").unwrap_or_default().into();
                v["status"] = get_s(it, "status").unwrap_or_default().into();
                v["note"] = get_s(it, "note").unwrap_or_default().into();
                v["updated_at"] = get_s(it, "updated_at").unwrap_or_default().into();
                v
            })
            .collect())
    }

    /// `false` si la cotización no existe.
    pub async fn set_status(&self, id: &str, status: &str, note: &str) -> Result<bool> {
        let res = self
            .ddb
            .client
            .update_item()
            .table_name(&self.table)
            .key("pk", s(LEADS_PK))
            .key("sk", s(id))
            .update_expression("SET #st = :st, note = :note, updated_at = :now")
            .condition_expression("attribute_exists(sk)")
            .expression_attribute_names("#st", "status")
            .expression_attribute_values(":st", s(status))
            .expression_attribute_values(":note", s(note))
            .expression_attribute_values(":now", s(chrono::Utc::now().to_rfc3339()))
            .send()
            .await;
        match res {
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
