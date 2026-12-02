//! Auditoría inmutable por tenant.
//!
//! Cada registro incluye el hash del anterior del mismo tenant (cadena de hashes). La tabla
//! `audit_log` tiene triggers que impiden UPDATE/DELETE y el usuario de la aplicación no tiene
//! esos privilegios (db/migrations/0004_audit.sql). Un export diario a S3 con Object Lock
//! (modo compliance) da una segunda copia inalterable.

use crate::scoped::{TenantCtx, scoped};
use kl_core::{Result, UserId};
use sha2::{Digest, Sha256};
use sqlx::MySqlConnection;

/// Acciones sensibles auditadas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditAction {
    Login,
    LoginFailed,
    FacialLogin,
    SessionRevoked,
    ItemCancelled,
    ItemMoved,
    ServerChanged,
    TableChanged,
    GuestCountChanged,
    PaymentProcessed,
    PrebillCancelled,
    DiscountApplied,
    ShiftOpened,
    ShiftClosed,
    WasteRecorded,
    UserCreated,
    UserUpdated,
    UserStatusChanged,
    FaceEnrolled,
    FaceDeleted,
    ConsentChanged,
    MenuPriceChanged,
    StockChanged,
    DataExported,
    TenantSuspended,
    TenantReactivated,
    TenantDeleted,
    PlanChanged,
    ManagerOverride,
}

impl AuditAction {
    pub fn as_str(self) -> &'static str {
        use AuditAction::*;
        match self {
            Login => "auth.login",
            LoginFailed => "auth.login_failed",
            FacialLogin => "auth.facial_login",
            SessionRevoked => "auth.session_revoked",
            ItemCancelled => "order.item_cancelled",
            ItemMoved => "order.item_moved",
            ServerChanged => "order.server_changed",
            TableChanged => "order.table_changed",
            GuestCountChanged => "order.guest_count_changed",
            PaymentProcessed => "cashier.payment",
            PrebillCancelled => "cashier.prebill_cancelled",
            DiscountApplied => "cashier.discount",
            ShiftOpened => "cashier.shift_opened",
            ShiftClosed => "cashier.shift_closed",
            WasteRecorded => "inventory.waste",
            UserCreated => "users.created",
            UserUpdated => "users.updated",
            UserStatusChanged => "users.status_changed",
            FaceEnrolled => "biometric.enrolled",
            FaceDeleted => "biometric.deleted",
            ConsentChanged => "biometric.consent",
            MenuPriceChanged => "menu.price_changed",
            StockChanged => "menu.stock_changed",
            DataExported => "data.exported",
            TenantSuspended => "tenant.suspended",
            TenantReactivated => "tenant.reactivated",
            TenantDeleted => "tenant.deleted",
            PlanChanged => "tenant.plan_changed",
            ManagerOverride => "auth.manager_override",
        }
    }
}

/// Hash de un registro (formato estable; documentado para verificación externa).
#[allow(clippy::too_many_arguments)]
pub fn entry_hash(
    prev_hash: &str,
    tenant: &str,
    actor: Option<i64>,
    action: &str,
    entity: &str,
    entity_id: &str,
    details: &serde_json::Value,
    created_at: &str,
) -> String {
    let mut h = Sha256::new();
    for part in [
        prev_hash,
        tenant,
        &actor.map(|a| a.to_string()).unwrap_or_default(),
        action,
        entity,
        entity_id,
        &serde_json::to_string(details).unwrap_or_default(),
        created_at,
    ] {
        h.update(part.as_bytes());
        h.update([0x1f]);
    }
    hex::encode(h.finalize())
}

pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Registra una acción dentro de la transacción en curso.
#[allow(clippy::too_many_arguments)]
pub async fn record(
    tx: &mut MySqlConnection,
    ctx: &TenantCtx,
    actor: Option<UserId>,
    action: AuditAction,
    entity: &str,
    entity_id: impl ToString,
    details: serde_json::Value,
) -> Result<()> {
    // Serializa por tenant bloqueando la cabeza de la cadena (la app no tiene UPDATE sobre
    // audit_log, así que no puede bloquear sus filas).
    // `ON DUPLICATE KEY UPDATE` toma el candado exclusivo de inmediato. `INSERT IGNORE` tomaba
    // primero uno compartido y dos transacciones concurrentes se interbloqueaban (deadlock).
    scoped(
        ctx,
        "INSERT INTO audit_chain_heads (tenant_id, branch_id, last_hash) VALUES (:tenant, 0, ?) \
         ON DUPLICATE KEY UPDATE tenant_id = tenant_id",
    )?
    .bind(GENESIS_HASH)
    .execute(&mut *tx)
    .await?;
    let prev = scoped(
        ctx,
        "SELECT last_hash FROM audit_chain_heads WHERE tenant_id = :tenant FOR UPDATE",
    )?
    .fetch_one_json(&mut *tx)
    .await?
    .and_then(|r| r["last_hash"].as_str().map(str::to_string))
    .unwrap_or_else(|| GENESIS_HASH.to_string());

    let created_at = chrono::Utc::now()
        .format("%Y-%m-%d %H:%M:%S%.6f")
        .to_string();
    let entity_id = entity_id.to_string();
    let hash = entry_hash(
        &prev,
        &ctx.tenant_id().as_db(),
        actor.map(|a| a.0),
        action.as_str(),
        entity,
        &entity_id,
        &details,
        &created_at,
    );
    scoped(
        ctx,
        "INSERT INTO audit_log (tenant_id, branch_id, actor_user_id, action, entity, entity_id, details, \
         created_at, prev_hash, hash) VALUES (:tenant, :branch, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?
    .bind(actor.map(|a| a.0))
    .bind(action.as_str())
    .bind(entity)
    .bind(entity_id)
    .bind(details)
    .bind(created_at)
    .bind(prev)
    .bind(hash.as_str())
    .execute(&mut *tx)
    .await?;
    scoped(
        ctx,
        "UPDATE audit_chain_heads SET last_hash = ? WHERE tenant_id = :tenant",
    )?
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Verifica la cadena de un tenant (para soporte y para la prueba de integridad diaria).
pub fn verify_chain(rows: &[serde_json::Value], tenant: &str) -> std::result::Result<(), usize> {
    verify_segment(rows, tenant, GENESIS_HASH).map(|_| ())
}

/// Verifica un tramo de la cadena que empieza después de `start_prev` (exportación diaria: el
/// `start_prev` de un día debe ser el `last_hash` del día anterior). Devuelve el último hash.
pub fn verify_segment(
    rows: &[serde_json::Value],
    tenant: &str,
    start_prev: &str,
) -> std::result::Result<String, usize> {
    let mut prev = start_prev.to_string();
    for (i, r) in rows.iter().enumerate() {
        let details = match &r["details"] {
            serde_json::Value::String(s) => {
                serde_json::from_str(s).unwrap_or(serde_json::Value::Null)
            }
            v => v.clone(),
        };
        let expected = entry_hash(
            &prev,
            tenant,
            r["actor_user_id"].as_i64(),
            r["action"].as_str().unwrap_or(""),
            r["entity"].as_str().unwrap_or(""),
            r["entity_id"].as_str().unwrap_or(""),
            &details,
            r["created_at_raw"].as_str().unwrap_or(""),
        );
        if r["prev_hash"].as_str() != Some(prev.as_str())
            || r["hash"].as_str() != Some(expected.as_str())
        {
            return Err(i);
        }
        prev = expected;
    }
    Ok(prev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(prev: &str, action: &str, ts: &str) -> serde_json::Value {
        let d = json!({"x": 1});
        let h = entry_hash(prev, "t", Some(1), action, "order", "9", &d, ts);
        json!({"prev_hash": prev, "hash": h, "actor_user_id": 1, "action": action, "entity": "order",
               "entity_id": "9", "details": d, "created_at_raw": ts})
    }

    #[test]
    fn chain_verifies_and_detects_tampering() {
        let r1 = row(GENESIS_HASH, "a", "2026-01-01 00:00:00.000001");
        let r2 = row(
            r1["hash"].as_str().unwrap(),
            "b",
            "2026-01-01 00:00:01.000001",
        );
        let mut rows = vec![r1, r2];
        assert!(verify_chain(&rows, "t").is_ok());
        rows[0]["action"] = json!("forjado");
        assert_eq!(verify_chain(&rows, "t"), Err(0));
    }

    #[test]
    fn audit_sql_is_tenant_scoped() {
        // Garantiza que las consultas de auditoría pasan el guardián.
        assert!(
            crate::scoped::check_tenant_sql(
                "SELECT last_hash FROM audit_chain_heads WHERE tenant_id = :tenant FOR UPDATE"
            )
            .is_ok()
        );
    }
}
