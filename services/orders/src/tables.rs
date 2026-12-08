//! Mesas activas (`restaurant_tables`) y bloqueo de concurrencia por mesa.
//!
//! El bloqueo del PHP (`lock_table.php`) leía y luego escribía: dos usuarios podían entrar a la
//! vez. Aquí se adquiere con UNA actualización condicional (ADR-0008):
//! `UPDATE ... WHERE (locked_by IS NULL OR locked_by = yo OR lease vencido)`.
//! Se conservan las columnas `locked_by/locked_at` para que el PHP vea el mismo bloqueo.

use crate::AppState;
use kl_authz::Permission;
use kl_core::plan::LimitedResource;
use kl_core::{AppError, EventType, Result};
use kl_db::common::{SHIFT_CLOSED, require_open_shift};
use kl_db::scoped;
use kl_http::{Reply, Req};
use serde_json::json;
use std::sync::Arc;

/// Duración del lease de edición (igual que el PHP).
pub const LOCK_LEASE_SECS: i64 = 60;

pub async fn list(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::TablesRead)?;
    let ctx = AppState::ctx(p);
    let rows = match p.table_owner_filter() {
        None => {
            scoped(
                &ctx,
                "SELECT rt.table_id, rt.table_number, rt.client_count, rt.occupied_at, \
                        TIMESTAMPDIFF(MINUTE, rt.occupied_at, NOW()) AS minutes_occupied, \
                        rt.pre_bill_status, u.name AS mesero_nombre \
                 FROM restaurant_tables rt \
                 LEFT JOIN users u ON rt.assigned_server_id = u.id AND u.tenant_id = :tenant \
                 WHERE rt.tenant_id = :tenant AND rt.branch_id = :branch \
                 ORDER BY rt.table_number ASC",
            )?
            .fetch_json(s.db.pool())
            .await?
        }
        Some(owner) => {
            scoped(
                &ctx,
                "SELECT rt.table_id, rt.table_number, rt.client_count, rt.occupied_at, \
                        TIMESTAMPDIFF(MINUTE, rt.occupied_at, NOW()) AS minutes_occupied, \
                        rt.pre_bill_status, u.name AS mesero_nombre \
                 FROM restaurant_tables rt \
                 LEFT JOIN users u ON rt.assigned_server_id = u.id AND u.tenant_id = :tenant \
                 WHERE rt.tenant_id = :tenant AND rt.branch_id = :branch AND rt.assigned_server_id = ? \
                 ORDER BY rt.table_number ASC",
            )?
            .bind(owner)
            .fetch_json(s.db.pool())
            .await?
        }
    };
    Ok(Reply::ok(json!({ "tables": rows })))
}

