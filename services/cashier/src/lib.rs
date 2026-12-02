//! Servicio `cashier` (caja/TPV).
//!
//! Correcciones respecto al PHP (contratos JSON iguales salvo lo indicado en
//! cambios-de-contrato.md):
//! - Cobro atómico e idempotente (`Idempotency-Key`); `sale_id` por AUTO_INCREMENT (el PHP
//!   usaba `MAX()+1`, con carrera entre dos cajas).
//! - Apertura/cierre de turno serializados por sucursal (no puede haber dos turnos abiertos).
//! - Todo filtrado por tenant y sucursal; el turno ya no es global.

pub mod money;

use kl_authz::Permission;
use kl_core::money::Decimal;
use kl_core::{AppError, EventType, Result};
use kl_db::audit::{self, AuditAction};
use kl_db::idempotency::{self, IdemStart};
use kl_db::{Db, TenantCtx, scoped};
use kl_events::Publisher;
use kl_http::{Reply, Req, Router, opts};
use money::{Line, Payment, ShiftSummary, f, fmt2};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct AppState {
    pub db: Db,
    pub events: Arc<Publisher>,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("cashier", state)
        .get(
            "/v1/cashier/accounts",
            opts().alias("/src/api/cashier/get_open_accounts.php"),
            open_accounts,
        )
        .get(
            "/v1/cashier/accounts/{order_id}",
            opts().alias("/src/api/cashier/get_account_details.php"),
            account_details,
        )
        .get(
            "/v1/cashier/accounts/{order_id}/ticket",
            opts().alias("/src/api/cashier/get_ticket_data.php"),
            ticket_data,
        )
        .post(
            "/v1/cashier/prebill",
            opts().alias("/src/api/cashier/set_prebill_requested.php"),
            prebill_request,
        )
        .post(
            "/v1/cashier/prebill/cancel",
            opts().alias("/src/api/cashier/cancel_prebill.php"),
            prebill_cancel,
        )
        .post(
            "/v1/cashier/pay",
            opts().alias("/src/api/cashier/process_payment.php"),
            process_payment,
        )
        .get(
            "/v1/cashier/sales/{sale_id}",
            opts().alias("/src/api/cashier/get_sale_details.php"),
            sale_details,
        )
        .get(
            "/v1/cashier/shift",
            opts().alias("/src/api/cashier/history_reports/get_shift_status.php"),
            shift_status,
        )
        .post(
            "/v1/cashier/shift/open",
            opts().alias("/src/api/cashier/history_reports/open_shift.php"),
            open_shift,
        )
        .post(
            "/v1/cashier/shift/close",
            opts().alias("/src/api/cashier/history_reports/close_shift.php"),
            close_shift,
        )
        .get(
            "/v1/cashier/shift/report",
            opts().alias("/src/api/cashier/history_reports/get_current_shift_report.php"),
            current_shift_report,
        )
        .get(
            "/v1/cashier/servers",
            opts()
                .alias("/src/api/cashier/history_reports/get_servers_list.php")
                .alias("/src/api/manager/get_active_servers.php"),
            servers_list,
        )
        .get(
            "/v1/cashier/servers/{server_id}/report",
            opts().alias("/src/api/cashier/history_reports/get_server_report.php"),
            server_report,
        )
        .get(
            "/v1/cashier/tickets",
            opts().alias("/src/api/cashier/history_reports/search_tickets.php"),
            search_tickets,
        )
        .get("/v1/cashier/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

fn dec(v: &Value) -> Decimal {
    match v {
        Value::String(s) => s.parse().unwrap_or_default(),
        Value::Number(n) => n.to_string().parse().unwrap_or_default(),
        _ => Decimal::ZERO,
    }
}

fn cashier(r: &Req) -> Result<(&kl_authz::Principal, TenantCtx)> {
    let p = r.principal()?;
    p.require(Permission::CashierOperate)
        .map_err(|_| AppError::forbidden("Unauthorized access."))?;
    Ok((p, TenantCtx::from_principal(p)))
}

/// Líneas de una orden (con precio de modificador).
async fn order_lines<'e, E: kl_db::Executor<'e, Database = kl_db::MySql>>(
    ex: E,
    ctx: &TenantCtx,
    order_id: i64,
) -> Result<Vec<Value>> {
    scoped(
        ctx,
        "SELECT od.detail_id, p.name AS product_name, od.quantity, od.price_at_order, od.special_notes, \
                od.is_cancelled AS was_cancelled, m.modifier_name, COALESCE(m.modifier_price, 0) AS modifier_price, \
                mc.preparation_area \
         FROM order_details od \
         JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
         JOIN menu_categories mc ON p.category_id = mc.category_id AND mc.tenant_id = :tenant \
         LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
         WHERE od.tenant_id = :tenant AND od.order_id = ? ORDER BY od.added_at ASC, od.detail_id ASC",
    )?
    .bind(order_id)
    .fetch_json(ex)
    .await
}

fn to_lines(rows: &[Value]) -> Vec<Line> {
    rows.iter()
        .map(|r| Line {
            quantity: r["quantity"].as_i64().unwrap_or(0),
            price: dec(&r["price_at_order"]),
            modifier_price: dec(&r["modifier_price"]),
            cancelled: r["was_cancelled"].as_i64().unwrap_or(0) == 1,
        })
        .collect()
}

pub async fn open_accounts(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = cashier(&r)?;
    let rows = scoped(
        &ctx,
        "SELECT o.order_id, rt.table_number, rt.pre_bill_status, u.name AS server_name, o.order_time, \
                (SELECT SUM(od2.quantity * (od2.price_at_order + COALESCE(m2.modifier_price, 0))) \
                   FROM order_details od2 \
                   LEFT JOIN modifiers m2 ON m2.modifier_id = od2.modifier_id AND m2.tenant_id = :tenant \
                  WHERE od2.tenant_id = :tenant AND od2.order_id = o.order_id AND od2.is_cancelled = FALSE) AS calculated_total \
         FROM orders o \
         JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
         JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND rt.branch_id = :branch AND o.status = 'PENDING' \
         ORDER BY o.order_time ASC",
    )?
    .fetch_json(s.db.pool())
    .await?;
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "order_id": r["order_id"], "table_number": r["table_number"], "server_name": r["server_name"],
                "order_time": r["order_time"], "total_amount": fmt2(dec(&r["calculated_total"])),
                "pre_bill_status": r["pre_bill_status"],
            })
        })
        .collect();
    Ok(Reply::ok(
        json!({"data": data, "message": "An unknown error occurred."}),
    ))
}

