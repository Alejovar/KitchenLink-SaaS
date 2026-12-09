//! Opciones avanzadas: autorización de gerente, cambio de comensales/mesero/número de mesa,
//! cancelar y mover productos.
//!
//! Corrección de seguridad respecto al PHP: el verificador anterior solo respondía "ok" al navegador
//! y las operaciones avanzadas no volvían a verificar nada (un mesero podía llamarlas directo).
//! Aquí la verificación crea una autorización temporal (5 min) en DynamoDB para ese mesero, y
//! cada operación avanzada la exige (o rol gerente). Todo queda en la auditoría.

use crate::AppState;
use kl_authz::{Permission, Principal};
use kl_core::{AppError, EventType, Result, Role};
use kl_db::audit::{self, AuditAction};
use kl_db::common::{SHIFT_CLOSED_LONG, require_open_shift};
use kl_db::{ScopedQuery, TenantCtx, scoped};
use kl_http::{Reply, Req};
use serde_json::{Value, json};
use std::sync::Arc;

pub const OVERRIDE_TTL_SECS: i64 = 300;
const MAX_FAILED_VERIFICATIONS: i64 = 5;

/// Exige gerente o autorización vigente de gerente. Devuelve el id del gerente que autoriza.
async fn require_override(s: &AppState, p: &Principal) -> Result<i64> {
    p.require(Permission::OrderAdvanced)?;
    if p.role == Role::Manager {
        return Ok(p.user_id.0);
    }
    if let Some(sess) = &s.sessions
        && let Some(mgr) = sess.active_override(p.tenant_id, p.user_id).await?
    {
        return Ok(mgr);
    }
    Err(AppError::forbidden("Se requiere autorización del gerente."))
}

pub async fn verify_manager(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::OrderAdvanced)?;
    let ctx = AppState::ctx(p);
    let password = r.str("password").unwrap_or_default().trim().to_string();
    if password.is_empty() {
        return Ok(Reply::raw(
            200,
            json!({"success": false, "message": "Por favor, ingrese una contraseña."}),
        ));
    }
    let attempt_key = format!("verify_manager:{}", p.user_id.0);
    let failures = scoped(
        &ctx,
        "SELECT COUNT(*) AS n FROM login_attempts WHERE tenant_id = :tenant AND username = ? \
         AND attempt_time > NOW() - INTERVAL 15 MINUTE",
    )?
    .bind(attempt_key.as_str())
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["n"].as_i64())
    .unwrap_or(0);
    if failures >= MAX_FAILED_VERIFICATIONS {
        return Err(AppError::too_many_requests());
    }

    // Contra TODOS los gerentes activos del tenant (el PHP tomaba solo el primero) y su PIN.
    let managers = scoped(
        &ctx,
        "SELECT id, password, pin_hash FROM users \
         WHERE tenant_id = :tenant AND rol_id = 1 AND status = 'ACTIVO'",
    )?
    .fetch_json(s.db.pool())
    .await?;
    let pw = password.clone();
    let verified = tokio::task::spawn_blocking(move || {
        managers.iter().find_map(|m| {
            let ok = |h: &Value| {
                h.as_str()
                    .map(|h| bcrypt::verify(&pw, h).unwrap_or(false))
                    .unwrap_or(false)
            };
            (ok(&m["password"]) || ok(&m["pin_hash"])).then(|| m["id"].as_i64().unwrap_or(0))
        })
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))?;

    let mut tx = s.db.begin().await?;
    let Some(manager_id) = verified else {
        scoped(
            &ctx,
            "INSERT INTO login_attempts (tenant_id, branch_id, ip_address, username, attempt_time) \
             VALUES (:tenant, :branch, ?, ?, NOW())",
        )?
        .bind(r.source_ip.clone().unwrap_or_default())
        .bind(attempt_key.as_str())
        .execute(&mut *tx)
        .await?;
        kl_db::commit(tx).await?;
        return Ok(Reply::raw(
            200,
            json!({"success": false, "message": "Contraseña no válida."}),
        ));
    };
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::ManagerOverride,
        "user",
        p.user_id.0,
        json!({"manager_id": manager_id, "ttl_secs": OVERRIDE_TTL_SECS}),
    )
    .await?;
    kl_db::commit(tx).await?;
    let mut expires_at = None;
    if let Some(sess) = &s.sessions {
        expires_at = Some(
            sess.grant_override(
                p.tenant_id,
                p.user_id,
                kl_core::UserId(manager_id),
                OVERRIDE_TTL_SECS,
            )
            .await?,
        );
    }
    Ok(Reply::raw(
        200,
        json!({"success": true, "message": "Verificación exitosa.", "override_expires_at": expires_at}),
    ))
}

