//! Servicio `inventory`: menú, 85/86 y mermas (solo gerente).
//!
//! Alias legados: `manager/menu/*.php` y `manager/waste/waste_api.php` (multiplexado por
//! `action`). Esos PHP respondían errores con HTTP 200 + `success:false`; el alias lo conserva.

use kl_authz::Permission;
use kl_core::money::{Decimal, round2};
use kl_core::{AppError, EventType, Result};
use kl_db::audit::{self, AuditAction};
use kl_db::{Db, ScopedQuery, TenantCtx, scoped};
use kl_events::Publisher;
use kl_http::{Reply, Req, Router, opts};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct AppState {
    pub db: Db,
    pub events: Arc<Publisher>,
}

pub fn router(state: AppState) -> Router<AppState> {
    let l = || opts().legacy_errors_200();
    Router::new("inventory", state)
        .get(
            "/v1/inventory/categories",
            l().alias("/src/api/manager/menu/get_categories.php"),
            categories,
        )
        .post(
            "/v1/inventory/categories",
            l().alias("/src/api/manager/menu/save_category.php"),
            save_category,
        )
        .get(
            "/v1/inventory/categories/{category_id}/products",
            l().alias("/src/api/manager/menu/get_products_by_category.php"),
            products_by_category,
        )
        .get(
            "/v1/inventory/products",
            l().alias("/src/api/manager/menu/get_all_products_flat.php"),
            all_products,
        )
        .post(
            "/v1/inventory/products",
            l().alias("/src/api/manager/menu/save_product.php"),
            save_product,
        )
        .post(
            "/v1/inventory/products/status",
            l().alias("/src/api/manager/menu/toggle_product_status.php"),
            toggle_product,
        )
        .get(
            "/v1/inventory/modifier-groups",
            l().alias("/src/api/manager/menu/get_modifier_groups.php"),
            modifier_groups,
        )
        .post(
            "/v1/inventory/modifier-groups",
            l().alias("/src/api/manager/menu/save_modifier_group.php"),
            save_modifier_group,
        )
        .get(
            "/v1/inventory/modifier-groups/{group_id}/modifiers",
            l().alias("/src/api/manager/menu/get_modifiers_by_group.php"),
            modifiers_by_group,
        )
        .post(
            "/v1/inventory/modifiers",
            l().alias("/src/api/manager/menu/save_modifier.php"),
            save_modifier,
        )
        .post(
            "/v1/inventory/modifiers/status",
            l().alias("/src/api/manager/menu/toggle_modifier_status.php"),
            toggle_modifier,
        )
        .post(
            "/v1/inventory/waste",
            l().alias("/src/api/manager/waste/waste_api.php"),
            waste_api,
        )
        .get("/v1/inventory/waste/open-orders", l(), |s, r| {
            waste_dispatch(s, r, "get_open_orders".to_string())
        })
        .get("/v1/inventory/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

fn manager(r: &Req, msg: &'static str) -> Result<TenantCtx> {
    let p = r.principal()?;
    p.require(Permission::MenuManage)
        .map_err(|_| AppError::forbidden(msg))?;
    Ok(TenantCtx::from_principal(p))
}

fn dec(v: Option<&Value>) -> Option<Decimal> {
    match v? {
        Value::Number(n) => n.to_string().parse().ok(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// `stock_quantity`: vacío o null = infinito (NULL); número ≥ 0.
fn stock_arg(v: Option<&Value>) -> Result<Option<i64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => s
            .trim()
            .parse::<i64>()
            .map(Some)
            .map_err(|_| AppError::bad_request("Stock inválido.")),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| AppError::bad_request("Stock inválido.")),
        _ => Err(AppError::bad_request("Stock inválido.")),
    }
    .and_then(|s| match s {
        Some(x) if x < 0 => Err(AppError::bad_request("El stock no puede ser negativo.")),
        other => Ok(other),
    })
}

fn clean_name(r: &Req, field: &str, required_msg: &'static str) -> Result<String> {
    let n = r.str(field).unwrap_or_default().trim().to_string();
    if n.is_empty() {
        return Err(AppError::bad_request(required_msg));
    }
    if n.chars().count() > 100 {
        return Err(AppError::bad_request("El nombre es demasiado largo."));
    }
    Ok(n)
}

pub async fn categories(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let ctx = manager(&r, "No autorizado")?;
    let rows = scoped(
        &ctx,
        "SELECT category_id, category_name, preparation_area FROM menu_categories WHERE tenant_id = :tenant \
         ORDER BY display_order ASC, category_name ASC",
    )?
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({"categories": rows})))
}

