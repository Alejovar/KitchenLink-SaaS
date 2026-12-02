//! Avisos "platillo/bebida lista" para el mesero (`src/php/ajax_check_notifications.php`).
//! Contrato PHP: arreglo desnudo `[{"message": "..."}]` con HTML (nombres escapados) y marca los
//! ítems como notificados. En la versión con WebSocket el aviso llega por `item.status_changed`;
//! este endpoint queda para el modo de respaldo (polling) y para el alias legado.

use crate::AppState;
use crate::profile::html_escape;
use kl_core::{AppError, Result, Role};
use kl_db::{ScopedQuery, scoped};
use kl_http::{Reply, Req};
use serde_json::{Value, json};
use std::sync::Arc;

pub async fn check(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    if !matches!(p.role, Role::Waiter | Role::Manager) {
        return Err(AppError::forbidden("Acceso denegado"));
    }
    let ctx = AppState::ctx(p);
    let mut tx = s.db.begin().await?;
    let rows = scoped(
        &ctx,
        "SELECT od.detail_id, p.name AS product_name, rt.table_number, m.modifier_name, mc.preparation_area \
         FROM order_details od \
         JOIN products p ON od.product_id = p.product_id AND p.tenant_id = :tenant \
         JOIN menu_categories mc ON p.category_id = mc.category_id AND mc.tenant_id = :tenant \
         JOIN orders o ON od.order_id = o.order_id AND o.tenant_id = :tenant \
         JOIN restaurant_tables rt ON o.table_id = rt.table_id AND rt.tenant_id = :tenant \
         LEFT JOIN modifiers m ON od.modifier_id = m.modifier_id AND m.tenant_id = :tenant \
         WHERE od.tenant_id = :tenant AND o.server_id = ? AND od.item_status = 'LISTO' AND od.notified_waiter = 0 \
         FOR UPDATE",
    )?
    .bind(p.user_id.0)
    .fetch_json(&mut *tx)
    .await?;
    let messages: Vec<Value> = rows
        .iter()
        .map(|r| json!({"message": message(r)}))
        .collect();
    let ids: Vec<i64> = rows
        .iter()
        .filter_map(|r| r["detail_id"].as_i64())
        .collect();
    if !ids.is_empty() {
        let q = ScopedQuery::new_with_in_list(
            &ctx,
            "UPDATE order_details SET notified_waiter = 1 WHERE tenant_id = :tenant AND detail_id IN ({in})",
            ids.len(),
        )?;
        ids.iter()
            .fold(q, |q, i| q.bind(*i))
            .execute(&mut *tx)
            .await?;
    }
    kl_db::commit(tx).await?;
    Ok(Reply::raw(200, Value::Array(messages)))
}

pub fn message(r: &Value) -> String {
    let kind = if r["preparation_area"].as_str() == Some("BARRA") {
        "La bebida"
    } else {
        "El platillo"
    };
    let mut name = html_escape(r["product_name"].as_str().unwrap_or_default());
    if let Some(m) = r["modifier_name"].as_str().filter(|m| !m.is_empty()) {
        name = format!("{name} ({})", html_escape(m));
    }
    let table = match &r["table_number"] {
        Value::Number(n) => n.to_string(),
        other => html_escape(other.as_str().unwrap_or_default()),
    };
    format!("{kind} <strong>{name}</strong> de la <strong>Mesa {table}</strong> está lista.")
}

#[cfg(test)]
mod tests {
    use super::message;
    use serde_json::json;

    #[test]
    fn message_matches_php_and_escapes() {
        let m = message(
            &json!({"preparation_area": "BARRA", "product_name": "Café <script>", "modifier_name": "Frío", "table_number": 12}),
        );
        assert_eq!(
            m,
            "La bebida <strong>Café &lt;script&gt; (Frío)</strong> de la <strong>Mesa 12</strong> está lista."
        );
    }
}