pub async fn server_list(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::OrderAdvanced)?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let rows = scoped(
        &ctx,
        "SELECT id, name FROM users WHERE tenant_id = :tenant AND rol_id = 2 AND status = 'ACTIVO' ORDER BY name",
    )?
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({"message": "", "servers": rows})))
}

/// Mesa con row lock + RLS.
async fn lock_table_row(
    tx: &mut kl_db::MySqlConnection,
    ctx: &TenantCtx,
    p: &Principal,
    table_number: i64,
) -> Result<Option<Value>> {
    let row = scoped(
        ctx,
        "SELECT table_id, assigned_server_id, version FROM restaurant_tables \
         WHERE tenant_id = :tenant AND branch_id = :branch AND table_number = ? FOR UPDATE",
    )?
    .bind(table_number)
    .fetch_one_json(&mut *tx)
    .await?;
    if let Some(r) = &row {
        p.require_table_access(r["assigned_server_id"].as_i64().unwrap_or(0))?;
    }
    Ok(row)
}

pub async fn change_guest_count(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let (Some(table), Some(count)) = (r.int("table_number"), r.int("new_guest_count")) else {
        return Err(AppError::bad_request(
            "Faltan parámetros necesarios (table_number o new_guest_count).",
        ));
    };
    if table <= 0 || count <= 0 || count > 99 {
        return Err(AppError::bad_request(
            "Los valores ingresados no son válidos.",
        ));
    }
    let mgr = require_override(&s, p).await?;
    let mut tx = s.db.begin().await?;
    let Some(row) = lock_table_row(&mut tx, &ctx, p, table).await? else {
        return Err(AppError::not_found(format!(
            "La Mesa {table} no existe o no se pudo actualizar."
        )));
    };
    scoped(
        &ctx,
        "UPDATE restaurant_tables SET client_count = ?, version = version + 1 \
         WHERE tenant_id = :tenant AND table_id = ?",
    )?
    .bind(count)
    .bind(row["table_id"].as_i64())
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::GuestCountChanged,
        "table",
        table,
        json!({"new_guest_count": count, "authorized_by": mgr}),
    )
    .await?;
    let ev = kl_events::stage(&mut tx, &ctx, EventType::TableUpdated, Some(p.user_id),
        json!({"table_number": table, "server_id": row["assigned_server_id"], "client_count": count})).await?;
    kl_db::commit(tx).await?;
    s.flush(&ctx, &[ev]).await;
    Ok(Reply::message(format!(
        "El número de comensales en la Mesa {table} fue actualizado a {count}."
    )))
}

pub async fn change_server(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let (Some(table), Some(new_server)) = (r.int("table_number"), r.int("new_server_id")) else {
        return Err(AppError::bad_request(
            "Faltan datos de mesa o del nuevo mesero.",
        ));
    };
    if table <= 0 || new_server <= 0 {
        return Err(AppError::bad_request("Valores de mesa o mesero inválidos."));
    }
    let mgr = require_override(&s, p).await?;
    let mut tx = s.db.begin().await?;
    let server_name = scoped(
        &ctx,
        "SELECT name FROM users WHERE tenant_id = :tenant AND id = ? AND rol_id = 2 AND status = 'ACTIVO'",
    )?
    .bind(new_server)
    .fetch_one_json(&mut *tx)
    .await?
    .and_then(|r| r["name"].as_str().map(str::to_string))
    .ok_or_else(|| AppError::bad_request("El ID del mesero seleccionado no es válido."))?;
    let Some(row) = lock_table_row(&mut tx, &ctx, p, table).await? else {
        return Err(AppError::not_found(format!(
            "La Mesa {table} no existe o no se pudo reasignar."
        )));
    };
    let old_server = row["assigned_server_id"].as_i64().unwrap_or(0);
    if old_server == new_server {
        return Err(AppError::bad_request(format!(
            "La Mesa {table} no existe o no se pudo reasignar (verifique si ya tiene ese mesero)."
        )));
    }
    scoped(
        &ctx,
        "UPDATE restaurant_tables SET assigned_server_id = ?, version = version + 1 WHERE tenant_id = :tenant AND table_id = ?",
    )?
    .bind(new_server)
    .bind(row["table_id"].as_i64())
    .execute(&mut *tx)
    .await?;
    scoped(
        &ctx,
        "UPDATE orders SET server_id = ?, version = version + 1 \
         WHERE tenant_id = :tenant AND table_id = ? AND status = 'PENDING'",
    )?
    .bind(new_server)
    .bind(row["table_id"].as_i64())
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::ServerChanged,
        "table",
        table,
        json!({"from": old_server, "to": new_server, "authorized_by": mgr}),
    )
    .await?;
    let mut evs = vec![];
    for sid in [old_server, new_server] {
        evs.push(
            kl_events::stage(
                &mut tx,
                &ctx,
                EventType::TableUpdated,
                Some(p.user_id),
                json!({"table_number": table, "server_id": sid, "reassigned_to": new_server}),
            )
            .await?,
        );
    }
    kl_db::commit(tx).await?;
    s.flush(&ctx, &evs).await;
    Ok(Reply::message(format!(
        "Mesa {table} reasignada a {server_name}."
    )))
}