pub async fn save_category(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let ctx = manager(&r, "No autorizado")?;
    let name = clean_name(&r, "name", "El nombre es obligatorio")?;
    let area = r.str("preparation_area").unwrap_or_else(|| "COCINA".into());
    if area != "COCINA" && area != "BARRA" {
        return Err(AppError::bad_request("Área de preparación inválida."));
    }
    let res = match r.int("id").filter(|i| *i > 0) {
        Some(id) => scoped(&ctx, "UPDATE menu_categories SET category_name = ?, preparation_area = ? WHERE tenant_id = :tenant AND category_id = ?")?
            .bind(name.as_str()).bind(area.as_str()).bind(id).execute(s.db.pool()).await,
        None => scoped(&ctx, "INSERT INTO menu_categories (tenant_id, branch_id, category_name, preparation_area) VALUES (:tenant, :branch, ?, ?)")?
            .bind(name.as_str()).bind(area.as_str()).execute(s.db.pool()).await,
    };
    match res {
        Ok(_) => Ok(Reply::ok(json!({}))),
        Err(e) if e.code == "DUPLICATE" => Err(AppError::conflict(
            "DUPLICATE",
            "Ya existe una categoría con ese nombre.",
        )),
        Err(e) => Err(e),
    }
}

pub async fn products_by_category(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let ctx = manager(&r, "No autorizado")?;
    let cat = r.int("category_id").unwrap_or(0);
    let rows = scoped(
        &ctx,
        "SELECT p.product_id, p.name, p.price, p.is_available, p.modifier_group_id, p.stock_quantity, m.group_name AS modifier_group_name \
         FROM products p LEFT JOIN modifier_groups m ON p.modifier_group_id = m.group_id AND m.tenant_id = :tenant \
         WHERE p.tenant_id = :tenant AND p.category_id = ? ORDER BY p.name ASC",
    )?
    .bind(cat)
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({"products": rows})))
}

pub async fn all_products(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let ctx = manager(&r, "No autorizado")?;
    let rows = scoped(
        &ctx,
        "SELECT p.product_id, p.name, p.price, p.category_id, p.is_available, p.stock_quantity, m.group_name AS modifier_group_name \
         FROM products p LEFT JOIN modifier_groups m ON p.modifier_group_id = m.group_id AND m.tenant_id = :tenant \
         WHERE p.tenant_id = :tenant AND p.is_available = 1 ORDER BY p.name ASC",
    )?
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({"products": rows})))
}