pub async fn account_details(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = cashier(&r)?;
    let order_id = r
        .int("order_id")
        .filter(|o| *o > 0)
        .ok_or_else(|| AppError::bad_request("Missing or invalid order_id."))?;
    let summary = scoped(
        &ctx,
        "SELECT o.order_id, rt.table_number, u.name AS server_name, o.order_time FROM orders o \
         JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
         JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND o.order_id = ? AND o.status = 'PENDING'",
    )?
    .bind(order_id)
    .fetch_one_json(s.db.pool())
    .await?
    .ok_or_else(|| AppError::not_found("Order not found or is no longer active."))?;
    let items = order_lines(s.db.pool(), &ctx, order_id).await?;
    let t = money::totals(&to_lines(&items), Decimal::ZERO, Decimal::ZERO)?;
    Ok(Reply::ok(json!({"data": {
        "order_id": summary["order_id"], "table_number": summary["table_number"],
        "server_name": summary["server_name"], "order_time": summary["order_time"],
        "subtotal": fmt2(t.subtotal), "tax_amount": fmt2(t.tax), "grand_total": fmt2(t.grand_total),
        "items": items,
    }})))
}

pub async fn ticket_data(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = cashier(&r)?;
    let order_id = r
        .int("order_id")
        .filter(|o| *o > 0)
        .ok_or_else(|| AppError::bad_request("Missing or invalid order_id."))?;
    let summary = scoped(
        &ctx,
        "SELECT o.order_id, rt.table_number, u.name AS server_name FROM orders o \
         JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
         JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND o.order_id = ?",
    )?
    .bind(order_id)
    .fetch_one_json(s.db.pool())
    .await?
    .ok_or_else(|| AppError::not_found("Order not found."))?;
    let items = scoped(
        &ctx,
        "SELECT p.name AS product_name, m.modifier_name, SUM(od.quantity) AS quantity, \
                od.price_at_order + COALESCE(m.modifier_price, 0) AS price_at_order \
         FROM order_details od \
         JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
         LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
         WHERE od.tenant_id = :tenant AND od.order_id = ? AND od.is_cancelled = FALSE \
         GROUP BY p.name, m.modifier_name, od.price_at_order, m.modifier_price \
         ORDER BY MIN(od.added_at)",
    )?
    .bind(order_id)
    .fetch_json(s.db.pool())
    .await?;
    let sub: Decimal = items
        .iter()
        .map(|i| dec(&i["quantity"]) * dec(&i["price_at_order"]))
        .sum();
    let sub = kl_core::money::round2(sub);
    let tax = kl_core::money::round2(sub * money::tax_rate());
    Ok(Reply::ok(json!({"data": {
        "header": {"restaurant_name": "KitchenLink", "order_id": summary["order_id"],
                   "date": chrono::Utc::now().format("%d/%m/%Y %H:%M:%S").to_string(),
                   "table_number": summary["table_number"], "server_name": summary["server_name"]},
        "items": items,
        "totals": {"subtotal": f(sub), "tax": f(tax), "grand_total": f(sub + tax)},
    }})))
}

