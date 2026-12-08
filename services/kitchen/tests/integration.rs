//! Integración cocina/barra (requiere KL_TEST_DATABASE_URL, ver services/orders/tests).
//! Usa el servicio `orders` para crear la comanda y luego la opera desde las estaciones.

use kl_authz::Principal;
use kl_core::{BranchId, Plan, Role, TenantId, UserId};
use kl_events::{MemorySink, Publisher};
use kl_http::{HttpRequest, HttpResponse};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";

fn who(user: i64, role: Role) -> HashMap<String, Value> {
    Principal {
        tenant_id: A.parse::<TenantId>().unwrap(),
        branch_id: BranchId(1),
        user_id: UserId(user),
        role,
        session_version: 1,
        plan: Plan::Pro,
        cell: "c1".into(),
        name: "t".into(),
    }
    .to_authorizer_context()
}

fn req(
    auth: HashMap<String, Value>,
    method: &str,
    path: &str,
    body: Value,
    idem: Option<&str>,
) -> HttpRequest {
    let (path, query) = match path.split_once('?') {
        Some((p, q)) => (
            p.to_string(),
            q.split('&')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        ),
        None => (path.to_string(), HashMap::new()),
    };
    let mut headers: HashMap<String, String> =
        [("content-type".to_string(), "application/json".to_string())].into();
    if let Some(k) = idem {
        headers.insert("idempotency-key".into(), k.into());
    }
    HttpRequest {
        method: method.into(),
        path,
        query,
        headers,
        body: if body.is_null() {
            None
        } else {
            Some(body.to_string().into_bytes())
        },
        authorizer: auth,
        request_id: "it".into(),
        source_ip: None,
    }
}