pub async fn save_product(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = manager(&r, "No autorizado")?;
    let name = clean_name(&r, "name", "Datos inválidos")?;
    let price = dec(r.field("price"))
        .filter(|p| *p >= Decimal::ZERO && *p < Decimal::new(1_000_000, 0))
        .ok_or_else(|| AppError::bad_request("Datos inválidos"))?;
    let price = round2(price);
    let cat = r.int("category_id").filter(|c| *c > 0);
    let group = r.int("modifier_group_id").filter(|g| *g > 0);
    let stock = stock_arg(r.field("stock_quantity"))?;
    let mut tx = s.db.begin().await?;
    if let Some(g) = group {
        scoped(
            &ctx,
            "SELECT group_id FROM modifier_groups WHERE tenant_id = :tenant AND group_id = ?",
        )?
        .bind(g)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::bad_request("Grupo de modificadores inválido."))?;
    }
    let id = match r.int("id").filter(|i| *i > 0) {
        Some(id) => {
            let old = scoped(&ctx, "SELECT price FROM products WHERE tenant_id = :tenant AND product_id = ? FOR UPDATE")?
                .bind(id).fetch_one_json(&mut *tx).await?.ok_or_else(|| AppError::not_found("Producto no encontrado."))?;
            scoped(&ctx, "UPDATE products SET name = ?, price = ?, modifier_group_id = ?, stock_quantity = ?, \
                    is_available = IF(? IS NOT NULL AND ? = 0, 0, is_available) WHERE tenant_id = :tenant AND product_id = ?")?
                .bind(name.as_str()).bind(price).bind(group).bind(stock).bind(stock).bind(stock).bind(id)
                .execute(&mut *tx).await?;
            let old_price: Decimal = old["price"]
                .as_str()
                .and_then(|v| v.parse().ok())
                .unwrap_or_default();
            if old_price != price {
                audit::record(
                    &mut tx,
                    &ctx,
                    Some(p.user_id),
                    AuditAction::MenuPriceChanged,
                    "product",
                    id,
                    json!({"from": old_price.to_string(), "to": price.to_string()}),
                )
                .await?;
            }
            id
        }
        None => {
            let cat = cat.ok_or_else(|| AppError::bad_request("Datos inválidos"))?;
            scoped(&ctx, "SELECT category_id FROM menu_categories WHERE tenant_id = :tenant AND category_id = ?")?
                .bind(cat).fetch_optional(&mut *tx).await?.ok_or_else(|| AppError::bad_request("Categoría inválida."))?;
            scoped(&ctx, "INSERT INTO products (tenant_id, branch_id, name, price, category_id, modifier_group_id, stock_quantity, is_available) \
                    VALUES (:tenant, :branch, ?, ?, ?, ?, ?, 1)")?
                .bind(name.as_str()).bind(price).bind(cat).bind(group).bind(stock)
                .execute(&mut *tx).await?.1 as i64
        }
    };
    let ev = kl_events::stage(
        &mut tx,
        &ctx,
        EventType::MenuStockChanged,
        Some(p.user_id),
        json!({"product_id": id, "remaining": stock}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::ok(json!({})))
}

async fn toggle(s: &AppState, r: &Req, table: &'static str) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = manager(r, "No autorizado")?;
    let id = r
        .int("id")
        .filter(|i| *i > 0)
        .ok_or_else(|| AppError::bad_request("Datos inválidos"))?;
    let status = r
        .int("status")
        .filter(|v| *v == 0 || *v == 1)
        .ok_or_else(|| AppError::bad_request("Datos inválidos"))?;
    let mut tx = s.db.begin().await?;
    let sql: &'static str = if table == "products" {
        "UPDATE products SET is_available = ? WHERE tenant_id = :tenant AND product_id = ?"
    } else {
        "UPDATE modifiers SET is_active = ? WHERE tenant_id = :tenant AND modifier_id = ?"
    };
    let (n, _) = ScopedQuery::new(&ctx, sql)?
        .bind(status)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if n == 0 {
        return Err(AppError::not_found("Error al actualizar"));
    }
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::StockChanged,
        table,
        id,
        json!({"available": status == 1}),
    )
    .await?;
    let key = if table == "products" {
        "product_id"
    } else {
        "modifier_id"
    };
    let ev = kl_events::stage(
        &mut tx,
        &ctx,
        EventType::MenuStockChanged,
        Some(p.user_id),
        json!({key: id, "available": status == 1}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::ok(json!({})))
}

pub async fn toggle_product(s: Arc<AppState>, r: Req) -> Result<Reply> {
    toggle(&s, &r, "products").await
}

pub async fn toggle_modifier(s: Arc<AppState>, r: Req) -> Result<Reply> {
    toggle(&s, &r, "modifiers").await
}

pub async fn modifier_groups(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let ctx = manager(&r, "No autorizado")?;
    let rows = scoped(&ctx, "SELECT group_id, group_name FROM modifier_groups WHERE tenant_id = :tenant ORDER BY group_name ASC")?
        .fetch_json(s.db.pool()).await?;
    Ok(Reply::ok(json!({"groups": rows})))
}

