//! Integración de inventario y mermas (requiere KL_TEST_DATABASE_URL).

use kl_authz::Principal;
use kl_core::{BranchId, Plan, Role, TenantId, UserId};
use kl_events::{MemorySink, Publisher};
use kl_http::{HttpRequest, HttpResponse, Router};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const B: &str = "bbbbbbbb-0000-4000-8000-000000000002";

fn who(t: &str, user: i64, role: Role) -> HashMap<String, Value> {
    Principal {
        tenant_id: t.parse::<TenantId>().unwrap(),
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

async fn call<S: Send + Sync + 'static>(
    r: &Router<S>,
    auth: HashMap<String, Value>,
    method: &str,
    path: &str,
    body: Value,
) -> HttpResponse {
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
    let key = format!(
        "inv-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    r.handle(HttpRequest {
        method: method.into(),
        path,
        query,
        headers: [
            ("content-type".to_string(), "application/json".to_string()),
            ("idempotency-key".to_string(), key),
        ]
        .into(),
        body: if body.is_null() {
            None
        } else {
            Some(body.to_string().into_bytes())
        },
        authorizer: auth,
        request_id: "it".into(),
        source_ip: None,
    })
    .await
}

#[tokio::test]
async fn menu_admin_86_and_waste() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let events = Arc::new(Publisher::new(Arc::new(MemorySink::default())));
    let inv = kl_inventory::router(kl_inventory::AppState {
        db: db.clone(),
        events: events.clone(),
    });
    let orders = kl_orders::router(kl_orders::AppState {
        db: db.clone(),
        events,
        sessions: None,
        holds: None,
    });
    let m = || who(A, 1, Role::Manager);
    let uniq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        % 1_000_000;

    // Solo gerente (por alias legado: HTTP 200 + success:false como el PHP).
    let denied = call(
        &inv,
        who(A, 2, Role::Waiter),
        "GET",
        "/src/api/manager/menu/get_categories.php",
        Value::Null,
    )
    .await;
    assert_eq!(
        (denied.status, denied.json()["success"].clone()),
        (200, json!(false))
    );

    // Alta de categoría y producto con stock 2.
    let cat_name = format!("Pruebas {uniq}");
    assert_eq!(
        call(
            &inv,
            m(),
            "POST",
            "/src/api/manager/menu/save_category.php",
            json!({"name": cat_name, "preparation_area": "COCINA"})
        )
        .await
        .json()["success"],
        true
    );
    let cats = call(&inv, m(), "GET", "/v1/inventory/categories", Value::Null)
        .await
        .json();
    let cat_id = cats["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["category_name"] == cat_name.as_str())
        .unwrap()["category_id"]
        .as_i64()
        .unwrap();
    let prod_name = format!("Producto {uniq}");
    let r = call(
        &inv,
        m(),
        "POST",
        "/v1/inventory/products",
        json!({"category_id": cat_id, "name": prod_name, "price": "99.50", "stock_quantity": "2"}),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let prods = call(
        &inv,
        m(),
        "GET",
        &format!("/v1/inventory/categories/{cat_id}/products"),
        Value::Null,
    )
    .await
    .json();
    let pid = prods["products"][0]["product_id"].as_i64().unwrap();
    assert_eq!(prods["products"][0]["stock_quantity"], 2);

    // Otro tenant no puede editar ni ver ese producto.
    let other = call(
        &inv,
        who(B, 101, Role::Manager),
        "POST",
        "/v1/inventory/products",
        json!({"id": pid, "name": "hack", "price": 1}),
    )
    .await;
    assert_eq!(other.json()["success"], false);
    let other_list = call(
        &inv,
        who(B, 101, Role::Manager),
        "GET",
        &format!("/v1/inventory/categories/{cat_id}/products"),
        Value::Null,
    )
    .await
    .json();
    assert_eq!(other_list["products"], json!([]));

    // Cambio de precio auditado.
    call(
        &inv,
        m(),
        "POST",
        "/v1/inventory/products",
        json!({"id": pid, "name": prod_name, "price": 120, "stock_quantity": 2}),
    )
    .await;
    let ctx = kl_db::TenantCtx::system(A.parse().unwrap(), BranchId(1), "test");
    if kl_db::common::open_shift(db.pool(), &ctx)
        .await
        .unwrap()
        .is_none()
    {
        kl_db::scoped(&ctx, "INSERT INTO cash_shifts (tenant_id, branch_id, user_id_opened, starting_cash, status) VALUES (:tenant, :branch, 6, 0, 'OPEN')")
            .unwrap().execute(db.pool()).await.unwrap();
    }
    let audited = kl_db::scoped(&ctx, "SELECT COUNT(*) AS n FROM audit_log WHERE tenant_id = :tenant AND action = 'menu.price_changed' AND entity_id = ?")
        .unwrap().bind(pid.to_string()).fetch_one_json(db.pool()).await.unwrap().unwrap();
    assert_eq!(audited["n"], 1);

    // 86 manual: el mesero ya no puede pedirlo.
    assert_eq!(
        call(
            &inv,
            m(),
            "POST",
            "/src/api/manager/menu/toggle_product_status.php",
            json!({"id": pid, "status": 0})
        )
        .await
        .json()["success"],
        true
    );
    let table = 600 + (uniq % 90) as i64;
    let _ = kl_db::scoped(
        &ctx,
        "DELETE FROM restaurant_tables WHERE tenant_id = :tenant AND table_number = ?",
    )
    .unwrap()
    .bind(table)
    .execute(db.pool())
    .await;
    assert_eq!(
        call(
            &orders,
            who(A, 2, Role::Waiter),
            "POST",
            "/v1/orders/tables",
            json!({"table_number": table, "client_count": 2})
        )
        .await
        .status,
        200
    );
    let r = call(
        &orders,
        who(A, 2, Role::Waiter),
        "POST",
        "/v1/orders/send",
        json!({"table_number": table, "times": [{"service_time": 1, "items": [{"id": pid}]}]}),
    )
    .await;
    assert_eq!(r.json()["code"], "PRODUCT_86");
    call(
        &inv,
        m(),
        "POST",
        "/v1/inventory/products/status",
        json!({"id": pid, "status": 1}),
    )
    .await;
    let r = call(&orders, who(A, 2, Role::Waiter), "POST", "/v1/orders/send", json!({"table_number": table, "times": [{"service_time": 1, "items": [{"id": pid, "quantity": 2}]}]})).await;
    assert_eq!(r.status, 200, "{}", r.body);
    // Stock 2 consumido → el producto queda agotado automáticamente.
    let after = call(
        &inv,
        m(),
        "GET",
        &format!("/v1/inventory/categories/{cat_id}/products"),
        Value::Null,
    )
    .await
    .json();
    assert_eq!(
        (
            after["products"][0]["stock_quantity"].clone(),
            after["products"][0]["is_available"].clone()
        ),
        (json!(0), json!(0))
    );

    // Merma sobre la cuenta abierta: quita el cargo y aparece en el reporte.
    let open = call(
        &inv,
        m(),
        "POST",
        "/src/api/manager/waste/waste_api.php",
        json!({"action": "get_open_orders"}),
    )
    .await
    .json();
    let order = open["orders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["table_number"] == table)
        .unwrap()["order_id"]
        .as_i64()
        .unwrap();
    let items = call(
        &inv,
        m(),
        "POST",
        "/src/api/manager/waste/waste_api.php",
        json!({"action": "get_order_items", "order_id": order}),
    )
    .await
    .json();
    let did = items["items"][0]["detail_id"].as_i64().unwrap();
    let bad = call(&inv, m(), "POST", "/src/api/manager/waste/waste_api.php", json!({"action": "register_waste", "order_id": order, "detail_ids": [did], "waste_reason": "robado"})).await;
    assert_eq!(bad.json()["message"], "Motivo no válido.");
    let ok = call(&inv, m(), "POST", "/src/api/manager/waste/waste_api.php", json!({"action": "register_waste", "order_id": order, "detail_ids": [did], "waste_reason": "kitchen_error", "notes": "se quemó"})).await;
    assert_eq!(ok.json()["affected"], 1, "{}", ok.body);
    let today = kl_orders::current::format_utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64,
    )[..10]
        .to_string();
    let rep = call(
        &inv,
        m(),
        "POST",
        "/src/api/manager/waste/waste_api.php",
        json!({"action": "get_waste_report", "start_date": today, "end_date": today}),
    )
    .await
    .json();
    assert!(
        rep["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["product_name"] == prod_name.as_str() && x["unit_price"] == "120.00"),
        "{rep}"
    );
    let unknown = call(
        &inv,
        m(),
        "POST",
        "/src/api/manager/waste/waste_api.php",
        json!({"action": "borrar_todo"}),
    )
    .await;
    assert_eq!(
        unknown.json()["message"],
        "Acción 'borrar_todo' no reconocida."
    );
}