async fn set_prebill(s: &AppState, r: &Req, to: &'static str) -> Result<(Value, i64)> {
    let (p, ctx) = cashier(r)?;
    let order_id = r
        .int("order_id")
        .filter(|o| *o > 0)
        .ok_or_else(|| AppError::bad_request("Missing order ID."))?;
    let mut tx = s.db.begin().await?;
    let row = scoped(
        &ctx,
        "SELECT o.table_id, rt.table_number, rt.assigned_server_id FROM orders o \
         JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND o.order_id = ? FOR UPDATE",
    )?
    .bind(order_id)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("Order not found or already closed."))?;
    let from = if to == "REQUESTED" {
        "ACTIVE"
    } else {
        "REQUESTED"
    };
    let (n, _) = scoped(
        &ctx,
        "UPDATE restaurant_tables SET pre_bill_status = ?, version = version + 1 \
         WHERE tenant_id = :tenant AND table_id = ? AND pre_bill_status = ?",
    )?
    .bind(to)
    .bind(row["table_id"].as_i64())
    .bind(from)
    .execute(&mut *tx)
    .await?;
    if n == 0 {
        return Err(AppError::not_found(if to == "REQUESTED" {
            "Mesa no encontrada en la lista de ocupadas o el estado ya estaba solicitado."
        } else {
            "La mesa no estaba en estado de solicitud o no está ocupada."
        }));
    }
    let et = if to == "REQUESTED" {
        EventType::PrebillRequested
    } else {
        EventType::PrebillCancelled
    };
    if to == "ACTIVE" {
        audit::record(
            &mut tx,
            &ctx,
            Some(p.user_id),
            AuditAction::PrebillCancelled,
            "order",
            order_id,
            json!({}),
        )
        .await?;
    }
    let ev = kl_events::stage(&mut tx, &ctx, et, Some(p.user_id),
        json!({"order_id": order_id, "table_number": row["table_number"], "server_id": row["assigned_server_id"]})).await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok((row, order_id))
}

pub async fn prebill_request(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (row, _) = set_prebill(&s, &r, "REQUESTED").await?;
    Ok(Reply::message(format!(
        "Estado de cuenta solicitado para la mesa {}.",
        row["table_number"]
    )))
}

pub async fn prebill_cancel(s: Arc<AppState>, r: Req) -> Result<Reply> {
    set_prebill(&s, &r, "ACTIVE").await?;
    Ok(Reply::message("Estado de solicitud de cuenta cancelado."))
}

