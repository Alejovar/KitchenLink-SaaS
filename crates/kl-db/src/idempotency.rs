//! Idempotencia de operaciones que crean o cobran (comandas, pagos, turnos).
//!
//! La clave se inserta en `idempotency_keys` DENTRO de la misma transacción que la operación:
//! si la transacción confirma, la clave y los efectos quedan juntos; si falla, no queda nada.
//! Un duplicado concurrente se bloquea en el índice único hasta que la primera transacción
//! termina y entonces recibe la respuesta guardada.

use crate::scoped::{TenantCtx, scoped};
use kl_core::{AppError, Result};
use sha2::{Digest, Sha256};
use sqlx::MySqlConnection;

/// Respuesta guardada para repetir.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredResponse {
    pub status: u16,
    pub body: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IdemStart {
    /// Primera vez: continuar con la operación y llamar a [`finish`].
    Fresh,
    /// Ya se procesó: devolver esta respuesta (y hacer rollback de la transacción actual).
    Replay(StoredResponse),
}

/// Hash estable del cuerpo para detectar reutilización de la clave con otro contenido.
pub fn request_hash(endpoint: &str, body: &serde_json::Value) -> String {
    let mut h = Sha256::new();
    h.update(endpoint.as_bytes());
    h.update(b"\n");
    h.update(canonical_json(body).as_bytes());
    hex::encode(h.finalize())
}

/// JSON con llaves ordenadas (serde_json::Map es BTreeMap sin `preserve_order`).
fn canonical_json(v: &serde_json::Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// Valida formato de la clave (UUID o 16–64 caracteres seguros).
pub fn validate_key(key: &str) -> Result<()> {
    let ok = (16..=64).contains(&key.len())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(AppError::bad_request("Idempotency-Key inválida."))
    }
}

pub async fn begin(
    tx: &mut MySqlConnection,
    ctx: &TenantCtx,
    key: &str,
    endpoint: &'static str,
    hash: &str,
) -> Result<IdemStart> {
    validate_key(key)?;
    let ins = scoped(
        ctx,
        "INSERT INTO idempotency_keys (tenant_id, idem_key, endpoint, request_hash, status, created_at) \
         VALUES (:tenant, ?, ?, ?, 'IN_PROGRESS', UTC_TIMESTAMP())",
    )?
    .bind(key)
    .bind(endpoint)
    .bind(hash);
    match ins.execute(&mut *tx).await {
        Ok(_) => Ok(IdemStart::Fresh),
        Err(e) if e.code == "DUPLICATE" => {
            let row = scoped(
                ctx,
                "SELECT endpoint, request_hash, status, response_status, response_body \
                 FROM idempotency_keys WHERE tenant_id = :tenant AND idem_key = ?",
            )?
            .bind(key)
            .fetch_one_json(&mut *tx)
            .await?
            .ok_or_else(|| AppError::internal("clave de idempotencia desaparecida"))?;
            if row["request_hash"].as_str() != Some(hash)
                || row["endpoint"].as_str() != Some(endpoint)
            {
                return Err(AppError::new(
                    kl_core::ErrorKind::Conflict,
                    "IDEMPOTENCY_KEY_REUSED",
                    "La clave de operación ya se usó con otros datos.",
                ));
            }
            if row["status"].as_str() != Some("DONE") {
                return Err(AppError::conflict(
                    "IN_PROGRESS",
                    "La operación ya se está procesando.",
                ));
            }
            let status = row["response_status"].as_i64().unwrap_or(200) as u16;
            let body = match &row["response_body"] {
                serde_json::Value::String(s) => {
                    serde_json::from_str(s).unwrap_or(serde_json::Value::Null)
                }
                v => v.clone(),
            };
            Ok(IdemStart::Replay(StoredResponse { status, body }))
        }
        Err(e) => Err(e),
    }
}

pub async fn finish(
    tx: &mut MySqlConnection,
    ctx: &TenantCtx,
    key: &str,
    status: u16,
    body: &serde_json::Value,
) -> Result<()> {
    scoped(
        ctx,
        "UPDATE idempotency_keys SET status = 'DONE', response_status = ?, response_body = ? \
         WHERE tenant_id = :tenant AND idem_key = ?",
    )?
    .bind(status as i64)
    .bind(body.clone())
    .bind(key)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hash_is_order_independent() {
        let a = request_hash("send_order", &json!({"a":1,"b":[1,2]}));
        let b = request_hash("send_order", &json!({"b":[1,2],"a":1}));
        assert_eq!(a, b);
        assert_ne!(
            a,
            request_hash("process_payment", &json!({"a":1,"b":[1,2]}))
        );
    }

    #[test]
    fn key_validation() {
        assert!(validate_key("3f2b8c1e-8a5d-4c1f-9a7e-2b6d4e8f0a1c").is_ok());
        assert!(validate_key("short").is_err());
        assert!(validate_key("abc'; DROP TABLE x;--------").is_err());
    }
}
