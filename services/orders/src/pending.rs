//! Órdenes pendientes del mesero (`pending_orders/*.php`).

use crate::AppState;
use crate::current::format_utc;
use kl_authz::Permission;
use kl_core::{AppError, EventType, Result};
use kl_db::common::{SHIFT_CLOSED_LONG, require_open_shift};
use kl_db::scoped;
use kl_http::{Reply, Req};
use serde_json::json;
use std::sync::Arc;

fn now_utc() -> String {
    format_utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
    )
}

pub async fn list(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::PendingOrders)?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let rows = scoped(
        &ctx,
        "SELECT o.order_id, rt.table_number, od.batch_timestamp, MIN(od.detail_id) AS batch_id, \
           SUM(CASE WHEN od.preparation_area = 'COCINA' AND od.item_status != 'COMPLETADO' THEN 1 ELSE 0 END) AS total_kitchen_active, \
           SUM(CASE WHEN od.preparation_area = 'BARRA' AND od.item_status != 'COMPLETADO' THEN 1 ELSE 0 END) AS total_bar_active, \
           SUM(CASE WHEN od.preparation_area = 'COCINA' AND od.item_status = 'LISTO' THEN 1 ELSE 0 END) AS kitchen_ready, \
           SUM(CASE WHEN od.preparation_area = 'BARRA' AND od.item_status = 'LISTO' THEN 1 ELSE 0 END) AS bar_ready \
         FROM orders o \
         JOIN order_details od ON o.order_id = od.order_id AND od.tenant_id = :tenant \
         JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND o.server_id = ? \
           AND o.status NOT IN ('PAGADA', 'CANCELADA', 'CLOSED') \
           AND od.is_cancelled = 0 AND od.item_status != 'COMPLETADO' \
         GROUP BY o.order_id, rt.table_number, od.batch_timestamp \
         ORDER BY od.batch_timestamp DESC",
    )?
    .bind(p.user_id.0)
    .fetch_json(s.db.pool())
    .await?;
    // SUM() de MySQL devuelve DECIMAL; el PHP lo entregaba como string. Se conserva.
    Ok(Reply::ok(
        json!({"orders_summary": rows, "server_time": now_utc()}),
    ))
}

async fn batch_ts(
    s: &AppState,
    ctx: &kl_db::TenantCtx,
    order_id: i64,
    batch_id: i64,
) -> Result<String> {
    scoped(
        ctx,
        "SELECT od.batch_timestamp FROM order_details od \
         WHERE od.tenant_id = :tenant AND od.detail_id = ? AND od.order_id = ? LIMIT 1",
    )?
    .bind(batch_id)
    .bind(order_id)
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["batch_timestamp"].as_str().map(str::to_string))
    .ok_or_else(|| AppError::not_found("ID de lote no válido o no encontrado."))
}

async fn require_order_owner(
    s: &AppState,
    ctx: &kl_db::TenantCtx,
    p: &kl_authz::Principal,
    order_id: i64,
) -> Result<()> {
    let owner = scoped(
        ctx,
        "SELECT server_id FROM orders WHERE tenant_id = :tenant AND order_id = ?",
    )?
    .bind(order_id)
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["server_id"].as_i64())
    .ok_or_else(|| AppError::not_found("Orden no encontrada."))?;
    p.require_table_access(owner)
}

pub async fn details(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::PendingOrders)?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let (Some(order_id), Some(batch_id)) = (r.int("order_id"), r.int("batch_id")) else {
        return Err(AppError::bad_request(
            "Faltan parámetros: ID de orden o ID de lote.",
        ));
    };
    require_order_owner(&s, &ctx, p, order_id).await?;
    let ts = batch_ts(&s, &ctx, order_id, batch_id).await?;
    let items = scoped(
        &ctx,
        "SELECT p.name AS product_name, m.modifier_name, od.quantity, od.special_notes, od.item_status, \
                od.preparation_area, od.service_time \
         FROM order_details od \
         JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
         LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
         WHERE od.tenant_id = :tenant AND od.order_id = ? AND od.batch_timestamp = ? \
           AND od.item_status != 'COMPLETADO' AND od.is_cancelled = 0 \
         ORDER BY od.service_time, od.detail_id",
    )?
    .bind(order_id)
    .bind(ts)
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({"items": items})))
}

pub async fn mark_completed(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::PendingOrders)?;
    let ctx = AppState::ctx(p);
    let (Some(order_id), Some(batch_id)) = (r.int("order_id"), r.int("batch_id")) else {
        return Err(AppError::bad_request(
            "Faltan parámetros para completar la orden.",
        ));
    };
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    require_order_owner(&s, &ctx, p, order_id).await?;
    let ts = batch_ts(&s, &ctx, order_id, batch_id).await?;
    let mut tx = s.db.begin().await?;
    let (n, _) = scoped(
        &ctx,
        "UPDATE order_details SET item_status = 'COMPLETADO' \
         WHERE tenant_id = :tenant AND order_id = ? AND batch_timestamp = ? \
           AND item_status IN ('LISTO', 'EN_PREPARACION', 'PENDIENTE') AND is_cancelled = 0",
    )?
    .bind(order_id)
    .bind(ts)
    .execute(&mut *tx)
    .await?;
    let mut ev = vec![];
    if n > 0 {
        ev.push(
            kl_events::stage(
                &mut tx,
                &ctx,
                EventType::ItemStatusChanged,
                Some(p.user_id),
                json!({"order_id": order_id, "batch_id": batch_id, "status": "COMPLETADO", "server_id": p.user_id.0}),
            )
            .await?,
        );
    }
    kl_db::commit(tx).await?;
    s.flush(&ctx, &ev).await;
    Ok(Reply::message("Lote marcado como entregado."))
}
