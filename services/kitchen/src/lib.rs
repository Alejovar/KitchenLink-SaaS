//! Servicio `kitchen`: estaciones de producción (cocina y barra).
//!
//! Cambios respecto al PHP (contrato JSON igual):
//! - El área sale del rol (cocina→COCINA, barra→BARRA); el PHP de `update_item_status` no
//!   validaba ni el rol ni el área: cualquier usuario podía marcar cualquier ítem.
//! - Transiciones válidas (`ItemStatus::station_can_transition`): no se puede regresar de LISTO.
//! - LISTO + historial en una sola transacción InnoDB (antes MyISAM, no atómico).
//! - Publica `item.status_changed` al mesero dueño (tiempo real).

use kl_authz::Permission;
use kl_core::{AppError, EventType, ItemStatus, PreparationArea, Result};
use kl_db::{Db, TenantCtx, scoped};
use kl_events::Publisher;
use kl_http::{Reply, Req, Router, opts};
use serde_json::json;
use std::sync::Arc;

pub struct AppState {
    pub db: Db,
    pub events: Arc<Publisher>,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("kitchen", state)
        .get(
            "/v1/kitchen/orders",
            opts()
                .alias("/src/api/kitchen/get_kitchen_orders.php")
                .alias("/src/api/bar/get_bar_orders.php"),
            orders,
        )
        .post(
            "/v1/kitchen/items/{detail_id}/status",
            opts()
                .alias("/src/api/kitchen/update_item_status.php")
                .alias("/src/api/bar/update_item_status.php"),
            update_status,
        )
        .get(
            "/v1/kitchen/history",
            opts()
                .alias("/src/api/kitchen/get_kitchen_history.php")
                .alias("/src/api/bar/get_bar_history.php"),
            history,
        )
        .get("/v1/kitchen/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

/// Área pedida: por ruta legada de barra, por query `area`, o la del rol.
fn requested_area(r: &Req) -> Option<PreparationArea> {
    if r.path.starts_with("/src/api/bar/") {
        return Some(PreparationArea::Barra);
    }
    r.str("area")
        .and_then(|a| a.to_ascii_uppercase().parse().ok())
}

fn server_time_utc(fmt_bar: bool) -> String {
    // El PHP de cocina usaba 'Y-m-d H-i:s' y el de barra 'Y-m-d H-i-s' (formatos con guiones por
    // error). El JS solo lo usa para calcular tiempos transcurridos con Date.parse; se devuelve
    // ISO-8601 correcto y se documenta en cambios-de-contrato.md.
    let _ = fmt_bar;
    chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub async fn orders(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::StationOperate)
        .map_err(|_| AppError::forbidden("Acceso no autorizado."))?;
    let area = p.station_area(requested_area(&r))?;
    let ctx = TenantCtx::from_principal(p);
    let rows = scoped(
        &ctx,
        "SELECT od.detail_id, od.order_id, p.name AS product_name, m.modifier_name, od.quantity, \
                od.special_notes, od.item_status, od.batch_timestamp AS added_at, od.service_time, \
                o.order_time, rt.table_number, u.id AS server_id, u.name AS server_name \
         FROM order_details od \
         JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
         JOIN orders o ON od.order_id = o.order_id AND o.tenant_id = :tenant \
         JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
         JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
         LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
         WHERE od.tenant_id = :tenant AND od.branch_id = :branch AND od.preparation_area = ? \
           AND od.item_status IN ('PENDIENTE', 'EN_PREPARACION') AND od.is_cancelled = 0 \
         ORDER BY od.batch_timestamp ASC, od.service_time ASC, od.detail_id ASC",
    )?
    .bind(area.as_db())
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(
        json!({"production_items": rows, "server_time": server_time_utc(area == PreparationArea::Barra)}),
    ))
}

pub async fn update_status(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::StationOperate)
        .map_err(|_| AppError::unauthorized("Acceso no autorizado."))?;
    let ctx = TenantCtx::from_principal(p);
    let detail_id = r.int("detail_id").filter(|d| *d > 0);
    let new_status = r.str("new_status");
    let (Some(detail_id), Some(new_status)) = (detail_id, new_status) else {
        return Err(AppError::bad_request("Faltan parámetros."));
    };
    let to: ItemStatus = new_status
        .parse()
        .map_err(|_| AppError::bad_request("Estado no válido."))?;
    if !matches!(to, ItemStatus::EnPreparacion | ItemStatus::Listo) {
        return Err(AppError::bad_request("Estado no válido."));
    }