pub async fn change_table(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let (Some(new_n), Some(cur_n)) = (r.int("new_table_number"), r.int("current_table_number"))
    else {
        return Err(AppError::bad_request(
            "Faltan números de mesa para la reasignación.",
        ));
    };
    if new_n <= 0 || cur_n <= 0 || new_n > 9999 {
        return Err(AppError::bad_request("Los números de mesa no son válidos."));
    }
    if new_n == cur_n {
        return Err(AppError::bad_request(
            "El nuevo número de mesa es idéntico al actual.",
        ));
    }
    let mgr = require_override(&s, p).await?;
    let mut tx = s.db.begin().await?;
    let Some(row) = lock_table_row(&mut tx, &ctx, p, cur_n).await? else {
        return Err(AppError::not_found(
            "No se encontró la mesa actual o no se pudo actualizar.",
        ));
    };
    let res = scoped(
        &ctx,
        "UPDATE restaurant_tables SET table_number = ?, version = version + 1 WHERE tenant_id = :tenant AND table_id = ?",
    )?
    .bind(new_n)
    .bind(row["table_id"].as_i64())
    .execute(&mut *tx)
    .await;
    match res {
        Ok(_) => {}
        Err(e) if e.code == "DUPLICATE" => {
            return Err(AppError::conflict(
                "TABLE_EXISTS",
                format!("El número {new_n} ya está asignado a otra mesa."),
            ));
        }
        Err(e) => return Err(e),
    }
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::TableChanged,
        "table",
        cur_n,
        json!({"from": cur_n, "to": new_n, "authorized_by": mgr}),
    )
    .await?;
    let ev = kl_events::stage(&mut tx, &ctx, EventType::TableUpdated, Some(p.user_id),
        json!({"table_number": new_n, "previous_table_number": cur_n, "server_id": row["assigned_server_id"]})).await?;
    kl_db::commit(tx).await?;
    s.flush(&ctx, &[ev]).await;
    Ok(Reply::message(format!(
        "Número de mesa cambiado de {cur_n} a {new_n}."
    )))
}

async fn active_items(
    s: &AppState,
    ctx: &TenantCtx,
    p: &Principal,
    table: i64,
    only_not_cancelled: bool,
) -> Result<(Option<i64>, Vec<Value>)> {
    let owner = scoped(
        ctx,
        "SELECT assigned_server_id FROM restaurant_tables WHERE tenant_id = :tenant AND branch_id = :branch AND table_number = ?",
    )?
    .bind(table)
    .fetch_one_json(s.db.pool())
    .await?;
    if let Some(o) = owner {
        p.require_table_access(o["assigned_server_id"].as_i64().unwrap_or(0))?;
    }
    let q: &'static str = if only_not_cancelled {
        "SELECT o.order_id, od.detail_id, od.quantity, od.price_at_order, p.name AS product_name, m.modifier_name \
         FROM orders o \
         JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant \
         JOIN order_details od ON od.order_id = o.order_id AND od.tenant_id = :tenant \
         JOIN products p ON p.product_id = od.product_id AND p.tenant_id = :tenant \
         LEFT JOIN modifiers m ON m.modifier_id = od.modifier_id AND m.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND rt.branch_id = :branch AND rt.table_number = ? \
           AND o.status NOT IN ('COBRADO', 'CLOSED', 'CANCELADO') AND od.is_cancelled = FALSE"
    } else {
        "SELECT o.order_id, od.detail_id, od.quantity, od.price_at_order, p.name AS product_name, m.modifier_name \
         FROM orders o \
         JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant \
         JOIN order_details od ON od.order_id = o.order_id AND od.tenant_id = :tenant \
         JOIN products p ON p.product_id = od.product_id AND p.tenant_id = :tenant \
         LEFT JOIN modifiers m ON m.modifier_id = od.modifier_id AND m.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND rt.branch_id = :branch AND rt.table_number = ? \
           AND o.status NOT IN ('COBRADO', 'CLOSED', 'CANCELADO')"
    };
    let rows = ScopedQuery::new(ctx, q)?
        .bind(table)
        .fetch_json(s.db.pool())
        .await?;
    let order_id = rows.last().and_then(|r| r["order_id"].as_i64());
    let products = rows
        .iter()
        .map(|r| {
            json!({
                "detail_id": r["detail_id"],
                "quantity": r["quantity"],
                "price_at_order": r["price_at_order"].as_str().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0),
                "product_name": r["product_name"],
                "modifier_name": r["modifier_name"],
            })
        })
        .collect();
    Ok((order_id, products))
}