#[tokio::test]
async fn station_flow_area_rls_transitions_and_history() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let sink = MemorySink::default();
    let events = Arc::new(Publisher::new(Arc::new(sink.clone())));
    let orders = kl_orders::router(kl_orders::AppState {
        db: db.clone(),
        events: events.clone(),
        sessions: None,
        holds: None,
    });
    let kitchen = kl_kitchen::router(kl_kitchen::AppState {
        db: db.clone(),
        events,
    });
    let ctx = kl_db::TenantCtx::system(A.parse().unwrap(), BranchId(1), "test");

    // Limpieza y mesa 801 del mesero 2.
    for sql in [
        "DELETE od FROM order_details od JOIN orders o ON o.order_id = od.order_id AND o.tenant_id = :tenant JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant WHERE od.tenant_id = :tenant AND rt.table_number = 801",
    ] {
        let _ = kl_db::scoped(&ctx, sql).unwrap().execute(db.pool()).await;
    }
    let _ = kl_db::scoped(&ctx, "DELETE o FROM orders o JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant WHERE o.tenant_id = :tenant AND rt.table_number = 801").unwrap().execute(db.pool()).await;
    let _ = kl_db::scoped(
        &ctx,
        "DELETE FROM restaurant_tables WHERE tenant_id = :tenant AND table_number = 801",
    )
    .unwrap()
    .execute(db.pool())
    .await;
    let r = orders
        .handle(req(
            who(2, Role::Waiter),
            "POST",
            "/v1/orders/tables",
            json!({"table_number": 801, "client_count": 2}),
            None,
        ))
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let k = uuid_like();
    let r = orders.handle(req(who(2, Role::Waiter), "POST", "/v1/orders/send",
        json!({"table_number": 801, "times": [{"service_time": 1, "items": [{"id": 116, "comment": "bien dorado"}, {"id": 168}]}]}), Some(&k))).await;
    assert_eq!(r.status, 200, "{}", r.body);

    // Cocina ve solo lo suyo (Nativos), barra solo lo suyo (Iced Latte).
    let kq: HttpResponse = kitchen
        .handle(req(
            who(4, Role::Kitchen),
            "GET",
            "/src/api/kitchen/get_kitchen_orders.php",
            Value::Null,
            None,
        ))
        .await;
    let ki: Vec<Value> = kq.json()["production_items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["table_number"] == 801)
        .cloned()
        .collect();
    assert_eq!(ki.len(), 1);
    assert_eq!(ki[0]["product_name"], "Nativos");
    assert_eq!(ki[0]["server_name"], "Mario Mesero");
    let bq = kitchen
        .handle(req(
            who(5, Role::Bar),
            "GET",
            "/src/api/bar/get_bar_orders.php",
            Value::Null,
            None,
        ))
        .await;
    let bi: Vec<Value> = bq.json()["production_items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["table_number"] == 801)
        .cloned()
        .collect();
    assert_eq!(bi.len(), 1);
    assert_eq!(bi[0]["product_name"], "Iced Latte");
    // Un mesero no accede a la estación.
    assert_eq!(
        kitchen
            .handle(req(
                who(2, Role::Waiter),
                "GET",
                "/v1/kitchen/orders",
                Value::Null,
                None
            ))
            .await
            .status,
        403
    );

    let kitchen_item = ki[0]["detail_id"].as_i64().unwrap();
    let bar_item = bi[0]["detail_id"].as_i64().unwrap();
    // Barra no puede operar un ítem de cocina.
    let r = kitchen
        .handle(req(
            who(5, Role::Bar),
            "POST",
            "/src/api/bar/update_item_status.php",
            json!({"detail_id": kitchen_item, "new_status": "LISTO"}),
            None,
        ))
        .await;
    assert_eq!(r.status, 403);
    // Flujo normal: EN_PREPARACION → LISTO (con historial); no se puede regresar.
    let r = kitchen
        .handle(req(
            who(4, Role::Kitchen),
            "POST",
            "/src/api/kitchen/update_item_status.php",
            json!({"detail_id": kitchen_item, "new_status": "EN_PREPARACION"}),
            None,
        ))
        .await;
    assert_eq!(r.json()["message"], "Estado actualizado con éxito.");
    let r = kitchen
        .handle(req(
            who(4, Role::Kitchen),
            "POST",
            &format!("/v1/kitchen/items/{kitchen_item}/status"),
            json!({"new_status": "LISTO"}),
            None,
        ))
        .await;
    assert_eq!(
        r.json()["message"],
        "Ítem finalizado y guardado en historial."
    );
    let r = kitchen
        .handle(req(
            who(4, Role::Kitchen),
            "POST",
            &format!("/v1/kitchen/items/{kitchen_item}/status"),
            json!({"new_status": "EN_PREPARACION"}),
            None,
        ))
        .await;
    assert_eq!(r.status, 409);
    let r = kitchen
        .handle(req(
            who(5, Role::Bar),
            "POST",
            "/src/api/bar/update_item_status.php",
            json!({"detail_id": bar_item, "new_status": "TERMINADO"}),
            None,
        ))
        .await;
    assert_eq!(r.status, 400);

    // Historial de cocina del día contiene el ítem con su nota.
    let today = chrono_today();
    let h = kitchen
        .handle(req(
            who(4, Role::Kitchen),
            "GET",
            &format!("/src/api/kitchen/get_kitchen_history.php?date={today}"),
            Value::Null,
            None,
        ))
        .await;
    assert!(
        h.json()["production_items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["detail_id"] == kitchen_item && i["special_notes"] == "bien dorado"),
        "historial: {}",
        h.body
    );
    // El mesero recibe el evento de LISTO.
    assert!(
        sink.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.detail_type == "item.status_changed"
                && e.detail.contains("\"LISTO\"")
                && e.detail.contains("\"server_id\":2"))
    );
}

fn uuid_like() -> String {
    format!(
        "{:x}-kitchen-it-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn chrono_today() -> String {
    // UTC (las columnas TIMESTAMP se comparan en la zona de la sesión, UTC en pruebas).
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    kl_orders::current::format_utc(secs)[..10].to_string()
}
