//! Menú para el TPV del mesero (lecturas).

use crate::AppState;
use kl_authz::Permission;
use kl_core::{AppError, Result};
use kl_db::scoped;
use kl_http::{Reply, Req};
use serde_json::json;
use std::sync::Arc;

/// Categorías (antes renderizadas por la interfaz anterior).
pub async fn categories(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::MenuRead)?;
    let ctx = AppState::ctx(p);
    let rows = scoped(
        &ctx,
        "SELECT category_id, category_name, display_order, preparation_area FROM menu_categories \
         WHERE tenant_id = :tenant ORDER BY display_order ASC, category_name ASC",
    )?
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({ "categories": rows })))
}

pub async fn products_by_category(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    // PHP: solo mesero o gerente (401 'No autorizado.').
    if !matches!(p.role, kl_core::Role::Waiter | kl_core::Role::Manager) {
        return Err(AppError::unauthorized("No autorizado."));
    }
    let ctx = AppState::ctx(p);
    let cat = r
        .int("category_id")
        .filter(|c| *c > 0)
        .ok_or_else(|| AppError::bad_request("ID de categoría inválido."))?;
    let mut rows = scoped(
        &ctx,
        "SELECT p.product_id, p.name, p.price, p.modifier_group_id, p.is_available, p.stock_quantity, \
                mc.preparation_area \
         FROM products p \
         JOIN menu_categories mc ON mc.category_id = p.category_id AND mc.tenant_id = :tenant \
         WHERE p.tenant_id = :tenant AND p.category_id = ? \
         ORDER BY p.name ASC",
    )?
    .bind(cat)
    .fetch_json(s.db.pool())
    .await?;
    // "Quedan N" descuenta lo que otros meseros ya apartaron en su comanda.
    crate::holds::apply_to_rows(&s, p, kl_ddb::HoldKind::Product, "product_id", &mut rows).await;
    Ok(Reply::ok(json!({ "products": rows })))
}

pub async fn modifiers(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    if !matches!(p.role, kl_core::Role::Waiter | kl_core::Role::Manager) {
        return Err(AppError::unauthorized("No autorizado."));
    }
    let ctx = AppState::ctx(p);
    let group = r
        .int("group_id")
        .filter(|g| *g > 0)
        .ok_or_else(|| AppError::bad_request("ID de grupo de modificador inválido."))?;
    let mut mods = scoped(
        &ctx,
        "SELECT modifier_id, modifier_name, modifier_price, is_active, stock_quantity FROM modifiers \
         WHERE tenant_id = :tenant AND group_id = ? ORDER BY modifier_price ASC, modifier_name ASC",
    )?
    .bind(group)
    .fetch_json(s.db.pool())
    .await?;
    crate::holds::apply_to_rows(&s, p, kl_ddb::HoldKind::Modifier, "modifier_id", &mut mods).await;
    let name = scoped(
        &ctx,
        "SELECT group_name FROM modifier_groups WHERE tenant_id = :tenant AND group_id = ?",
    )?
    .bind(group)
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["group_name"].as_str().map(str::to_string))
    .unwrap_or_else(|| "Opción Requerida".into());
    Ok(Reply::ok(json!({ "modifiers": mods, "group_name": name })))
}

/// Escapa comodines de LIKE (el PHP no lo hacía: buscar "%" listaba todo).
pub fn like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 2);
    out.push('%');
    for c in q.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

pub async fn search(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::MenuRead)?;
    let ctx = AppState::ctx(p);
    let q = r.str("query").unwrap_or_default();
    let q = q.trim();
    if q.is_empty() {
        return Ok(Reply::ok(json!({ "products": [] })));
    }
    if q.chars().count() > 100 {
        return Err(AppError::bad_request("Búsqueda demasiado larga."));
    }
    let rows = scoped(
        &ctx,
        "SELECT p.product_id, p.name, p.price, p.category_id, p.modifier_group_id, mc.category_name \
         FROM products p \
         JOIN menu_categories mc ON mc.category_id = p.category_id AND mc.tenant_id = :tenant \
         WHERE p.tenant_id = :tenant AND p.is_available = TRUE AND p.name LIKE ? \
         ORDER BY p.name ASC LIMIT 10",
    )?
    .bind(like_pattern(q))
    .fetch_json(s.db.pool())
    .await?;
    // Mismo formato que la búsqueda de productos (id/price numéricos).
    let products: Vec<_> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r["product_id"],
                "name": r["name"],
                "price": r["price"].as_str().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0),
                "category_id": r["category_id"],
                "category_name": r["category_name"],
                "modifier_group_id": r["modifier_group_id"],
            })
        })
        .collect();
    Ok(Reply::ok(json!({ "products": products })))
}

#[cfg(test)]
mod tests {
    use super::like_pattern;

    #[test]
    fn like_escapes_wildcards() {
        assert_eq!(like_pattern("chila"), "%chila%");
        assert_eq!(like_pattern("100%"), "%100\\%%");
        assert_eq!(like_pattern("a_b"), "%a\\_b%");
    }
}