pub async fn process_payment(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = cashier(&r)?;
    let order_id = r
        .int("order_id")
        .filter(|o| *o > 0)
        .ok_or_else(|| AppError::bad_request("Missing required payment data."))?;
    let payments: Vec<Payment> = match r.field("payments") {
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| AppError::bad_request("Missing required payment data."))?,
        None => vec![],
    };
    let tip = dec(r.field("tip_amount_card").unwrap_or(&json!(0)));
    let discount = dec(r.field("discount_amount").unwrap_or(&json!(0)));
    let courtesy = matches!(r.field("is_courtesy"), Some(Value::Bool(true)))
        || r.int("is_courtesy") == Some(1);
    if payments.is_empty() {
        return Err(AppError::bad_request("Missing required payment data."));
    }
    let idem_key = match r.idempotency_key() {
        Some(k) => Some(k.to_string()),
        None if r.via_legacy_alias => None,
        None => return Err(AppError::bad_request("Falta el header Idempotency-Key.")),
    };

    let mut tx = s.db.begin().await?;
    if let Some(k) = &idem_key {
        let hash = idempotency::request_hash("process_payment", &r.body);
        if let IdemStart::Replay(resp) =
            idempotency::begin(&mut tx, &ctx, k, "process_payment", &hash).await?
        {
            return Ok(Reply::raw(resp.status, resp.body));
        }
    }
    let order = scoped(
        &ctx,
        "SELECT o.order_id, o.table_id, o.status, rt.table_number, rt.client_count, rt.occupied_at, \
                rt.assigned_server_id, u.name AS server_name \
         FROM orders o \
         JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
         JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
         WHERE o.tenant_id = :tenant AND o.order_id = ? FOR UPDATE",
    )?
    .bind(order_id)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("Order or table occupation record not found."))?;
    // Bloquea la mesa (nadie puede agregar productos mientras se cobra).
    scoped(&ctx, "SELECT table_id FROM restaurant_tables WHERE tenant_id = :tenant AND table_id = ? FOR UPDATE")?
        .bind(order["table_id"].as_i64())
        .fetch_optional(&mut *tx)
        .await?;

    let items = order_lines(&mut *tx, &ctx, order_id).await?;
    let t = money::totals(&to_lines(&items), discount, tip)?;
    money::validate_payments(&payments, t.grand_total, courtesy)?;

    let (_, sale_id) = scoped(
        &ctx,
        "INSERT INTO sales_history (tenant_id, branch_id, original_order_id, table_number, client_count, server_name, \
            cashier_id, time_occupied, subtotal, tax_amount, discount_amount, tip_amount_card, grand_total, is_courtesy, payment_methods) \
         VALUES (:tenant, :branch, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?
    .bind(order_id)
    .bind(order["table_number"].as_i64())
    .bind(order["client_count"].as_i64())
    .bind(order["server_name"].as_str().unwrap_or_default())
    .bind(p.user_id.0)
    .bind(order["occupied_at"].as_str().unwrap_or_default())
    .bind(t.subtotal)
    .bind(t.tax)
    .bind(t.discount)
    .bind(t.tip_card)
    .bind(t.grand_total)
    .bind(courtesy)
    .bind(serde_json::to_string(&payments).map_err(|e| AppError::internal(e.to_string()))?)
    .execute(&mut *tx)
    .await?;
    for it in &items {
        scoped(
            &ctx,
            "INSERT INTO sales_history_details (tenant_id, branch_id, sale_id, product_name, modifier_name, quantity, \
                price_at_order, was_cancelled) VALUES (:tenant, :branch, ?, ?, ?, ?, ?, ?)",
        )?
        .bind(sale_id as i64)
        .bind(it["product_name"].as_str().unwrap_or_default())
        .bind(it["modifier_name"].as_str().map(str::to_string))
        .bind(it["quantity"].as_i64().unwrap_or(0))
        .bind(dec(&it["price_at_order"]) + dec(&it["modifier_price"]))
        .bind(it["was_cancelled"].as_i64().unwrap_or(0) == 1)
        .execute(&mut *tx)
        .await?;
    }
    // Igual que el PHP: la ocupación viva se archiva (sales_history) y se libera la mesa.
    scoped(
        &ctx,
        "DELETE FROM order_details WHERE tenant_id = :tenant AND order_id = ?",
    )?
    .bind(order_id)
    .execute(&mut *tx)
    .await?;
    scoped(
        &ctx,
        "DELETE FROM orders WHERE tenant_id = :tenant AND order_id = ?",
    )?
    .bind(order_id)
    .execute(&mut *tx)
    .await?;
    scoped(
        &ctx,
        "DELETE FROM restaurant_tables WHERE tenant_id = :tenant AND table_id = ?",
    )?
    .bind(order["table_id"].as_i64())
    .execute(&mut *tx)
    .await?;
    audit::record(&mut tx, &ctx, Some(p.user_id), AuditAction::PaymentProcessed, "sale", sale_id,
        json!({"order_id": order_id, "grand_total": t.grand_total.to_string(), "discount": t.discount.to_string(),
               "courtesy": courtesy})).await?;
    if t.discount > Decimal::ZERO || courtesy {
        audit::record(
            &mut tx,
            &ctx,
            Some(p.user_id),
            AuditAction::DiscountApplied,
            "sale",
            sale_id,
            json!({"discount": t.discount.to_string(), "courtesy": courtesy}),
        )
        .await?;
    }
    let server = order["assigned_server_id"].clone();
    let mut evs = vec![kl_events::stage(&mut tx, &ctx, EventType::PaymentCompleted, Some(p.user_id),
        json!({"sale_id": sale_id, "order_id": order_id, "table_number": order["table_number"], "server_id": server})).await?];
    evs.push(
        kl_events::stage(
            &mut tx,
            &ctx,
            EventType::TableClosed,
            Some(p.user_id),
            json!({"table_number": order["table_number"], "server_id": server}),
        )
        .await?,
    );
    let body = json!({"success": true, "message": "Account closed and archived successfully.", "new_sale_id": sale_id});
    if let Some(k) = &idem_key {
        idempotency::finish(&mut tx, &ctx, k, 200, &body).await?;
    }
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &evs).await;
    kl_obs::metric(
        "cashier",
        Some(&ctx.tenant_id().to_string()),
        "PaymentsProcessed",
        1.0,
        kl_obs::Unit::Count,
    );
    Ok(Reply::raw(200, body))
}

