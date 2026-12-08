//! Apartados de stock limitado (85) mientras el mesero arma la comanda. ADR-0024.
//!
//! El TPV envía el estado completo de su carrito sin enviar (`POST /v1/orders/holds`); el
//! servidor aparta hasta lo que queda (`stock - apartado por otros`) y responde lo concedido. Así
//! dos meseros no pueden tomar la última pieza y el envío ya no falla por stock: lo apartado es
//! tuyo hasta enviar, quitarlo, salir de la mesa o 15 minutos sin actividad.
//! Cada cambio publica `menu.stock_changed` para que los demás TPV vean "Quedan N" al instante.

use crate::AppState;
use kl_authz::{Permission, Principal};
use kl_core::{AppError, EventType, Result};
use kl_db::{TenantCtx, scoped};
use kl_ddb::{HoldKind, Holds};
use kl_http::{Reply, Req};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Titular de un apartado: el mesero en una mesa.
pub fn holder(p: &Principal, table_number: i64) -> String {
    format!("{}:{table_number}", p.user_id.0)
}

#[derive(Debug, Deserialize)]
struct InHold {
    kind: String,
    #[serde(default)]
    id: i64,
    #[serde(default)]
    quantity: i64,
}

/// Stock y disponibilidad actuales en MySQL. `None` = sin límite (no se aparta).
async fn stock_of(
    s: &AppState,
    ctx: &TenantCtx,
    kind: HoldKind,
    id: i64,
) -> Result<(bool, Option<i64>, String)> {
    let sql = match kind {
        HoldKind::Product => {
            "SELECT is_available AS ok, stock_quantity AS q, name FROM products WHERE tenant_id = :tenant AND product_id = ?"
        }
        HoldKind::Modifier => {
            "SELECT is_active AS ok, stock_quantity AS q, modifier_name AS name FROM modifiers WHERE tenant_id = :tenant AND modifier_id = ?"
        }
    };
    let row = scoped(ctx, sql)?
        .bind(id)
        .fetch_one_json(s.db.pool())
        .await?
        .ok_or_else(|| AppError::bad_request("Producto no encontrado."))?;
    Ok((
        row["ok"].as_i64() != Some(0),
        row["q"].as_i64(),
        row["name"].as_str().unwrap_or_default().to_string(),
    ))
}

/// Publica `menu.stock_changed` (outbox + flush) para refrescar los TPV.
pub async fn notify(s: &AppState, ctx: &TenantCtx, p: &Principal, keys: &[(HoldKind, i64)]) {
    if keys.is_empty() {
        return;
    }
    let run = async {
        let mut tx = s.db.begin().await?;
        let mut ids = vec![];
        for &(kind, id) in keys {
            let field = if kind == HoldKind::Product {
                "product_id"
            } else {
                "modifier_id"
            };
            ids.push(
                kl_events::stage(
                    &mut tx,
                    ctx,
                    EventType::MenuStockChanged,
                    Some(p.user_id),
                    json!({ field: id, "hold": true }),
                )
                .await?,
            );
        }
        kl_db::commit(tx).await?;
        s.flush(ctx, &ids).await;
        Ok::<_, AppError>(())
    };
    if let Err(e) = run.await {
        tracing::warn!(error = %e, "no se pudo notificar el cambio de apartados");
    }
}

/// Libera lo que el mesero tenía apartado en la mesa (al entrar de nuevo, salir o enviar).
pub async fn release(s: &AppState, ctx: &TenantCtx, p: &Principal, table_number: i64) {
    let Some(h) = &s.holds else { return };
    match h
        .release_holder(p.tenant_id, &holder(p, table_number))
        .await
    {
        Ok(keys) => notify(s, ctx, p, &keys).await,
        Err(e) => tracing::warn!(error = %e, "no se pudieron liberar apartados"),
    }
}

fn holds(s: &AppState) -> Result<&Arc<Holds>> {
    s.holds
        .as_ref()
        .ok_or_else(|| AppError::internal("apartados no configurados"))
}