pub async fn cancel_data(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::OrderAdvanced)?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let table = r
        .int("source_table")
        .filter(|t| *t > 0)
        .ok_or_else(|| AppError::bad_request("Número de mesa de origen inválido."))?;
    let (order_id, products) = active_items(&s, &ctx, p, table, true).await?;
    let Some(order_id) = order_id else {
        return Ok(Reply::raw(
            200,
            json!({"success": false,
            "message": format!("No se encontró una orden activa con productos para la Mesa {table}.")}),
        ));
    };
    Ok(Reply::ok(
        json!({"message": "", "source_order_id": order_id, "products": products}),
    ))
}

/// Recalcula el total (el PHP no lo hacía al cancelar/mover).
async fn recompute_total(
    tx: &mut kl_db::MySqlConnection,
    ctx: &TenantCtx,
    order_id: i64,
) -> Result<()> {
    scoped(
        ctx,
        "UPDATE orders o SET o.total = COALESCE((\
            SELECT SUM((od.price_at_order + COALESCE(m.modifier_price, 0)) * od.quantity) \
            FROM order_details od \
            LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
            WHERE od.tenant_id = :tenant AND od.order_id = ? AND od.is_cancelled = 0), 0), \
            o.version = o.version + 1 \
         WHERE o.tenant_id = :tenant AND o.order_id = ?",
    )?
    .bind(order_id)
    .bind(order_id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

fn ids_from(v: Option<&Value>, key: &str) -> Vec<i64> {
    v.and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| match x {
                    Value::Number(n) => n.as_i64(),
                    Value::String(s) => s.parse().ok(),
                    Value::Object(o) => o
                        .get(key)
                        .and_then(|d| d.as_i64().or_else(|| d.as_str()?.parse().ok())),
                    _ => None,
                })
                .filter(|i| *i > 0)
                .collect()
        })
        .unwrap_or_default()
}

