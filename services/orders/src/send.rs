//! Envío de comanda (`send_order.php`), el núcleo transaccional.
//!
//! Diferencias con el PHP (todas por corrección; contrato JSON igual):
//! 1. Atómico de verdad: InnoDB + una sola transacción (el PHP escribía en tablas MyISAM).
//! 2. Stock 85/86: se suma la cantidad pedida por producto/modificador en TODA la comanda y se
//!    descuenta con `UPDATE ... WHERE stock_quantity >= ?` (sin pérdida de actualizaciones). El PHP
//!    validaba cada línea contra el mismo stock inicial y sobreescribía el valor.
//! 3. RLS: el mesero solo envía a sus mesas; respeta el bloqueo de otro usuario.
//! 4. Idempotencia: `Idempotency-Key` evita comandas duplicadas por reintentos o doble clic.
//! 5. Publica `order.sent` para cocina/barra (tiempo real).

use crate::AppState;
use kl_authz::Permission;
use kl_core::{AppError, EventType, Result};
use kl_db::common::require_open_shift;
use kl_db::idempotency::{self, IdemStart};
use kl_db::scoped;
use kl_http::{Reply, Req};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Ítem de la comanda tal como lo envía tpv.js.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct InItem {
    #[serde(default, deserialize_with = "de_i64_lenient")]
    pub id: i64,
    #[serde(default = "one", deserialize_with = "de_i64_lenient")]
    pub quantity: i64,
    #[serde(default, deserialize_with = "de_opt_i64_lenient")]
    pub modifier_id: Option<i64>,
    #[serde(default)]
    pub comment: Option<String>,
    /// Si viene, el ítem ya se había enviado y se ignora.
    #[serde(default, rename = "sentTimestamp")]
    pub sent_timestamp: Option<Value>,
}

fn one() -> i64 {
    1
}

fn de_i64_lenient<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<i64, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Value::String(s) => s.trim().parse().unwrap_or(0),
        _ => 0,
    })
}

