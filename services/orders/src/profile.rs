//! Perfil operativo del mesero (`get_server_profile.php`).

use crate::AppState;
use kl_core::{AppError, Result, Role};
use kl_db::common::open_shift;
use kl_db::scoped;
use kl_http::{Reply, Req};
use serde_json::{Value, json};
use std::sync::Arc;

fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

pub async fn server_profile(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    if p.role != Role::Waiter {
        return Err(AppError::forbidden("Acceso no autorizado."));
    }
    let ctx = AppState::ctx(p);
    let (_, start) = open_shift(s.db.pool(), &ctx)
        .await?
        .ok_or_else(|| AppError::blocked("SHIFT_CLOSED", "No hay un turno abierto actualmente."))?;

    // El PHP filtraba por nombre del mesero (sales_history.server_name). Se conserva por
    // compatibilidad con el historial existente (no guarda server_id).
    let name = scoped(
        &ctx,
        "SELECT name FROM users WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(p.user_id.0)
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["name"].as_str().map(str::to_string))
    .unwrap_or_else(|| format!("Mesero #{}", p.user_id.0));

    let stats = scoped(
        &ctx,
        "SELECT COUNT(sh.sale_id) AS cuentas_cerradas, SUM(sh.grand_total) AS venta_total, \
                SUM(sh.tip_amount_card) AS propinas_tarjeta, SUM(sh.discount_amount) AS descuentos_aplicados, \
                AVG(sh.grand_total) AS ticket_promedio, SUM(sh.client_count) AS clientes_atendidos \
         FROM sales_history sh \
         WHERE sh.tenant_id = :tenant AND sh.branch_id = :branch AND sh.payment_time >= ? AND sh.server_name = ?",
    )?
    .bind(start.as_str())
    .bind(name.as_str())
    .fetch_one_json(s.db.pool())
    .await?
    .unwrap_or(Value::Null);
    let active = scoped(
        &ctx,
        "SELECT COUNT(*) AS mesas_abiertas FROM restaurant_tables \
         WHERE tenant_id = :tenant AND branch_id = :branch AND assigned_server_id = ? AND pre_bill_status = 'ACTIVE'",
    )?
    .bind(p.user_id.0)
    .fetch_one_json(s.db.pool())
    .await?
    .unwrap_or(Value::Null);

    Ok(Reply::ok(json!({
        "message": "Error al obtener perfil.",
        "server_name": html_escape(&name),
        "shift_start": start,
        "cuentas_cerradas": num(&stats["cuentas_cerradas"]) as i64,
        "venta_total": num(&stats["venta_total"]),
        "propinas_tarjeta": num(&stats["propinas_tarjeta"]),
        "descuentos_aplicados": num(&stats["descuentos_aplicados"]),
        "ticket_promedio": num(&stats["ticket_promedio"]),
        "clientes_atendidos": num(&stats["clientes_atendidos"]) as i64,
        "mesas_abiertas": num(&active["mesas_abiertas"]) as i64,
    })))
}

/// Equivalente a `htmlspecialchars` (el frontend inserta el nombre como HTML).
pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#039;")
}

#[cfg(test)]
mod tests {
    #[test]
    fn escape() {
        assert_eq!(
            super::html_escape("<b>Ana & 'Luis'</b>"),
            "&lt;b&gt;Ana &amp; &#039;Luis&#039;&lt;/b&gt;"
        );
    }
}