pub async fn execute_cancel(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let order_id = r.int("order_id").unwrap_or(0);
    let items = ids_from(r.field("items_to_cancel"), "detail_id");
    let reason = r.str("reason").unwrap_or_default();
    if r.field("order_id").is_none()
        || r.field("items_to_cancel").is_none()
        || r.field("reason").is_none()
    {
        return Err(AppError::bad_request(
            "Faltan datos (order_id, ítems o razón de cancelación).",
        ));
    }
    if order_id <= 0
        || items.is_empty()
        || reason.trim().chars().count() < 5
        || reason.chars().count() > 255
    {
        return Err(AppError::bad_request(
            "Datos de cancelación inválidos o razón muy corta.",
        ));
    }
    let mgr = require_override(&s, p).await?;
    let mut tx = s.db.begin().await?;
    let order = scoped(
        &ctx,
        "SELECT o.server_id, rt.table_number FROM orders o \
         LEFT JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND o.order_id = ? FOR UPDATE",
    )?
    .bind(order_id)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::bad_request("No se pudo cancelar ningún ítem. Verifique si los productos ya estaban cancelados o la orden no existe."))?;
    p.require_table_access(order["server_id"].as_i64().unwrap_or(0))?;

    let areas_q = ScopedQuery::new_with_in_list(
        &ctx,
        "SELECT DISTINCT preparation_area FROM order_details \
         WHERE tenant_id = :tenant AND order_id = ? AND is_cancelled = 0 AND detail_id IN ({in})",
        items.len(),
    )?
    .bind(order_id);
    let areas: Vec<Value> = items
        .iter()
        .fold(areas_q, |q, i| q.bind(*i))
        .fetch_json(&mut *tx)
        .await?
        .into_iter()
        .map(|r| r["preparation_area"].clone())
        .collect();

    let upd = ScopedQuery::new_with_in_list(
        &ctx,
        "UPDATE order_details SET is_cancelled = 1, cancellation_reason = ?, price_at_order = 0.00 \
         WHERE tenant_id = :tenant AND order_id = ? AND is_cancelled = 0 AND detail_id IN ({in})",
        items.len(),
    )?
    .bind(reason.trim())
    .bind(order_id);
    let (n, _) = items
        .iter()
        .fold(upd, |q, i| q.bind(*i))
        .execute(&mut *tx)
        .await?;
    if n == 0 {
        return Err(AppError::bad_request(
            "No se pudo cancelar ningún ítem. Verifique si los productos ya estaban cancelados o la orden no existe.",
        ));
    }
    recompute_total(&mut tx, &ctx, order_id).await?;
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::ItemCancelled,
        "order",
        order_id,
        json!({"detail_ids": items, "reason": reason.trim(), "authorized_by": mgr}),
    )
    .await?;
    let ev = kl_events::stage(&mut tx, &ctx, EventType::ItemCancelled, Some(p.user_id),
        json!({"order_id": order_id, "table_number": order["table_number"], "server_id": order["server_id"],
               "areas": areas, "count": n})).await?;
    kl_db::commit(tx).await?;
    s.flush(&ctx, &[ev]).await;
    Ok(Reply::message(format!(
        "Se cancelaron {n} ítems de la orden {order_id}."
    )))
}

pub async fn move_data(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::OrderAdvanced)?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let table = r
        .int("source_table")
        .filter(|t| *t > 0)
        .ok_or_else(|| AppError::bad_request("Número de mesa de origen inválido."))?;
    let (order_id, products) = active_items(&s, &ctx, p, table, false).await?;
    let Some(order_id) = order_id else {
        return Ok(Reply::raw(
            200,
            json!({"success": false,
            "message": format!("No se encontró una orden activa con productos para la Mesa {table}.")}),
        ));
    };
    let tables = scoped(
        &ctx,
        "SELECT rt.table_number, CASE WHEN (SELECT COUNT(o.order_id) FROM orders o \
             WHERE o.tenant_id = :tenant AND o.table_id = rt.table_id AND o.status NOT IN ('COBRADO','CLOSED','CANCELADO')) > 0 \
           THEN 'Ocupada (con orden)' ELSE 'Disponible' END AS status \
         FROM restaurant_tables rt WHERE rt.tenant_id = :tenant AND rt.branch_id = :branch AND rt.table_number != ?",
    )?
    .bind(table)
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(
        json!({"message": "", "source_order_id": order_id, "products": products, "available_tables": tables}),
    ))
}