pub async fn save_modifier_group(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let ctx = manager(&r, "No autorizado")?;
    let name = clean_name(&r, "name", "Nombre requerido")?;
    match r.int("id").filter(|i| *i > 0) {
        Some(id) => scoped(&ctx, "UPDATE modifier_groups SET group_name = ? WHERE tenant_id = :tenant AND group_id = ?")?
            .bind(name.as_str()).bind(id).execute(s.db.pool()).await?,
        None => scoped(&ctx, "INSERT INTO modifier_groups (tenant_id, branch_id, group_name) VALUES (:tenant, :branch, ?)")?
            .bind(name.as_str()).execute(s.db.pool()).await?,
    };
    Ok(Reply::ok(json!({})))
}

pub async fn modifiers_by_group(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let ctx = manager(&r, "No autorizado")?;
    let g = r.int("group_id").unwrap_or(0);
    let rows = scoped(
        &ctx,
        "SELECT modifier_id, modifier_name, modifier_price, is_active, stock_quantity FROM modifiers \
         WHERE tenant_id = :tenant AND group_id = ? ORDER BY modifier_name ASC",
    )?
    .bind(g)
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({"modifiers": rows})))
}

pub async fn save_modifier(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let ctx = manager(&r, "No autorizado")?;
    let name = clean_name(&r, "name", "Nombre de opción requerido")?;
    let price = round2(dec(r.field("price")).unwrap_or_default());
    if price < Decimal::ZERO {
        return Err(AppError::bad_request("Precio inválido."));
    }
    let stock = stock_arg(r.field("stock_quantity"))?;
    match r.int("id").filter(|i| *i > 0) {
        Some(id) => scoped(&ctx, "UPDATE modifiers SET modifier_name = ?, modifier_price = ?, stock_quantity = ? WHERE tenant_id = :tenant AND modifier_id = ?")?
            .bind(name.as_str()).bind(price).bind(stock).bind(id).execute(s.db.pool()).await?,
        None => {
            let g = r.int("group_id").filter(|g| *g > 0).ok_or_else(|| AppError::bad_request("Grupo inválido."))?;
            scoped(&ctx, "SELECT group_id FROM modifier_groups WHERE tenant_id = :tenant AND group_id = ?")?
                .bind(g).fetch_optional(s.db.pool()).await?.ok_or_else(|| AppError::bad_request("Grupo inválido."))?;
            scoped(&ctx, "INSERT INTO modifiers (tenant_id, branch_id, group_id, modifier_name, modifier_price, stock_quantity, is_active) \
                    VALUES (:tenant, :branch, ?, ?, ?, ?, 1)")?
                .bind(g).bind(name.as_str()).bind(price).bind(stock).execute(s.db.pool()).await?
        }
    };
    Ok(Reply::ok(json!({})))
}

pub const WASTE_REASONS: [&str; 5] = [
    "expired",
    "kitchen_error",
    "waiter_error",
    "damaged",
    "other",
];

/// `waste_api.php` multiplexado por `action`.
pub async fn waste_api(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let action = r.str("action").unwrap_or_default();
    waste_dispatch(s, r, action).await
}