fn de_opt_i64_lenient<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<i64>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(match v {
        Value::Number(n) => n.as_i64().filter(|x| *x > 0),
        Value::String(s) => s.trim().parse().ok().filter(|x: &i64| *x > 0),
        _ => None,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct InTime {
    #[serde(default, deserialize_with = "de_i64_lenient")]
    pub service_time: i64,
    #[serde(default)]
    pub items: Vec<InItem>,
}

/// Línea validada a insertar.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub product_id: i64,
    pub quantity: i64,
    pub modifier_id: Option<i64>,
    pub notes: String,
    pub service_time: i64,
}

pub const MAX_LINES: usize = 200;
pub const MAX_QTY: i64 = 99;
pub const MAX_NOTE_CHARS: usize = 255;

/// Valida y aplana la comanda (lógica pura).
pub fn plan_lines(times: &[InTime]) -> Result<Vec<Line>> {
    let mut lines = Vec::new();
    for t in times {
        if t.service_time <= 0 || t.items.is_empty() {
            continue;
        }
        for it in &t.items {
            if it
                .sent_timestamp
                .as_ref()
                .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
            {
                continue;
            }
            if it.id <= 0 {
                return Err(AppError::bad_request("Producto inválido."));
            }
            if it.quantity <= 0 || it.quantity > MAX_QTY {
                return Err(AppError::bad_request("Cantidad inválida."));
            }
            let notes = it.comment.clone().unwrap_or_default().trim().to_string();
            if notes.chars().count() > MAX_NOTE_CHARS {
                return Err(AppError::bad_request("El comentario es demasiado largo."));
            }
            lines.push(Line {
                product_id: it.id,
                quantity: it.quantity,
                modifier_id: it.modifier_id,
                notes,
                service_time: t.service_time,
            });
        }
    }
    if lines.len() > MAX_LINES {
        return Err(AppError::bad_request(
            "Demasiados productos en una sola comanda.",
        ));
    }
    Ok(lines)
}

/// Cantidad total por producto y por modificador (para descontar stock una vez).
pub fn stock_demand(lines: &[Line]) -> (BTreeMap<i64, i64>, BTreeMap<i64, i64>) {
    let mut prods = BTreeMap::new();
    let mut mods = BTreeMap::new();
    for l in lines {
        *prods.entry(l.product_id).or_insert(0) += l.quantity;
        if let Some(m) = l.modifier_id {
            *mods.entry(m).or_insert(0) += l.quantity;
        }
    }
    (prods, mods)
}

pub async fn send_order(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::OrderSend)?;
    let ctx = AppState::ctx(p);

    let table_number = r.int("table_number").unwrap_or(0);
    let times: Vec<InTime> = match r.field("times") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| {
            AppError::bad_request("Datos incompletos.").with_internal(e.to_string())
        })?,
        None => vec![],
    };
    if table_number <= 0 || times.is_empty() {
        return Err(AppError::bad_request("Datos incompletos."));
    }
    let lines = plan_lines(&times)?;

    // Idempotencia: obligatoria en /v1; opcional en el alias legado (el JS antiguo no la envía).
    let idem_key = match r.idempotency_key() {
        Some(k) => Some(k.to_string()),
        None if r.via_legacy_alias => None,
        None => return Err(AppError::bad_request("Falta el header Idempotency-Key.")),
    };

    let mut tx = s.db.begin().await?;
    if let Some(k) = &idem_key {
        let hash = idempotency::request_hash(
            "send_order",
            &json!({"table": table_number, "times": r.field("times")}),
        );
        if let IdemStart::Replay(resp) =
            idempotency::begin(&mut tx, &ctx, k, "send_order", &hash).await?
        {
            drop(tx); // rollback
            return Ok(Reply::raw(resp.status, resp.body));
        }
    }

    require_open_shift(
        &mut *tx,
        &ctx,
        "ACCIÓN BLOQUEADA: El turno de caja está cerrado.",
    )
    .await?;

    // Mesa activa con row lock (InnoDB).
    let table = scoped(
        &ctx,
        "SELECT table_id, assigned_server_id, pre_bill_status, locked_by, \
                (locked_at IS NOT NULL AND locked_at >= NOW() - INTERVAL 60 SECOND) AS lease_active \
         FROM restaurant_tables WHERE tenant_id = :tenant AND branch_id = :branch AND table_number = ? FOR UPDATE",
    )?
    .bind(table_number)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| {
        AppError::gone("TABLE_CLOSED", "MESA CERRADA: El cajero ya cerró esta cuenta. Por favor, actualiza la lista de mesas.")
    })?;
    let table_id = table["table_id"].as_i64().unwrap_or(0);
    let server_id = table["assigned_server_id"].as_i64().unwrap_or(0);
    p.require_table_access(server_id)?;
    if table["pre_bill_status"].as_str() == Some("REQUESTED") {
        return Err(AppError::blocked(
            "PREBILL_REQUESTED",
            "ACCIÓN BLOQUEADA: La cuenta ya fue solicitada al cajero.",
        ));
    }
    let locked_by = table["locked_by"].as_i64();
    if table["lease_active"].as_i64() == Some(1)
        && locked_by.is_some()
        && locked_by != Some(p.user_id.0)
    {
        return Err(AppError::conflict(
            "TABLE_LOCKED",
            "La mesa está siendo editada por otro usuario.",
        ));
    }

    // Orden activa o nueva.
    let order_id = match scoped(
        &ctx,
        "SELECT order_id FROM orders WHERE tenant_id = :tenant AND table_id = ? \
         AND status NOT IN ('PAID', 'CLOSED') LIMIT 1 FOR UPDATE",
    )?
    .bind(table_id)
    .fetch_one_json(&mut *tx)
    .await?
    {
        Some(o) => o["order_id"].as_i64().unwrap_or(0),
        None => scoped(
            &ctx,
            "INSERT INTO orders (tenant_id, branch_id, table_id, server_id, status, order_time) \
                 VALUES (:tenant, :branch, ?, ?, 'PENDING', NOW())",
        )?
        .bind(table_id)
        .bind(server_id)
        .execute(&mut *tx)
        .await?
        .1 as i64,
    };
    if order_id <= 0 {
        return Err(AppError::internal("No se pudo crear o recuperar la orden."));
    }

    // Validación de productos/modificadores y descuento de stock (85/86).
    // Lo apartado por OTROS meseros (holds.rs) no se puede tomar; lo propio sí.
    let (prod_demand, mod_demand) = stock_demand(&lines);
    let who = crate::holds::holder(p, table_number);
    let others = |kind: kl_ddb::HoldKind, id: i64| {
        let h = s.holds.clone();
        let who = who.clone();
        let t = p.tenant_id;
        async move {
            match h {
                Some(h) => h.held_by_others(t, kind, id, &who).await,
                None => Ok(0),
            }
        }
    };
    let mut areas: Vec<&'static str> = vec![];
    let mut area_by_product = BTreeMap::new();
    let mut stock_events = vec![];
    for (&pid, &qty) in &prod_demand {
        let prod = scoped(
            &ctx,
            "SELECT p.is_available, p.stock_quantity, p.name, mc.preparation_area \
             FROM products p JOIN menu_categories mc ON mc.category_id = p.category_id AND mc.tenant_id = :tenant \
             WHERE p.tenant_id = :tenant AND p.product_id = ? FOR UPDATE",
        )?
        .bind(pid)
        .fetch_one_json(&mut *tx)
        .await?
        .ok_or_else(|| AppError::bad_request(format!("Producto ID {pid} no encontrado.")))?;
        let stock = prod["stock_quantity"].as_i64();
        if prod["is_available"].as_i64() == Some(0) || stock.is_some_and(|q| q <= 0) {
            return Err(AppError::conflict(
                "PRODUCT_86",
                "El producto está AGOTADO (86).",
            ));
        }
        if let Some(q) = stock {
            let held = others(kl_ddb::HoldKind::Product, pid).await?;
            let free = q - held;
            if free < qty {
                let name = prod["name"].as_str().unwrap_or("este producto");
                return Err(AppError::conflict(
                    "STOCK_INSUFFICIENT",
                    if held > 0 {
                        format!(
                            "Stock insuficiente: solo quedan {} de {name}; otro mesero tiene apartados {held}.",
                            free.max(0)
                        )
                    } else {
                        format!("Stock insuficiente: solo quedan {} de {name}.", free.max(0))
                    },
                ));
            }
        }
        if stock.is_some() {
            let (n, _) = scoped(
                &ctx,
                "UPDATE products SET stock_quantity = stock_quantity - ?, \
                        is_available = IF(stock_quantity = 0, 0, 1) \
                 WHERE tenant_id = :tenant AND product_id = ? AND stock_quantity >= ?",
            )?
            .bind(qty)
            .bind(pid)
            .bind(qty)
            .execute(&mut *tx)
            .await?;
            if n == 0 {
                return Err(AppError::conflict(
                    "STOCK_INSUFFICIENT",
                    "Stock insuficiente.",
                ));
            }
            stock_events.push(json!({"product_id": pid, "remaining": stock.unwrap_or(0) - qty}));
        }
        let area = if prod["preparation_area"].as_str() == Some("BARRA") {
            "BARRA"
        } else {
            "COCINA"
        };
        if !areas.contains(&area) {
            areas.push(area);
        }
        area_by_product.insert(pid, area);
    }
    for (&mid, &qty) in &mod_demand {
        let m = scoped(
            &ctx,
            "SELECT is_active, stock_quantity FROM modifiers WHERE tenant_id = :tenant AND modifier_id = ? FOR UPDATE",
        )?
        .bind(mid)
        .fetch_one_json(&mut *tx)
        .await?
        .ok_or_else(|| AppError::bad_request(format!("Modificador ID {mid} no encontrado.")))?;
        let stock = m["stock_quantity"].as_i64();
        if m["is_active"].as_i64() == Some(0) || stock.is_some_and(|q| q <= 0) {
            return Err(AppError::conflict("MODIFIER_86", "Modificador agotado."));
        }
        if let Some(q) = stock
            && q - others(kl_ddb::HoldKind::Modifier, mid).await? < qty
        {
            return Err(AppError::conflict(
                "STOCK_INSUFFICIENT",
                "Ese modificador ya no alcanza: otro mesero lo tiene apartado.",
            ));
        }
        if stock.is_some() {
            let (n, _) = scoped(
                &ctx,
                "UPDATE modifiers SET stock_quantity = stock_quantity - ?, is_active = IF(stock_quantity = 0, 0, 1) \
                 WHERE tenant_id = :tenant AND modifier_id = ? AND stock_quantity >= ?",
            )?
            .bind(qty)
            .bind(mid)
            .bind(qty)
            .execute(&mut *tx)
            .await?;
            if n == 0 {
                return Err(AppError::conflict(
                    "STOCK_INSUFFICIENT",
                    "Stock insuficiente del modificador.",
                ));
            }
        }
    }

    // Inserción de líneas. price_at_order se toma SIEMPRE de la BD (nunca del cliente).
    for l in &lines {
        scoped(
            &ctx,
            "INSERT INTO order_details (tenant_id, branch_id, order_id, product_id, quantity, price_at_order, \
                special_notes, modifier_id, preparation_area, batch_timestamp, service_time) \
             SELECT :tenant, :branch, ?, p.product_id, ?, p.price, ?, ?, ?, UTC_TIMESTAMP(), ? \
             FROM products p WHERE p.tenant_id = :tenant AND p.product_id = ?",
        )?
        .bind(order_id)
        .bind(l.quantity)
        .bind(l.notes.as_str())
        .bind(l.modifier_id)
        .bind(*area_by_product.get(&l.product_id).unwrap_or(&"COCINA"))
        .bind(l.service_time)
        .bind(l.product_id)
        .execute(&mut *tx)
        .await?;
    }

    // Total de la orden (misma fórmula que el PHP).
    scoped(
        &ctx,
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

    let mut events = vec![];
    if !lines.is_empty() {
        events.push(
            kl_events::stage(
                &mut tx,
                &ctx,
                EventType::OrderSent,
                Some(p.user_id),
                json!({"order_id": order_id, "table_number": table_number, "server_id": server_id,
                       "areas": areas, "items": lines.len()}),
            )
            .await?,
        );
    }
    for se in stock_events {
        events.push(
            kl_events::stage(
                &mut tx,
                &ctx,
                EventType::MenuStockChanged,
                Some(p.user_id),
                se,
            )
            .await?,
        );
    }

    let body = json!({"success": true, "message": "Comanda enviada con éxito."});
    if let Some(k) = &idem_key {
        idempotency::finish(&mut tx, &ctx, k, 200, &body).await?;
    }
    kl_db::commit(tx).await?;
    s.flush(&ctx, &events).await;
    // Lo enviado ya se descontó del stock real: se liberan los apartados de esta comanda.
    crate::holds::release(&s, &ctx, p, table_number).await;
    kl_obs::metric(
        "orders",
        Some(&ctx.tenant_id().to_string()),
        "OrdersSent",
        1.0,
        kl_obs::Unit::Count,
    );
    Ok(Reply::raw(200, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(v: Value) -> Vec<InTime> {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn skips_already_sent_and_empty_times() {
        let t = times(json!([
            {"service_time": 1, "items": [
                {"id": 115, "quantity": 2, "comment": " sin cebolla "},
                {"id": 116, "quantity": 1, "sentTimestamp": "2026-01-01 10:00:00"}
            ]},
            {"service_time": 0, "items": [{"id": 1}]},
            {"service_time": 2, "items": []}
        ]));
        let lines = plan_lines(&t).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].notes, "sin cebolla");
        assert_eq!(lines[0].service_time, 1);
    }

    #[test]
    fn lenient_numbers_like_php() {
        let t = times(
            json!([{"service_time": "2", "items": [{"id": "135", "quantity": "3", "modifier_id": "26"}]}]),
        );
        let l = plan_lines(&t).unwrap();
        assert_eq!(
            l[0],
            Line {
                product_id: 135,
                quantity: 3,
                modifier_id: Some(26),
                notes: String::new(),
                service_time: 2
            }
        );
    }

    #[test]
    fn modifier_zero_or_empty_is_none() {
        let t = times(
            json!([{"service_time": 1, "items": [{"id": 1, "modifier_id": 0}, {"id": 2, "modifier_id": ""}]}]),
        );
        let l = plan_lines(&t).unwrap();
        assert!(l.iter().all(|x| x.modifier_id.is_none()));
    }

    #[test]
    fn rejects_bad_quantities_and_products() {
        assert!(
            plan_lines(&times(
                json!([{"service_time": 1, "items": [{"id": 1, "quantity": 0}]}])
            ))
            .is_err()
        );
        assert!(
            plan_lines(&times(
                json!([{"service_time": 1, "items": [{"id": 1, "quantity": 1000}]}])
            ))
            .is_err()
        );
        assert!(plan_lines(&times(json!([{"service_time": 1, "items": [{"id": -4}]}]))).is_err());
        let long = "x".repeat(300);
        assert!(
            plan_lines(&times(
                json!([{"service_time": 1, "items": [{"id": 1, "comment": long}]}])
            ))
            .is_err()
        );
    }

    #[test]
    fn demand_aggregates_across_lines() {
        // El bug del PHP: dos líneas de 3 con stock 5 pasaban. Aquí se suman (6) antes de descontar.
        let t = times(json!([
            {"service_time": 1, "items": [{"id": 136, "quantity": 3, "modifier_id": 24}]},
            {"service_time": 2, "items": [{"id": 136, "quantity": 3, "modifier_id": 24}, {"id": 115}]}
        ]));
        let (p, m) = stock_demand(&plan_lines(&t).unwrap());
        assert_eq!(p.get(&136), Some(&6));
        assert_eq!(p.get(&115), Some(&1));
        assert_eq!(m.get(&24), Some(&6));
    }
}