    let mut tx = s.db.begin().await?;
    let item = scoped(
        &ctx,
        "SELECT od.item_status, od.preparation_area, od.is_cancelled, od.order_id, o.server_id, rt.table_number \
         FROM order_details od \
         JOIN orders o ON o.order_id = od.order_id AND o.tenant_id = :tenant \
         LEFT JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant \
         WHERE od.tenant_id = :tenant AND od.detail_id = ? FOR UPDATE",
    )?
    .bind(detail_id)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("No se encontró el ítem."))?;

    let area: PreparationArea = item["preparation_area"]
        .as_str()
        .unwrap_or("COCINA")
        .parse()?;
    // Cocina solo opera ítems de cocina; barra solo de barra; el gerente ambos.
    p.station_area(Some(area))
        .map_err(|_| AppError::forbidden("Este ítem pertenece a otra estación."))?;
    if item["is_cancelled"].as_i64() == Some(1) {
        return Err(AppError::conflict(
            "ITEM_CANCELLED",
            "El ítem fue cancelado.",
        ));
    }
    let from: ItemStatus = item["item_status"]
        .as_str()
        .unwrap_or("PENDIENTE")
        .parse()?;
    if !from.station_can_transition(to) {
        return Err(AppError::conflict(
            "INVALID_TRANSITION",
            format!("No se puede cambiar de {} a {}.", from.as_db(), to.as_db()),
        ));
    }
    if from == to {
        return Ok(Reply::message("Estado actualizado con éxito."));
    }

    let message = if to == ItemStatus::Listo {
        // Historial de producción (mismo contenido que el PHP) dentro de la transacción.
        let hist_sql: &'static str = match area {
            PreparationArea::Cocina => {
                "INSERT INTO kitchen_production_history (tenant_id, branch_id, original_detail_id, order_id, table_number, \
                    batch_timestamp, service_time, server_name, product_name, modifier_name, quantity, special_notes, timestamp_added) \
                 SELECT :tenant, :branch, od.detail_id, od.order_id, rt.table_number, od.batch_timestamp, od.service_time, \
                    u.name, p.name, m.modifier_name, od.quantity, od.special_notes, od.added_at \
                 FROM order_details od \
                 JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
                 JOIN orders o ON od.order_id = o.order_id AND o.tenant_id = :tenant \
                 JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
                 JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
                 LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
                 WHERE od.tenant_id = :tenant AND od.detail_id = ?"
            }
            PreparationArea::Barra => {
                "INSERT INTO bar_production_history (tenant_id, branch_id, original_detail_id, order_id, table_number, \
                    batch_timestamp, service_time, server_name, product_name, modifier_name, quantity, special_notes, timestamp_added) \
                 SELECT :tenant, :branch, od.detail_id, od.order_id, rt.table_number, od.batch_timestamp, od.service_time, \
                    u.name, p.name, m.modifier_name, od.quantity, od.special_notes, od.added_at \
                 FROM order_details od \
                 JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
                 JOIN orders o ON od.order_id = o.order_id AND o.tenant_id = :tenant \
                 JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
                 JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
                 LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
                 WHERE od.tenant_id = :tenant AND od.detail_id = ?"
            }
        };
        scoped(&ctx, hist_sql)?
            .bind(detail_id)
            .execute(&mut *tx)
            .await?;
        scoped(
            &ctx,
            "UPDATE order_details SET item_status = 'LISTO', completed_at = NOW() WHERE tenant_id = :tenant AND detail_id = ?",
        )?
        .bind(detail_id)
        .execute(&mut *tx)
        .await?;
        "Ítem finalizado y guardado en historial."
    } else {
        scoped(
            &ctx,
            "UPDATE order_details SET item_status = ? WHERE tenant_id = :tenant AND detail_id = ?",
        )?
        .bind(to.as_db())
        .bind(detail_id)
        .execute(&mut *tx)
        .await?;
        "Estado actualizado con éxito."
    };
    let ev = kl_events::stage(
        &mut tx,
        &ctx,
        EventType::ItemStatusChanged,
        Some(p.user_id),
        json!({"detail_id": detail_id, "order_id": item["order_id"], "status": to.as_db(),
               "server_id": item["server_id"], "table_number": item["table_number"], "areas": [area.as_db()]}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::message(message))
}

/// Valida fecha `YYYY-MM-DD` (mismo patrón que el PHP).
pub fn parse_date(s: &str) -> Option<chrono::NaiveDate> {
    if s.len() != 10 {
        return None;
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

pub async fn history(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::StationOperate)?;
    let area = p.station_area(requested_area(&r))?;
    let ctx = TenantCtx::from_principal(p);
    let date = match r.str("date") {
        Some(d) => {
            parse_date(&d).ok_or_else(|| AppError::bad_request("Formato de fecha no válido."))?
        }
        None => chrono::Utc::now().date_naive(),
    };
    let next = date.succ_opt().unwrap_or(date);
    // Rango en lugar de DATE(col) = ? para usar el índice (tenant, branch, timestamp_completed).
    let sql: &'static str = match area {
        PreparationArea::Cocina => {
            "SELECT h.order_id, h.table_number, h.server_name, h.batch_timestamp AS added_at, h.timestamp_added AS order_time, \
                    h.service_time, h.product_name, h.modifier_name, h.quantity, h.special_notes, 'LISTO' AS item_status, \
                    h.original_detail_id AS detail_id \
             FROM kitchen_production_history h \
             WHERE h.tenant_id = :tenant AND h.branch_id = :branch AND h.timestamp_completed >= ? AND h.timestamp_completed < ? \
             ORDER BY h.batch_timestamp ASC, h.service_time ASC"
        }
        PreparationArea::Barra => {
            "SELECT h.order_id, h.table_number, h.server_name, h.batch_timestamp AS added_at, h.timestamp_added AS order_time, \
                    h.service_time, h.product_name, h.modifier_name, h.quantity, h.special_notes, 'LISTO' AS item_status, \
                    h.original_detail_id AS detail_id \
             FROM bar_production_history h \
             WHERE h.tenant_id = :tenant AND h.branch_id = :branch AND h.timestamp_completed >= ? AND h.timestamp_completed < ? \
             ORDER BY h.batch_timestamp ASC, h.service_time ASC"
        }
    };
    let rows = scoped(&ctx, sql)?
        .bind(date)
        .bind(next)
        .fetch_json(s.db.pool())
        .await?;
    Ok(Reply::ok(json!({"production_items": rows})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_validation() {
        assert!(parse_date("2026-12-01").is_some());
        assert!(parse_date("2026-13-01").is_none());
        assert!(parse_date("2026-2-1").is_none());
        assert!(parse_date("2026-12-01' OR 1=1").is_none());
    }
}