pub async fn create(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::TableOpen)?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED).await?;

    let table_number = r.int("table_number").filter(|n| (1..=9999).contains(n));
    let Some(table_number) = table_number else {
        return Err(AppError::bad_request("Número de mesa inválido."));
    };
    let client_count = r.int("client_count").filter(|n| (1..=99).contains(n));
    let Some(client_count) = client_count else {
        return Err(AppError::bad_request("Número de personas inválido."));
    };
    // El gerente puede asignar la mesa a otro mesero; el mesero siempre se la asigna a sí mismo.
    let target_server = match (p.is_manager(), r.int("assigned_server_id")) {
        (true, Some(id)) if id > 0 => id,
        _ => p.user_id.0,
    };

    let mut tx = s.db.begin().await?;
    if p.is_manager() && target_server != p.user_id.0 {
        let ok = scoped(
            &ctx,
            "SELECT id FROM users WHERE tenant_id = :tenant AND id = ? AND rol_id IN (1, 2) AND status = 'ACTIVO'",
        )?
        .bind(target_server)
        .fetch_optional(&mut *tx)
        .await?;
        if ok.is_none() {
            return Err(AppError::bad_request(
                "El mesero seleccionado no es válido.",
            ));
        }
    }
    // Límite del plan: mesas activas simultáneas.
    let active = scoped(
        &ctx,
        "SELECT COUNT(*) AS n FROM restaurant_tables WHERE tenant_id = :tenant",
    )?
    .fetch_one_json(&mut *tx)
    .await?
    .and_then(|r| r["n"].as_i64())
    .unwrap_or(0);
    p.plan
        .limits()
        .check(LimitedResource::ActiveTables, active as u32)?;

    let res = scoped(
        &ctx,
        "INSERT INTO restaurant_tables (tenant_id, branch_id, table_number, assigned_server_id, client_count) \
         VALUES (:tenant, :branch, ?, ?, ?)",
    )?
    .bind(table_number)
    .bind(target_server)
    .bind(client_count)
    .execute(&mut *tx)
    .await;
    match res {
        Ok(_) => {}
        // La llave única (tenant, sucursal, número) evita la carrera del "SELECT COUNT" del PHP.
        Err(e) if e.code == "DUPLICATE" => {
            return Err(AppError::conflict(
                "TABLE_EXISTS",
                format!("La mesa {table_number} ya existe."),
            ));
        }
        Err(e) => return Err(e),
    }
    let ev = kl_events::stage(
        &mut tx,
        &ctx,
        EventType::TableOpened,
        Some(p.user_id),
        json!({"table_number": table_number, "server_id": target_server, "client_count": client_count}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.flush(&ctx, &[ev]).await;
    Ok(Reply::message("Mesa creada."))
}

fn table_number(r: &Req) -> Result<i64> {
    r.int("table_number")
        .filter(|n| *n > 0)
        .ok_or_else(|| AppError::bad_request("Mesa no especificada."))
}

pub async fn lock(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::TableLock)?;
    let ctx = AppState::ctx(p);
    require_open_shift(s.db.pool(), &ctx, SHIFT_CLOSED).await?;
    let n = table_number(&r)?;

    let mut tx = s.db.begin().await?;
    let row = scoped(
        &ctx,
        "SELECT rt.assigned_server_id, rt.locked_by, u.name AS locker_name, \
                (rt.locked_at IS NOT NULL AND rt.locked_at >= NOW() - INTERVAL ? SECOND) AS lease_active \
         FROM restaurant_tables rt \
         LEFT JOIN users u ON u.id = rt.locked_by AND u.tenant_id = :tenant \
         WHERE rt.tenant_id = :tenant AND rt.branch_id = :branch AND rt.table_number = ? FOR UPDATE",
    )?
    .bind(LOCK_LEASE_SECS)
    .bind(n)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("Mesa no encontrada."))?;

    // RLS: el mesero solo bloquea (edita) sus mesas.
    p.require_table_access(row["assigned_server_id"].as_i64().unwrap_or(0))?;

    // Actualización condicional: atómica bajo el row lock (FOR UPDATE) y además condicional.
    let (affected, _) = scoped(
        &ctx,
        "UPDATE restaurant_tables SET locked_by = ?, locked_at = NOW(), version = version + 1 \
         WHERE tenant_id = :tenant AND branch_id = :branch AND table_number = ? \
           AND (locked_by IS NULL OR locked_by = ? OR locked_at IS NULL OR locked_at < NOW() - INTERVAL ? SECOND)",
    )?
    .bind(p.user_id.0)
    .bind(n)
    .bind(p.user_id.0)
    .bind(LOCK_LEASE_SECS)
    .execute(&mut *tx)
    .await?;
    if affected == 0 {
        let name = row["locker_name"]
            .as_str()
            .unwrap_or("Otro usuario")
            .to_string();
        return Err(AppError::conflict(
            "TABLE_LOCKED",
            format!("Mesa bloqueada por: {name}.\nEspera a que termine..."),
        ));
    }
    let was_mine = row["locked_by"].as_i64() == Some(p.user_id.0);
    let mut events = vec![];
    if !was_mine {
        events.push(
            kl_events::stage(
                &mut tx,
                &ctx,
                EventType::TableLocked,
                Some(p.user_id),
                json!({"table_number": n, "server_id": row["assigned_server_id"], "locked_by": p.user_id.0}),
            )
            .await?,
        );
    }
    kl_db::commit(tx).await?;
    s.flush(&ctx, &events).await;
    // Al entrar a la mesa el carrito empieza vacío: se libera lo que hubiera quedado apartado.
    crate::holds::release(&s, &ctx, p, n).await;
    Ok(Reply::ok(json!({})))
}

pub async fn renew(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::TableLock)?;
    let ctx = AppState::ctx(p);
    let n = table_number(&r)?;
    let (affected, _) = scoped(
        &ctx,
        "UPDATE restaurant_tables SET locked_at = NOW() \
         WHERE tenant_id = :tenant AND branch_id = :branch AND table_number = ? AND locked_by = ?",
    )?
    .bind(n)
    .bind(p.user_id.0)
    .execute(s.db.pool())
    .await?;
    // Contrato PHP: {"success": affected_rows > 0}
    Ok(Reply::raw(200, json!({ "success": affected > 0 })))
}

pub async fn unlock(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::TableLock)?;
    let ctx = AppState::ctx(p);
    let Some(n) = r.int("table_number").filter(|n| *n > 0) else {
        return Ok(Reply::raw(200, json!({"success": false})));
    };
    let mut tx = s.db.begin().await?;
    let (affected, _) = scoped(
        &ctx,
        "UPDATE restaurant_tables SET locked_by = NULL, locked_at = NULL, version = version + 1 \
         WHERE tenant_id = :tenant AND branch_id = :branch AND table_number = ? AND locked_by = ?",
    )?
    .bind(n)
    .bind(p.user_id.0)
    .execute(&mut *tx)
    .await?;
    let mut events = vec![];
    if affected > 0 {
        events.push(
            kl_events::stage(
                &mut tx,
                &ctx,
                EventType::TableUnlocked,
                Some(p.user_id),
                json!({"table_number": n}),
            )
            .await?,
        );
    }
    kl_db::commit(tx).await?;
    s.flush(&ctx, &events).await;
    // Al salir de la mesa sin enviar, lo apartado vuelve a estar disponible.
    crate::holds::release(&s, &ctx, p, n).await;
    Ok(Reply::raw(200, json!({"success": true})))
}