pub async fn sale_details(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = cashier(&r)?;
    let sale_id = r
        .int("sale_id")
        .filter(|v| *v > 0)
        .ok_or_else(|| AppError::bad_request("Missing or invalid sale_id."))?;
    let sale = scoped(
        &ctx,
        "SELECT sh.original_order_id, sh.table_number, sh.server_name, sh.payment_time, sh.subtotal, sh.discount_amount, \
                sh.tax_amount, sh.tip_amount_card, sh.grand_total, sh.payment_methods, u.name AS cashier_name \
         FROM sales_history sh LEFT JOIN users u ON sh.cashier_id = u.id AND u.tenant_id = :tenant \
         WHERE sh.tenant_id = :tenant AND sh.sale_id = ?",
    )?
    .bind(sale_id)
    .fetch_one_json(s.db.pool())
    .await?
    .ok_or_else(|| AppError::not_found(format!("Sale record not found (ID: {sale_id}).")))?;
    let items = scoped(
        &ctx,
        "SELECT product_name, modifier_name, quantity, price_at_order FROM sales_history_details \
         WHERE tenant_id = :tenant AND sale_id = ? AND was_cancelled = FALSE ORDER BY sale_detail_id",
    )?
    .bind(sale_id)
    .fetch_json(s.db.pool())
    .await?;
    let payments: Value = sale["payment_methods"]
        .as_str()
        .and_then(|p| serde_json::from_str(p).ok())
        .unwrap_or(json!([]));
    let date = sale["payment_time"]
        .as_str()
        .and_then(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S").ok())
        .map(|d| d.format("%d/%m/%Y %H:%M:%S").to_string());
    Ok(Reply::ok(json!({"data": {
        "header": {"restaurant_name": "KitchenLink", "sale_id": sale_id, "order_id": sale["original_order_id"],
                   "date": date, "table_number": sale["table_number"], "server_name": sale["server_name"],
                   "cashier_name": sale["cashier_name"]},
        "items": items,
        "totals": {"subtotal_items": sale["subtotal"], "discount": sale["discount_amount"], "tax": sale["tax_amount"],
                   "grand_total_paid": sale["grand_total"], "tip_card": sale["tip_amount_card"]},
        "payments": payments,
    }})))
}

pub async fn shift_status(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    if !matches!(
        p.role,
        kl_core::Role::Manager | kl_core::Role::Cashier | kl_core::Role::Waiter
    ) {
        return Err(AppError::forbidden("Unauthorized"));
    }
    let ctx = TenantCtx::from_principal(p);
    let row = scoped(
        &ctx,
        "SELECT shift_id, starting_cash FROM cash_shifts WHERE tenant_id = :tenant AND branch_id = :branch AND status = 'OPEN' \
         ORDER BY start_time DESC LIMIT 1",
    )?
    .fetch_one_json(s.db.pool())
    .await?;
    Ok(Reply::ok(match row {
        Some(r) => {
            json!({"status": "OPEN", "shift_id": r["shift_id"], "starting_cash": r["starting_cash"]})
        }
        None => json!({"status": "CLOSED", "shift_id": null, "starting_cash": 0.0}),
    }))
}

/// Serializa apertura/cierre por sucursal bloqueando la fila de `branches`.
async fn lock_branch(tx: &mut kl_db::MySqlConnection, ctx: &TenantCtx) -> Result<()> {
    scoped(ctx, "SELECT branch_id FROM branches WHERE tenant_id = :tenant AND branch_id = :branch FOR UPDATE")?
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::not_found("Sucursal no encontrada."))?;
    Ok(())
}