/// `POST /v1/orders/holds` — `{table_number, items: [{kind: "product"|"modifier", id, quantity}]}`.
pub async fn sync(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::OrderSend)?;
    let ctx = AppState::ctx(p);
    let table_number = r
        .int("table_number")
        .filter(|n| *n > 0)
        .ok_or_else(|| AppError::bad_request("Mesa inválida."))?;
    let items: Vec<InHold> = match r.field("items") {
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| AppError::bad_request("Datos inválidos."))?,
        None => vec![],
    };
    if items.len() > 200 {
        return Err(AppError::bad_request("Demasiados productos."));
    }
    let server = scoped(
        &ctx,
        "SELECT assigned_server_id FROM restaurant_tables WHERE tenant_id = :tenant AND branch_id = :branch AND table_number = ?",
    )?
    .bind(table_number)
    .fetch_one_json(s.db.pool())
    .await?
    .ok_or_else(|| AppError::gone("TABLE_CLOSED", "La mesa ya no está activa."))?;
    p.require_table_access(server["assigned_server_id"].as_i64().unwrap_or(0))?;

    let h = holds(&s)?;
    let who = holder(p, table_number);
    let mut desired: BTreeMap<(HoldKind, i64), i64> = BTreeMap::new();
    for it in &items {
        let kind = match it.kind.as_str() {
            "product" => HoldKind::Product,
            "modifier" => HoldKind::Modifier,
            _ => return Err(AppError::bad_request("Tipo inválido.")),
        };
        if it.id <= 0 || !(0..=500).contains(&it.quantity) {
            return Err(AppError::bad_request("Cantidad inválida."));
        }
        *desired.entry((kind, it.id)).or_default() += it.quantity;
    }
    // Lo que ya no está en el carrito se libera.
    for k in h.of_holder(p.tenant_id, &who).await? {
        desired.entry(k).or_insert(0);
    }

    let mut out = vec![];
    let mut touched = vec![];
    for (&(kind, id), &want) in &desired {
        let (ok, stock, name) = stock_of(&s, &ctx, kind, id).await?;
        let granted = match (ok, stock) {
            (false, _) => {
                h.set(p.tenant_id, kind, id, &who, 0, 0).await?;
                0
            }
            (true, None) => want, // sin límite
            (true, Some(q)) => h.set(p.tenant_id, kind, id, &who, want, q).await?,
        };
        if stock.is_some() || !ok {
            touched.push((kind, id));
        }
        let available = match stock {
            Some(q) => Some(
                (q - h
                    .totals(p.tenant_id, &[(kind, id)])
                    .await?
                    .get(&(kind, id))
                    .copied()
                    .unwrap_or(0))
                .max(0),
            ),
            None => None,
        };
        out.push(json!({
            "kind": if kind == HoldKind::Product { "product" } else { "modifier" },
            "id": id, "name": name, "requested": want, "granted": granted,
            "available": available, "sold_out": !ok || stock.is_some_and(|q| q <= 0),
        }));
    }
    notify(&s, &ctx, p, &touched).await;
    Ok(Reply::ok(json!({ "items": out })))
}

/// Resta lo apartado (por todos) al `stock_quantity` de cada fila con stock limitado.
pub async fn apply_to_rows(
    s: &AppState,
    p: &Principal,
    kind: HoldKind,
    id_field: &str,
    rows: &mut [Value],
) {
    let Some(h) = &s.holds else { return };
    let keys: Vec<(HoldKind, i64)> = rows
        .iter()
        .filter(|r| r["stock_quantity"].as_i64().is_some())
        .filter_map(|r| r[id_field].as_i64().map(|id| (kind, id)))
        .collect();
    if keys.is_empty() {
        return;
    }
    let totals = match h.totals(p.tenant_id, &keys).await {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(error = %e, "no se pudieron leer apartados; se muestra el stock sin descontar");
            return;
        }
    };
    for r in rows.iter_mut() {
        let (Some(q), Some(id)) = (r["stock_quantity"].as_i64(), r[id_field].as_i64()) else {
            continue;
        };
        if let Some(held) = totals.get(&(kind, id)) {
            r["stock_quantity"] = json!((q - held).max(0));
        }
    }
}