pub async fn execute_move(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED_LONG).await?;
    let source_order = r.int("source_order_id").unwrap_or(0);
    let dest_table = r.int("destination_table_number").unwrap_or(0);
    let items = ids_from(r.field("items"), "detail_id");
    if source_order <= 0 || dest_table <= 0 || items.is_empty() {
        return Err(AppError::bad_request("Datos de movimiento inválidos."));
    }
    let mgr = require_override(&s, p).await?;
    let mut tx = s.db.begin().await?;

    let src = scoped(
        &ctx,
        "SELECT o.server_id, rt.table_number FROM orders o \
         JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND o.order_id = ? FOR UPDATE",
    )?
    .bind(source_order)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("Orden de origen no encontrada."))?;
    p.require_table_access(src["server_id"].as_i64().unwrap_or(0))?;
    let src_table = src["table_number"].as_i64().unwrap_or(0);

    let dest = scoped(
        &ctx,
        "SELECT table_id, assigned_server_id FROM restaurant_tables \
         WHERE tenant_id = :tenant AND branch_id = :branch AND table_number = ? FOR UPDATE",
    )?
    .bind(dest_table)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found(format!("Mesa destino #{dest_table} no existe.")))?;
    let dest_table_id = dest["table_id"].as_i64().unwrap_or(0);
    let dest_server = dest["assigned_server_id"].as_i64().unwrap_or(0);

    let dest_order = match scoped(
        &ctx,
        "SELECT order_id FROM orders WHERE tenant_id = :tenant AND table_id = ? \
         AND status NOT IN ('COBRADO', 'CLOSED', 'CANCELADO') LIMIT 1 FOR UPDATE",
    )?
    .bind(dest_table_id)
    .fetch_one_json(&mut *tx)
    .await?
    {
        Some(o) => o["order_id"].as_i64().unwrap_or(0),
        None => scoped(
            &ctx,
            "INSERT INTO orders (tenant_id, branch_id, table_id, server_id, order_time, status) \
                 VALUES (:tenant, :branch, ?, ?, NOW(), 'PENDING')",
        )?
        .bind(dest_table_id)
        .bind(dest_server)
        .execute(&mut *tx)
        .await?
        .1 as i64,
    };
    if dest_order == source_order {
        return Err(AppError::bad_request(
            "La mesa destino es la misma que la de origen.",
        ));
    }

    // Se mueven las filas (mismo estado, área y tiempo de servicio). El PHP las re-insertaba como
    // PENDIENTE, sin área ni tiempo, y la cocina volvía a prepararlas.
    let qty_q = ScopedQuery::new_with_in_list(
        &ctx,
        "SELECT COALESCE(SUM(quantity), 0) AS qty FROM order_details \
         WHERE tenant_id = :tenant AND order_id = ? AND detail_id IN ({in})",
        items.len(),
    )?
    .bind(source_order);
    let moved_qty = items
        .iter()
        .fold(qty_q, |q, i| q.bind(*i))
        .fetch_one_json(&mut *tx)
        .await?
        .and_then(|r| {
            r["qty"]
                .as_str()
                .and_then(|v| v.parse::<f64>().ok())
                .or(r["qty"].as_f64())
        })
        .unwrap_or(0.0) as i64;
    let mv = ScopedQuery::new_with_in_list(
        &ctx,
        "UPDATE order_details SET order_id = ? WHERE tenant_id = :tenant AND order_id = ? AND detail_id IN ({in})",
        items.len(),
    )?
    .bind(dest_order)
    .bind(source_order);
    let (n, _) = items
        .iter()
        .fold(mv, |q, i| q.bind(*i))
        .execute(&mut *tx)
        .await?;
    if n == 0 {
        return Err(AppError::bad_request("No se movió ningún producto."));
    }
    let left = scoped(
        &ctx,
        "SELECT COUNT(*) AS n FROM order_details WHERE tenant_id = :tenant AND order_id = ?",
    )?
    .bind(source_order)
    .fetch_one_json(&mut *tx)
    .await?
    .and_then(|r| r["n"].as_i64())
    .unwrap_or(0);
    if left == 0 {
        scoped(&ctx, "UPDATE orders SET status = 'CLOSED', version = version + 1 WHERE tenant_id = :tenant AND order_id = ?")?
            .bind(source_order)
            .execute(&mut *tx)
            .await?;
    }
    recompute_total(&mut tx, &ctx, source_order).await?;
    recompute_total(&mut tx, &ctx, dest_order).await?;
    audit::record(&mut tx, &ctx, Some(p.user_id), AuditAction::ItemMoved, "order", source_order,
        json!({"detail_ids": items, "to_order": dest_order, "to_table": dest_table, "authorized_by": mgr})).await?;
    let mut evs = vec![];
    for (t, sid) in [
        (src_table, src["server_id"].as_i64().unwrap_or(0)),
        (dest_table, dest_server),
    ] {
        evs.push(kl_events::stage(&mut tx, &ctx, EventType::ItemMoved, Some(p.user_id),
            json!({"table_number": t, "server_id": sid, "from_table": src_table, "to_table": dest_table})).await?);
    }
    kl_db::commit(tx).await?;
    s.flush(&ctx, &evs).await;
    Ok(Reply::message(format!(
        "Se movieron {moved_qty} productos de la Mesa {src_table} a la Mesa {dest_table}."
    )))
}

#[cfg(test)]
mod tests {
    use super::ids_from;
    use serde_json::json;

    #[test]
    fn parses_item_id_shapes() {
        assert_eq!(
            ids_from(
                Some(&json!([1, "2", {"detail_id": 3}, {"detail_id": "4"}, -1, "x"])),
                "detail_id"
            ),
            vec![1, 2, 3, 4]
        );
        assert!(ids_from(None, "detail_id").is_empty());
    }
}