pub async fn open_shift(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ShiftManage)
        .map_err(|_| AppError::forbidden("Acceso no autorizado."))?;
    let ctx = TenantCtx::from_principal(p);
    let cash = r
        .field("starting_cash")
        .map(dec)
        .filter(|c| *c >= Decimal::ZERO && *c < Decimal::new(10_000_000, 0));
    let Some(cash) = cash else {
        return Err(AppError::bad_request("Monto de fondo de caja inválido."));
    };
    let mut tx = s.db.begin().await?;
    lock_branch(&mut tx, &ctx).await?;
    let open = scoped(&ctx, "SELECT 1 AS x FROM cash_shifts WHERE tenant_id = :tenant AND branch_id = :branch AND status = 'OPEN' LIMIT 1")?
        .fetch_optional(&mut *tx)
        .await?;
    if open.is_some() {
        return Err(AppError::conflict(
            "SHIFT_OPEN",
            "Ya existe un turno abierto. Refresque la página.",
        ));
    }
    let (_, id) = scoped(
        &ctx,
        "INSERT INTO cash_shifts (tenant_id, branch_id, user_id_opened, starting_cash, status) VALUES (:tenant, :branch, ?, ?, 'OPEN')",
    )?
    .bind(p.user_id.0)
    .bind(cash)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::ShiftOpened,
        "shift",
        id,
        json!({"starting_cash": cash.to_string()}),
    )
    .await?;
    let ev = kl_events::stage(
        &mut tx,
        &ctx,
        EventType::ShiftOpened,
        Some(p.user_id),
        json!({"shift_id": id}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::ok(
        json!({"message": "Turno abierto exitosamente.", "new_shift_id": id, "starting_cash": f(cash)}),
    ))
}

async fn shift_summary<'e, E: kl_db::Executor<'e, Database = kl_db::MySql>>(
    ex: E,
    ctx: &TenantCtx,
    start: &str,
) -> Result<ShiftSummary> {
    let rows = scoped(
        ctx,
        "SELECT subtotal, discount_amount, tax_amount, grand_total, tip_amount_card, payment_methods FROM sales_history \
         WHERE tenant_id = :tenant AND branch_id = :branch AND payment_time >= ?",
    )?
    .bind(start)
    .fetch_json(ex)
    .await?;
    let mut sum = ShiftSummary::default();
    for r in rows {
        sum.add_sale(
            dec(&r["subtotal"]),
            dec(&r["discount_amount"]),
            dec(&r["tax_amount"]),
            dec(&r["grand_total"]),
            dec(&r["tip_amount_card"]),
            r["payment_methods"].as_str().unwrap_or("[]"),
        );
    }
    Ok(sum)
}

