//! Reglas de datos compartidas por varios servicios.

use crate::scoped::{TenantCtx, scoped};
use kl_core::{AppError, Result};
use sqlx::{Executor, MySql};

/// Turno de caja abierto en la sucursal (precondición de casi toda la operación).
/// Devuelve `(shift_id, start_time)`.
pub async fn open_shift<'e, E: Executor<'e, Database = MySql>>(
    ex: E,
    ctx: &TenantCtx,
) -> Result<Option<(i64, String)>> {
    let row = scoped(
        ctx,
        "SELECT shift_id, start_time FROM cash_shifts \
         WHERE tenant_id = :tenant AND branch_id = :branch AND status = 'OPEN' \
         ORDER BY start_time DESC LIMIT 1",
    )?
    .fetch_one_json(ex)
    .await?;
    Ok(row.map(|r| {
        (
            r["shift_id"].as_i64().unwrap_or(0),
            r["start_time"].as_str().unwrap_or_default().to_string(),
        )
    }))
}

/// Exige turno abierto; `message` replica el texto exacto del endpoint PHP equivalente.
pub async fn require_open_shift<'e, E: Executor<'e, Database = MySql>>(
    ex: E,
    ctx: &TenantCtx,
    message: &'static str,
) -> Result<()> {
    match open_shift(ex, ctx).await? {
        Some(_) => Ok(()),
        None => Err(AppError::blocked("SHIFT_CLOSED", message)),
    }
}

pub const SHIFT_CLOSED: &str = "El turno de caja está cerrado.";
pub const SHIFT_CLOSED_LONG: &str =
    "El turno de caja está cerrado. No se pueden procesar nuevas acciones.";
