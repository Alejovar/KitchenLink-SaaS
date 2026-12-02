//! Orden actual de una mesa (`get_current_order.php`, `get_active_order_id.php`).

use crate::AppState;
use kl_authz::Permission;
use kl_core::{AppError, Result};
use kl_db::common::{SHIFT_CLOSED_LONG, require_open_shift};
use kl_db::scoped;
use kl_http::{Reply, Req};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

pub async fn get_current_order(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::TablesRead)?;
    let ctx = AppState::ctx(p);
    let order_id = r
        .int("order_id")
        .filter(|o| *o > 0)
        .ok_or_else(|| AppError::bad_request("ID de orden no proporcionado o inválido."))?;
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;

    let order = scoped(
        &ctx,
        "SELECT o.total, rt.assigned_server_id FROM orders o \
         LEFT JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND o.order_id = ?",
    )?
    .bind(order_id)
    .fetch_one_json(s.db.pool())
    .await?;
    // RLS (el PHP no la aplicaba): el mesero solo ve órdenes de sus mesas.
    if let Some(o) = &order
        && let Some(owner) = o["assigned_server_id"].as_i64()
    {
        p.require_table_access(owner)?;
    }
    let total = order
        .as_ref()
        .and_then(|o| o["total"].as_str().and_then(|t| t.parse::<f64>().ok()))
        .unwrap_or(0.0);

    let rows = scoped(
        &ctx,
        "SELECT od.detail_id, od.product_id, p.name AS product_name, od.quantity, od.price_at_order, \
                od.special_notes, od.modifier_id, od.batch_timestamp, od.service_time, m.modifier_name \
         FROM order_details od \
         JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
         LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
         WHERE od.tenant_id = :tenant AND od.order_id = ? \
         ORDER BY od.service_time ASC, od.batch_timestamp ASC, od.detail_id ASC",
    )?
    .bind(order_id)
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(
        json!({"order_id": order_id, "total": total, "times": group_by_time(&rows)}),
    ))
}

/// Agrupa por tiempo de servicio con el formato que espera tpv.js.
pub fn group_by_time(rows: &[Value]) -> Vec<Value> {
    let mut by_time: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    for r in rows {
        let t = r["service_time"].as_i64().unwrap_or(1);
        let mut name = r["product_name"].as_str().unwrap_or_default().to_string();
        if let Some(m) = r["modifier_name"].as_str().filter(|m| !m.is_empty()) {
            name.push_str(&format!(" ({m})"));
        }
        by_time.entry(t).or_default().push(json!({
            "id": r["product_id"],
            "name": name,
            "price": r["price_at_order"].as_str().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0),
            "comment": r["special_notes"],
            "modifier_id": r["modifier_id"].as_i64().filter(|m| *m > 0),
            "batch_timestamp": r["batch_timestamp"],
        }));
    }
    by_time
        .into_iter()
        .map(|(t, items)| json!({"service_time": t, "items": items}))
        .collect()
}

pub async fn active_order_id(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::TablesRead)?;
    let ctx = AppState::ctx(p);
    let server_time = kl_core_now();
    let Some(n) = r.int("table_number").filter(|n| *n > 0) else {
        return Ok(Reply::raw(
            200,
            json!({"success": false, "order_id": null, "server_time": server_time, "message": "Error del servidor: Número de mesa inválido."}),
        ));
    };
    let row = scoped(
        &ctx,
        "SELECT o.order_id, rt.assigned_server_id FROM orders o \
         JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND rt.branch_id = :branch AND rt.table_number = ? AND o.status = 'PENDING' LIMIT 1",
    )?
    .bind(n)
    .fetch_one_json(s.db.pool())
    .await?;
    match row {
        Some(r) => {
            p.require_table_access(r["assigned_server_id"].as_i64().unwrap_or(0))?;
            Ok(Reply::raw(
                200,
                json!({"success": true, "order_id": r["order_id"], "server_time": server_time}),
            ))
        }
        None => Ok(Reply::raw(
            200,
            json!({"success": false, "order_id": null, "server_time": server_time}),
        )),
    }
}

fn kl_core_now() -> String {
    // El PHP devolvía hora local de CDMX; se devuelve UTC explícito (ver cambios-de-contrato.md).
    chrono_like_now()
}

fn chrono_like_now() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_utc(now)
}

/// Formatea epoch a `Y-m-d H:i:s` UTC sin dependencias.
pub fn format_utc(epoch: i64) -> String {
    let days = epoch.div_euclid(86_400);
    let secs = epoch.rem_euclid(86_400);
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    // Algoritmo civil_from_days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_items_by_service_time_with_modifier_in_name() {
        let rows = vec![
            json!({"service_time": 2, "product_name": "Nativos", "modifier_name": null, "product_id": 116,
                   "price_at_order": "219.00", "special_notes": "", "modifier_id": null, "batch_timestamp": "t"}),
            json!({"service_time": 1, "product_name": "México lindo", "modifier_name": "Picadillo", "product_id": 135,
                   "price_at_order": "116.00", "special_notes": "x", "modifier_id": 26, "batch_timestamp": "t"}),
        ];
        let g = group_by_time(&rows);
        assert_eq!(g[0]["service_time"], 1);
        assert_eq!(g[0]["items"][0]["name"], "México lindo (Picadillo)");
        assert_eq!(g[0]["items"][0]["price"], 116.0);
        assert_eq!(g[1]["items"][0]["modifier_id"], Value::Null);
    }

    #[test]
    fn utc_format() {
        assert_eq!(format_utc(0), "1970-01-01 00:00:00");
        assert_eq!(format_utc(1_764_547_200), "2025-12-01 00:00:00");
        assert_eq!(format_utc(951_782_400), "2000-02-29 00:00:00");
    }
}