pub async fn close_shift(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ShiftManage)
        .map_err(|_| AppError::forbidden("Acceso no autorizado."))?;
    let ctx = TenantCtx::from_principal(p);
    let counted = r
        .field("manual_cash_total")
        .filter(|v| v.is_number() || v.as_str().is_some_and(|s| s.parse::<f64>().is_ok()))
        .map(dec);
    let Some(counted) = counted else {
        return Err(AppError::bad_request(
            "Debe proporcionar un conteo de efectivo válido.",
        ));
    };
    let mut tx = s.db.begin().await?;
    lock_branch(&mut tx, &ctx).await?;
    let open_tables = scoped(&ctx, "SELECT COUNT(*) AS n FROM restaurant_tables WHERE tenant_id = :tenant AND branch_id = :branch")?
        .fetch_one_json(&mut *tx)
        .await?
        .and_then(|r| r["n"].as_i64())
        .unwrap_or(0);
    if open_tables > 0 {
        return Err(AppError::conflict(
            "OPEN_ACCOUNTS",
            format!(
                "No se puede cerrar el turno. Aún hay {open_tables} cuenta(s) abierta(s) sin cobrar."
            ),
        ));
    }
    let shift = scoped(
        &ctx,
        "SELECT cs.shift_id, cs.start_time, cs.starting_cash, u.name AS opened_by FROM cash_shifts cs \
         LEFT JOIN users u ON u.id = cs.user_id_opened AND u.tenant_id = :tenant \
         WHERE cs.tenant_id = :tenant AND cs.branch_id = :branch AND cs.status = 'OPEN' ORDER BY cs.start_time DESC LIMIT 1 FOR UPDATE",
    )?
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("No se encontró un turno abierto para cerrar."))?;
    let shift_id = shift["shift_id"].as_i64().unwrap_or(0);
    let starting = dec(&shift["starting_cash"]);
    let sum = shift_summary(
        &mut *tx,
        &ctx,
        shift["start_time"].as_str().unwrap_or_default(),
    )
    .await?;
    let expected = starting + sum.cash_sales;
    scoped(
        &ctx,
        "UPDATE cash_shifts SET end_time = CURRENT_TIMESTAMP, status = 'CLOSED', ending_cash = ?, version = version + 1 \
         WHERE tenant_id = :tenant AND shift_id = ?",
    )?
    .bind(counted)
    .bind(shift_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::ShiftClosed,
        "shift",
        shift_id,
        json!({"counted": counted.to_string(), "expected": expected.to_string()}),
    )
    .await?;
    let ev = kl_events::stage(
        &mut tx,
        &ctx,
        EventType::ShiftClosed,
        Some(p.user_id),
        json!({"shift_id": shift_id}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::ok(json!({
        "message": format!("Turno {shift_id} cerrado exitosamente."),
        "shift_id": shift_id, "user_opened_name": shift["opened_by"], "user_closed_name": p.name,
        "totals": sum.totals_json(), "payments": sum.payments_json(),
        "cash_report": {"starting_cash": f(starting), "total_cash_sales": f(sum.cash_sales), "expected_cash_total": f(expected),
                        "manual_cash_total": f(counted), "difference": f(counted - expected)},
    })))
}

pub async fn current_shift_report(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ShiftManage)
        .map_err(|_| AppError::forbidden("Acceso no autorizado."))?;
    let ctx = TenantCtx::from_principal(p);
    let Some(shift) = scoped(
        &ctx,
        "SELECT shift_id, start_time, starting_cash FROM cash_shifts WHERE tenant_id = :tenant AND branch_id = :branch \
         AND status = 'OPEN' ORDER BY start_time DESC LIMIT 1",
    )?
    .fetch_one_json(s.db.pool())
    .await?
    else {
        return Ok(Reply::raw(200, json!({"success": false, "message": "No se encontró un turno abierto.", "shift_id": null})));
    };
    let starting = dec(&shift["starting_cash"]);
    let sum = shift_summary(
        s.db.pool(),
        &ctx,
        shift["start_time"].as_str().unwrap_or_default(),
    )
    .await?;
    Ok(Reply::ok(json!({
        "message": "Reporte de turno actual generado.", "shift_id": shift["shift_id"], "start_time": shift["start_time"],
        "starting_cash": f(starting), "totals": sum.totals_json(), "payments": sum.payments_json(),
        "cash_report": {"starting_cash": f(starting), "total_cash_sales": f(sum.cash_sales), "expected_cash_total": f(starting + sum.cash_sales)},
    })))
}

pub async fn servers_list(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ShiftManage)
        .map_err(|_| AppError::forbidden("Acceso no autorizado."))?;
    let ctx = TenantCtx::from_principal(p);
    let rows = scoped(
        &ctx,
        "SELECT id, name FROM users WHERE tenant_id = :tenant AND rol_id = 2 ORDER BY name ASC",
    )?
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({"data": rows})))
}

