//! Integración de caja (requiere KL_TEST_DATABASE_URL).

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
        name: "Camila Caja".into(),
    }
    .to_authorizer_context()
}

fn key(tag: &str) -> String {
    format!(
        "cash-{}-{}-{tag}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    )
}

async fn call<S: Send + Sync + 'static>(
    r: &Router<S>,
    auth: HashMap<String, Value>,
    method: &str,
    path: &str,
    body: Value,
    idem: Option<&str>,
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
    let mut headers: HashMap<String, String> =
        [("content-type".to_string(), "application/json".to_string())].into();
    if let Some(k) = idem {
        headers.insert("idempotency-key".into(), k.into());
    }
    r.handle(HttpRequest {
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
    })
    .await
}

#[tokio::test]
async fn full_checkout_flow() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let events = Arc::new(Publisher::new(Arc::new(MemorySink::default())));
    let orders = kl_orders::router(kl_orders::AppState {
        db: db.clone(),
        events: events.clone(),
        sessions: None,
        holds: None,
    });
    let cashier = kl_cashier::router(kl_cashier::AppState {
        db: db.clone(),
        events,
    });
    let ctx = kl_db::TenantCtx::system(A.parse().unwrap(), BranchId(1), "test");
    for sql in [
        "DELETE od FROM order_details od JOIN orders o ON o.order_id = od.order_id AND o.tenant_id = :tenant JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant WHERE od.tenant_id = :tenant AND rt.table_number = 901",
        "DELETE o FROM orders o JOIN restaurant_tables rt ON rt.table_id = o.table_id AND rt.tenant_id = :tenant WHERE o.tenant_id = :tenant AND rt.table_number = 901",
        "DELETE FROM restaurant_tables WHERE tenant_id = :tenant AND table_number = 901",
    ] {
        kl_db::scoped(&ctx, sql)
            .unwrap()
            .execute(db.pool())
            .await
            .unwrap();
    }
    let w = || who(A, 2, Role::Waiter);
    let c = || who(A, 6, Role::Cashier);
    assert_eq!(
        call(
            &orders,
            w(),
            "POST",
            "/v1/orders/tables",
            json!({"table_number": 901, "client_count": 3}),
            None
        )
        .await
        .status,
        200
    );
    // 2 × México lindo (116) con "Queso en salsa" (+15) + 1 Americano (87): subtotal 349, IVA 55.84, total 404.84
    let send = call(&orders, w(), "POST", "/v1/orders/send",
        json!({"table_number": 901, "times": [{"service_time": 1, "items": [{"id": 135, "quantity": 2, "modifier_id": 27}, {"id": 155}]}]}),
        Some(&key("send"))).await;
    assert_eq!(send.status, 200, "{}", send.body);

    let accounts = call(
        &cashier,
        c(),
        "GET",
        "/src/api/cashier/get_open_accounts.php",
        Value::Null,
        None,
    )
    .await
    .json();
    let acc = accounts["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["table_number"] == 901)
        .cloned()
        .expect("cuenta abierta");
    assert_eq!(
        acc["total_amount"], "349.00",
        "incluye el precio del modificador"
    );
    let order_id = acc["order_id"].as_i64().unwrap();
    let det = call(
        &cashier,
        c(),
        "GET",
        &format!("/src/api/cashier/get_account_details.php?order_id={order_id}"),
        Value::Null,
        None,
    )
    .await
    .json();
    assert_eq!(det["data"]["grand_total"], "404.84");
    // El mesero no puede ver caja.
    assert_eq!(
        call(
            &cashier,
            w(),
            "GET",
            "/v1/cashier/accounts",
            Value::Null,
            None
        )
        .await
        .status,
        403
    );

    // Precuenta: bloquea al mesero; repetirla falla; cancelarla lo desbloquea.
    assert_eq!(
        call(
            &cashier,
            c(),
            "POST",
            "/v1/cashier/prebill",
            json!({"order_id": order_id}),
            None
        )
        .await
        .status,
        200
    );
    assert_eq!(
        call(
            &cashier,
            c(),
            "POST",
            "/v1/cashier/prebill",
            json!({"order_id": order_id}),
            None
        )
        .await
        .status,
        404
    );
    let blocked = call(
        &orders,
        w(),
        "POST",
        "/v1/orders/send",
        json!({"table_number": 901, "times": [{"service_time": 1, "items": [{"id": 155}]}]}),
        Some(&key("blocked")),
    )
    .await;
    assert_eq!(
        blocked.json()["message"],
        "ACCIÓN BLOQUEADA: La cuenta ya fue solicitada al cajero."
    );

    // Pago insuficiente → rechazo y nada cambia.
    let short = call(
        &cashier,
        c(),
        "POST",
        "/v1/cashier/pay",
        json!({"order_id": order_id, "payments": [{"method": "Efectivo", "amount": 300}]}),
        Some(&key("short")),
    )
    .await;
    assert_eq!(short.status, 400, "{}", short.body);
    // Pago correcto (efectivo + tarjeta con propina) e idempotente.
    let k = key("pay");
    let body = json!({"order_id": order_id, "tip_amount_card": "40.00", "discount_amount": 0,
                      "payments": [{"method": "Efectivo", "amount": 200}, {"method": "Tarjeta", "amount": "244.84"}]});
    let paid = call(
        &cashier,
        c(),
        "POST",
        "/v1/cashier/pay",
        body.clone(),
        Some(&k),
    )
    .await;
    assert_eq!(paid.status, 200, "{}", paid.body);
    let sale_id = paid.json()["new_sale_id"].as_i64().unwrap();
    let again = call(&cashier, c(), "POST", "/v1/cashier/pay", body, Some(&k)).await;
    assert_eq!(
        again.json()["new_sale_id"],
        sale_id,
        "reintento no cobra dos veces"
    );

    let sale = call(
        &cashier,
        c(),
        "GET",
        &format!("/src/api/cashier/get_sale_details.php?sale_id={sale_id}"),
        Value::Null,
        None,
    )
    .await
    .json();
    assert_eq!(sale["data"]["totals"]["grand_total_paid"], "444.84");
    assert_eq!(sale["data"]["totals"]["tip_card"], "40.00");
    assert_eq!(sale["data"]["items"].as_array().unwrap().len(), 2);
    // La mesa quedó libre (como en el PHP).
    let tables = call(&orders, w(), "GET", "/v1/orders/tables", Value::Null, None)
        .await
        .json();
    assert!(
        !tables["tables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["table_number"] == 901)
    );
    // Otro tenant no ve la venta.
    let other = call(
        &cashier,
        who(B, 104, Role::Cashier),
        "GET",
        &format!("/v1/cashier/sales/{sale_id}"),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(other.status, 404);
    // Búsqueda de tickets por folio.
    let found = call(
        &cashier,
        c(),
        "GET",
        &format!("/src/api/cashier/history_reports/search_tickets.php?folio={sale_id}"),
        Value::Null,
        None,
    )
    .await
    .json();
    assert_eq!(found["data"][0]["sale_id"], sale_id);
}

#[tokio::test]
async fn shift_open_close_cycle_in_other_tenant() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let cashier = kl_cashier::router(kl_cashier::AppState {
        db: db.clone(),
        events: Arc::new(Publisher::new(Arc::new(MemorySink::default()))),
    });
    let c = || who(B, 104, Role::Cashier);
    let st = call(
        &cashier,
        c(),
        "GET",
        "/src/api/cashier/history_reports/get_shift_status.php",
        Value::Null,
        None,
    )
    .await
    .json();
    if st["status"] == "OPEN" {
        // Corrida previa interrumpida: cerrar primero.
        call(
            &cashier,
            c(),
            "POST",
            "/v1/cashier/shift/close",
            json!({"manual_cash_total": 0}),
            None,
        )
        .await;
    }
    assert_eq!(
        call(
            &cashier,
            c(),
            "POST",
            "/v1/cashier/shift/open",
            json!({"starting_cash": -1}),
            None
        )
        .await
        .status,
        400
    );
    let open = call(
        &cashier,
        c(),
        "POST",
        "/src/api/cashier/history_reports/open_shift.php",
        json!({"starting_cash": 500}),
        None,
    )
    .await;
    assert_eq!(open.status, 200, "{}", open.body);
    assert_eq!(
        call(
            &cashier,
            c(),
            "POST",
            "/v1/cashier/shift/open",
            json!({"starting_cash": 100}),
            None
        )
        .await
        .json()["code"],
        "SHIFT_OPEN"
    );
    let rep = call(
        &cashier,
        c(),
        "GET",
        "/v1/cashier/shift/report",
        Value::Null,
        None,
    )
    .await
    .json();
    assert_eq!(rep["cash_report"]["expected_cash_total"], 500.0);
    let close = call(
        &cashier,
        c(),
        "POST",
        "/src/api/cashier/history_reports/close_shift.php",
        json!({"manual_cash_total": "480"}),
        None,
    )
    .await;
    assert_eq!(close.status, 200, "{}", close.body);
    assert_eq!(close.json()["cash_report"]["difference"], -20.0);
    let st = call(&cashier, c(), "GET", "/v1/cashier/shift", Value::Null, None)
        .await
        .json();
    assert_eq!(st["status"], "CLOSED");
}