async fn waste_dispatch(s: Arc<AppState>, r: Req, action: String) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::WasteManage)
        .map_err(|_| AppError::forbidden("Acceso denegado. Solo gerentes."))?;
    let ctx = TenantCtx::from_principal(p);
    match action.as_str() {
        "get_open_orders" => {
            let rows = scoped(
                &ctx,
                "SELECT o.order_id, rt.table_number, u.name AS server_name, o.order_time, SUM(od.quantity * od.price_at_order) AS total \
                 FROM orders o \
                 JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
                 JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
                 JOIN order_details od ON od.order_id = o.order_id AND od.tenant_id = :tenant \
                 WHERE o.tenant_id = :tenant AND rt.branch_id = :branch AND o.status = 'PENDING' AND od.is_cancelled = 0 \
                 GROUP BY o.order_id, rt.table_number, u.name, o.order_time ORDER BY o.order_time ASC",
            )?
            .fetch_json(s.db.pool())
            .await?;
            Ok(Reply::ok(json!({"orders": rows})))
        }
        "get_order_items" => {
            let order_id = r
                .int("order_id")
                .filter(|o| *o > 0)
                .ok_or_else(|| AppError::bad_request("order_id inválido."))?;
            let order = scoped(
                &ctx,
                "SELECT o.order_id, rt.table_number, u.name AS server_name, o.order_time FROM orders o \
                 JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
                 JOIN users u ON o.server_id = u.id AND u.tenant_id = :tenant \
                 WHERE o.tenant_id = :tenant AND o.order_id = ? AND o.status = 'PENDING'",
            )?
            .bind(order_id)
            .fetch_one_json(s.db.pool())
            .await?
            .ok_or_else(|| AppError::not_found("Orden no encontrada o ya cerrada."))?;
            let items = scoped(
                &ctx,
                "SELECT od.detail_id, p.name AS product_name, od.quantity, od.price_at_order AS current_price, p.price AS catalog_price, \
                        od.special_notes, m.modifier_name, od.item_status \
                 FROM order_details od JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
                 LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
                 WHERE od.tenant_id = :tenant AND od.order_id = ? AND od.is_cancelled = 0 ORDER BY od.added_at ASC",
            )?
            .bind(order_id)
            .fetch_json(s.db.pool())
            .await?;
            Ok(Reply::ok(json!({"order": order, "items": items})))
        }
        "register_waste" => {
            let order_id = r
                .int("order_id")
                .filter(|o| *o > 0)
                .ok_or_else(|| AppError::bad_request("order_id inválido."))?;
            let ids: Vec<i64> = r
                .field("detail_ids")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_i64().or_else(|| x.as_str()?.parse().ok()))
                        .filter(|i| *i > 0)
                        .collect()
                })
                .unwrap_or_default();
            if ids.is_empty() {
                return Err(AppError::bad_request("Selecciona al menos un producto."));
            }
            let reason = r.str("waste_reason").unwrap_or_default();
            if !WASTE_REASONS.contains(&reason.as_str()) {
                return Err(AppError::bad_request("Motivo no válido."));
            }
            let notes = r
                .str("notes")
                .unwrap_or_default()
                .trim()
                .chars()
                .take(200)
                .collect::<String>();
            let mut tx = s.db.begin().await?;
            let q = ScopedQuery::new_with_in_list(&ctx,
                "SELECT detail_id, preparation_area FROM order_details WHERE tenant_id = :tenant AND order_id = ? AND is_cancelled = 0 \
                 AND detail_id IN ({in}) FOR UPDATE", ids.len())?.bind(order_id);
            let found = ids
                .iter()
                .fold(q, |q, i| q.bind(*i))
                .fetch_json(&mut *tx)
                .await?;
            if found.len() != ids.len() {
                return Err(AppError::bad_request(
                    "Algunos ítems no se encontraron o ya estaban cancelados.",
                ));
            }
            let note = format!(
                "[MERMA] {reason}{}",
                if notes.is_empty() {
                    String::new()
                } else {
                    format!(": {notes}")
                }
            );
            let q = ScopedQuery::new_with_in_list(&ctx,
                "UPDATE order_details SET is_cancelled = 1, cancellation_reason = ?, waste_price = price_at_order, \
                    price_at_order = 0.00, is_waste = 1, waste_reason = ?, waste_recorded_by = ?, waste_recorded_at = NOW() \
                 WHERE tenant_id = :tenant AND order_id = ? AND is_cancelled = 0 AND detail_id IN ({in})", ids.len())?
                .bind(note.as_str()).bind(reason.as_str()).bind(p.user_id.0).bind(order_id);
            let (n, _) = ids
                .iter()
                .fold(q, |q, i| q.bind(*i))
                .execute(&mut *tx)
                .await?;
            if n == 0 {
                return Err(AppError::bad_request("No se pudo actualizar ningún ítem."));
            }
            scoped(&ctx, "UPDATE orders o SET o.total = COALESCE((SELECT SUM((od.price_at_order + COALESCE(m.modifier_price, 0)) * od.quantity) \
                    FROM order_details od LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
                    WHERE od.tenant_id = :tenant AND od.order_id = ? AND od.is_cancelled = 0), 0) WHERE o.tenant_id = :tenant AND o.order_id = ?")?
                .bind(order_id).bind(order_id).execute(&mut *tx).await?;
            audit::record(
                &mut tx,
                &ctx,
                Some(p.user_id),
                AuditAction::WasteRecorded,
                "order",
                order_id,
                json!({"detail_ids": ids, "reason": reason, "notes": notes}),
            )
            .await?;
            let areas: Vec<Value> = found
                .iter()
                .map(|f| f["preparation_area"].clone())
                .collect();
            let ev = kl_events::stage(
                &mut tx,
                &ctx,
                EventType::ItemCancelled,
                Some(p.user_id),
                json!({"order_id": order_id, "areas": areas, "waste": true}),
            )
            .await?;
            kl_db::commit(tx).await?;
            s.events.flush(&s.db, &ctx, &[ev]).await;
            Ok(Reply::ok(json!({
                "message": format!("Se registraron {n} merma(s) correctamente. El cargo fue eliminado de la cuenta del cliente."),
                "affected": n,
            })))
        }
        "get_waste_report" => {
            let parse = |k: &str| {
                r.str(k)
                    .and_then(|d| chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
            };
            let (Some(a), Some(b)) = (parse("start_date"), parse("end_date")) else {
                return Err(AppError::bad_request(
                    "Se requieren fecha_inicio y fecha_fin.",
                ));
            };
            if (b - a).num_days() > 366 || b < a {
                return Err(AppError::bad_request(
                    "Rango de fechas inválido (máximo 1 año; para más, usa exportación).",
                ));
            }
            let end = b.succ_opt().unwrap_or(b);
            let mut records = scoped(&ctx,
                "SELECT od.waste_recorded_at AS waste_date, p.name AS product_name, od.quantity, od.waste_price AS unit_price, \
                        (od.quantity * od.waste_price) AS total_waste_value, od.waste_reason, od.cancellation_reason AS notes, \
                        u.name AS recorded_by, rt.table_number, 'open' AS source \
                 FROM order_details od JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
                 JOIN orders o ON od.order_id = o.order_id AND o.tenant_id = :tenant \
                 JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
                 LEFT JOIN users u ON od.waste_recorded_by = u.id AND u.tenant_id = :tenant \
                 WHERE od.tenant_id = :tenant AND od.is_waste = 1 AND od.waste_recorded_at >= ? AND od.waste_recorded_at < ?")?
                .bind(a).bind(end).fetch_json(s.db.pool()).await?;
            records.extend(scoped(&ctx,
                "SELECT sh.payment_time AS waste_date, shd.product_name, shd.quantity, shd.waste_price AS unit_price, \
                        (shd.quantity * shd.waste_price) AS total_waste_value, shd.waste_reason, NULL AS notes, NULL AS recorded_by, \
                        NULL AS table_number, 'history' AS source \
                 FROM sales_history_details shd JOIN sales_history sh ON shd.sale_id = sh.sale_id AND sh.tenant_id = :tenant \
                 WHERE shd.tenant_id = :tenant AND shd.is_waste = 1 AND sh.payment_time >= ? AND sh.payment_time < ?")?
                .bind(a).bind(end).fetch_json(s.db.pool()).await?);
            records.sort_by(|x, y| y["waste_date"].as_str().cmp(&x["waste_date"].as_str()));
            let items: i64 = records
                .iter()
                .map(|r| r["quantity"].as_i64().unwrap_or(0))
                .sum();
            let value: Decimal = records
                .iter()
                .map(|r| dec(Some(&r["total_waste_value"])).unwrap_or_default())
                .sum();
            Ok(Reply::ok(
                json!({"records": records, "count": records.len(), "total_items": items,
                                "total_value": format!("{:.2}", round2(value))}),
            ))
        }
        other => Err(AppError::bad_request(format!(
            "Acción '{other}' no reconocida."
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stock_parsing() {
        assert_eq!(stock_arg(None).unwrap(), None);
        assert_eq!(stock_arg(Some(&json!(""))).unwrap(), None);
        assert_eq!(stock_arg(Some(&json!("5"))).unwrap(), Some(5));
        assert_eq!(stock_arg(Some(&json!(0))).unwrap(), Some(0));
        assert!(stock_arg(Some(&json!(-1))).is_err());
        assert!(stock_arg(Some(&json!("abc"))).is_err());
    }
}