pub async fn server_report(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ShiftManage)
        .map_err(|_| AppError::forbidden("Acceso no autorizado."))?;
    let ctx = TenantCtx::from_principal(p);
    let server_id = r
        .int("server_id")
        .filter(|s| *s > 0)
        .ok_or_else(|| AppError::bad_request("Debe seleccionar un mesero válido."))?;
    let rate = r.field("deduction_rate").map(dec).unwrap_or_default();
    if rate < Decimal::ZERO || rate > Decimal::ONE {
        return Err(AppError::bad_request("Tasa de deducción inválida."));
    }
    let shift = scoped(&ctx, "SELECT shift_id, start_time FROM cash_shifts WHERE tenant_id = :tenant AND branch_id = :branch AND status = 'OPEN' ORDER BY start_time DESC LIMIT 1")?
        .fetch_one_json(s.db.pool())
        .await?
        .ok_or_else(|| AppError::not_found("No se encontró un turno abierto."))?;
    let name = scoped(
        &ctx,
        "SELECT name FROM users WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(server_id)
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["name"].as_str().map(str::to_string))
    .ok_or_else(|| AppError::not_found("Mesero no encontrado."))?;
    let t = scoped(
        &ctx,
        "SELECT COUNT(sale_id) AS sales_count, SUM(subtotal) AS subtotal, SUM(discount_amount) AS discount, \
                SUM(grand_total) AS grand_total, SUM(tip_amount_card) AS card_tips \
         FROM sales_history WHERE tenant_id = :tenant AND branch_id = :branch AND payment_time >= ? AND server_name = ?",
    )?
    .bind(shift["start_time"].as_str().unwrap_or_default())
    .bind(name.as_str())
    .fetch_one_json(s.db.pool())
    .await?
    .unwrap_or(Value::Null);
    let grand = dec(&t["grand_total"]);
    let tips = dec(&t["card_tips"]);
    let deduction = kl_core::money::round2(grand * rate);
    Ok(Reply::ok(json!({
        "message": "Reporte de mesero generado.", "shift_id": shift["shift_id"], "server_name": name,
        "sales_count": t["sales_count"].as_i64().unwrap_or(0), "subtotal": f(dec(&t["subtotal"])), "discount": f(dec(&t["discount"])),
        "grand_total": f(grand), "card_tips": f(tips), "deduction_rate": f(rate), "deduction_amount": f(deduction),
        "final_payout": f(tips - deduction),
    })))
}

pub async fn search_tickets(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ShiftManage)
        .map_err(|_| AppError::forbidden("Acceso no autorizado."))?;
    let ctx = TenantCtx::from_principal(p);
    let rows = if let Some(folio) = r.int("folio").filter(|f| *f > 0) {
        scoped(
            &ctx,
            "SELECT sh.sale_id, sh.payment_time, sh.table_number, sh.server_name, sh.grand_total, u.name AS cashier_name \
             FROM sales_history sh LEFT JOIN users u ON sh.cashier_id = u.id AND u.tenant_id = :tenant \
             WHERE sh.tenant_id = :tenant AND sh.sale_id = ? ORDER BY sh.sale_id DESC LIMIT 100",
        )?
        .bind(folio)
        .fetch_json(s.db.pool())
        .await?
    } else if let (Some(a), Some(b)) = (r.str("start_date"), r.str("end_date")) {
        let parse = |d: &str| {
            chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
                .map_err(|_| AppError::bad_request("Fecha inválida."))
        };
        let (a, b) = (parse(&a)?, parse(&b)?);
        scoped(
            &ctx,
            "SELECT sh.sale_id, sh.payment_time, sh.table_number, sh.server_name, sh.grand_total, u.name AS cashier_name \
             FROM sales_history sh LEFT JOIN users u ON sh.cashier_id = u.id AND u.tenant_id = :tenant \
             WHERE sh.tenant_id = :tenant AND sh.branch_id = :branch AND sh.payment_time >= ? AND sh.payment_time < ? \
             ORDER BY sh.sale_id DESC LIMIT 100",
        )?
        .bind(a)
        .bind(b.succ_opt().unwrap_or(b))
        .fetch_json(s.db.pool())
        .await?
    } else {
        return Ok(Reply::raw(
            200,
            json!({"success": false, "data": [], "message": "No se proporcionaron filtros válidos."}),
        ));
    };
    let msg = if rows.is_empty() {
        "No se encontraron tickets con esos filtros.".to_string()
    } else {
        format!("Tickets encontrados: {}", rows.len())
    };
    Ok(Reply::ok(json!({"data": rows, "message": msg})))
}
