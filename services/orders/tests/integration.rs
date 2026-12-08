//! Pruebas de integración del servicio `orders` contra MySQL real (local/docker-compose.yml).
//! Se omiten si no existe `KL_TEST_DATABASE_URL`, p. ej.:
//!   KL_TEST_DATABASE_URL=mysql://kl_app:kl_app_local@127.0.0.1:33306/KitchenLink cargo test -p kl-orders
//! Cada prueba usa números de mesa propios para poder correr en paralelo.

use kl_authz::Principal;
use kl_core::{BranchId, Plan, Role, TenantId, UserId};
use kl_events::{MemorySink, Publisher};
use kl_http::{HttpRequest, HttpResponse, Router};
use kl_orders::{AppState, router};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

const TENANT_A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const TENANT_B: &str = "bbbbbbbb-0000-4000-8000-000000000002";

struct Env {
    router: Router<AppState>,
    sink: MemorySink,
    db: kl_db::Db,
}

async fn env() -> Option<Env> {
    let url = std::env::var("KL_TEST_DATABASE_URL").ok()?;
    kl_obs::init("orders-test");
    let db = kl_db::Db::connect(&url)
        .await
        .expect("conexión a BD de prueba");
    let sink = MemorySink::default();
    let events = Arc::new(Publisher::new(Arc::new(sink.clone())));
    let router = router(AppState {
        db: db.clone(),
        events,
        sessions: None,
        holds: None,
    });
    Some(Env { router, sink, db })
}

fn who(tenant: &str, user: i64, role: Role) -> HashMap<String, Value> {
    Principal {
        tenant_id: tenant.parse::<TenantId>().unwrap(),
        branch_id: BranchId(1),
        user_id: UserId(user),
        role,
        session_version: 1,
        plan: Plan::Pro,
        cell: "c1".into(),
        name: "test".into(),
    }
    .to_authorizer_context()
}

async fn call(
    e: &Env,
    auth: HashMap<String, Value>,
    method: &str,
    path: &str,
    body: Value,
    headers: &[(&str, &str)],
) -> HttpResponse {
    let mut h: HashMap<String, String> =
        [("content-type".to_string(), "application/json".to_string())].into();
    for (k, v) in headers {
        h.insert(k.to_string(), v.to_string());
    }
    let (path, query) = match path.split_once('?') {
        Some((p, q)) => (
            p.to_string(),
            q.split('&')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ),
        None => (path.to_string(), HashMap::new()),
    };
    e.router
        .handle(HttpRequest {
            method: method.into(),
            path,
            query,
            headers: h,
            body: if body.is_null() {
                None
            } else {
                Some(body.to_string().into_bytes())
            },
            authorizer: auth,
            request_id: "it".into(),
            source_ip: Some("127.0.0.1".into()),
        })
        .await
}

/// Clave de idempotencia única por corrida de pruebas.
fn key(n: u32) -> String {
    use std::sync::OnceLock;
    static RUN: OnceLock<String> = OnceLock::new();
    let run = RUN.get_or_init(|| uuid::Uuid::new_v4().simple().to_string()[..12].to_string());
    format!("{run}-key-{n:04}")
}

const MGR: i64 = 1;
const W1: i64 = 2;
const W2: i64 = 3;

async fn cleanup_table(e: &Env, tenant: &str, n: i64) {
    let ctx = kl_db::TenantCtx::system(tenant.parse().unwrap(), BranchId(1), "test cleanup");
    let tid = kl_db::scoped(
        &ctx,
        "SELECT table_id FROM restaurant_tables WHERE tenant_id = :tenant AND table_number = ?",
    )
    .unwrap()
    .bind(n)
    .fetch_one_json(e.db.pool())
    .await
    .unwrap()
    .and_then(|r| r["table_id"].as_i64());
    if let Some(tid) = tid {
        let orders = kl_db::scoped(
            &ctx,
            "SELECT order_id FROM orders WHERE tenant_id = :tenant AND table_id = ?",
        )
        .unwrap()
        .bind(tid)
        .fetch_json(e.db.pool())
        .await
        .unwrap();
        for o in orders {
            kl_db::scoped(
                &ctx,
                "DELETE FROM order_details WHERE tenant_id = :tenant AND order_id = ?",
            )
            .unwrap()
            .bind(o["order_id"].as_i64())
            .execute(e.db.pool())
            .await
            .unwrap();
        }
        kl_db::scoped(
            &ctx,
            "DELETE FROM orders WHERE tenant_id = :tenant AND table_id = ?",
        )
        .unwrap()
        .bind(tid)
        .execute(e.db.pool())
        .await
        .unwrap();
        kl_db::scoped(
            &ctx,
            "DELETE FROM restaurant_tables WHERE tenant_id = :tenant AND table_id = ?",
        )
        .unwrap()
        .bind(tid)
        .execute(e.db.pool())
        .await
        .unwrap();
    }
}

async fn open_table(e: &Env, tenant: &str, user: i64, role: Role, n: i64) {
    cleanup_table(e, tenant, n).await;
    let r = call(
        e,
        who(tenant, user, role),
        "POST",
        "/v1/orders/tables",
        json!({"table_number": n, "client_count": 2}),
        &[],
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
}

async fn set_stock(e: &Env, product: i64, stock: Option<i64>) {
    let ctx = kl_db::TenantCtx::system(TENANT_A.parse().unwrap(), BranchId(1), "test stock");
    kl_db::scoped(&ctx, "UPDATE products SET stock_quantity = ?, is_available = 1 WHERE tenant_id = :tenant AND product_id = ?")
        .unwrap()
        .bind(stock)
        .bind(product)
        .execute(e.db.pool())
        .await
        .unwrap();
}

async fn stock(e: &Env, product: i64) -> Option<i64> {
    let ctx = kl_db::TenantCtx::system(TENANT_A.parse().unwrap(), BranchId(1), "test stock");
    kl_db::scoped(
        &ctx,
        "SELECT stock_quantity FROM products WHERE tenant_id = :tenant AND product_id = ?",
    )
    .unwrap()
    .bind(product)
    .fetch_one_json(e.db.pool())
    .await
    .unwrap()
    .and_then(|r| r["stock_quantity"].as_i64())
}

#[tokio::test]
async fn tenant_isolation_and_waiter_rls() {
    let Some(e) = env().await else { return };
    open_table(&e, TENANT_A, W1, Role::Waiter, 701).await;
    open_table(&e, TENANT_A, W2, Role::Waiter, 702).await;

    let mine = call(
        &e,
        who(TENANT_A, W1, Role::Waiter),
        "GET",
        "/v1/orders/tables",
        Value::Null,
        &[],
    )
    .await
    .json();
    let nums: Vec<i64> = mine["tables"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["table_number"].as_i64())
        .collect();
    assert!(
        nums.contains(&701) && !nums.contains(&702),
        "RLS mesero: {nums:?}"
    );

    let all = call(
        &e,
        who(TENANT_A, MGR, Role::Manager),
        "GET",
        "/v1/orders/tables",
        Value::Null,
        &[],
    )
    .await
    .json();
    let nums: Vec<i64> = all["tables"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["table_number"].as_i64())
        .collect();
    assert!(nums.contains(&701) && nums.contains(&702));

    // Otro tenant no ve nada del tenant A (mismo id de usuario a propósito no existe allí).
    let other = call(
        &e,
        who(TENANT_B, 101, Role::Manager),
        "GET",
        "/v1/orders/tables",
        Value::Null,
        &[],
    )
    .await
    .json();
    let nums: Vec<i64> = other["tables"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["table_number"].as_i64())
        .collect();
    assert!(
        !nums.contains(&701) && !nums.contains(&702),
        "fuga entre tenants: {nums:?}"
    );

    // El mesero 2 no puede bloquear (editar) la mesa del mesero 1.
    let r = call(
        &e,
        who(TENANT_A, W2, Role::Waiter),
        "POST",
        "/v1/orders/tables/701/lock",
        Value::Null,
        &[],
    )
    .await;
    assert_eq!(r.status, 403);
}

#[tokio::test]
async fn same_table_number_allowed_in_other_tenant_but_not_twice_in_same() {
    let Some(e) = env().await else { return };
    open_table(&e, TENANT_A, W1, Role::Waiter, 703).await;
    let dup = call(
        &e,
        who(TENANT_A, W1, Role::Waiter),
        "POST",
        "/v1/orders/tables",
        json!({"table_number": 703, "client_count": 2}),
        &[],
    )
    .await;
    assert_eq!(dup.status, 409);
    assert_eq!(dup.json()["message"], "La mesa 703 ya existe.");
    // Tenant B tiene la caja cerrada: la creación se bloquea por turno, no por duplicado.
    let b = call(
        &e,
        who(TENANT_B, 102, Role::Waiter),
        "POST",
        "/v1/orders/tables",
        json!({"table_number": 703, "client_count": 2}),
        &[],
    )
    .await;
    assert_eq!(b.status, 403);
    assert_eq!(b.json()["message"], "El turno de caja está cerrado.");
}

#[tokio::test]
async fn table_lock_semantics() {
    let Some(e) = env().await else { return };
    open_table(&e, TENANT_A, W1, Role::Waiter, 704).await;
    let w1 = || who(TENANT_A, W1, Role::Waiter);
    let mgr = || who(TENANT_A, MGR, Role::Manager);
    assert_eq!(
        call(
            &e,
            w1(),
            "POST",
            "/v1/orders/tables/704/lock",
            Value::Null,
            &[]
        )
        .await
        .status,
        200
    );
    // Re-entrar siendo el dueño del lock: permitido (renovar).
    assert_eq!(
        call(
            &e,
            w1(),
            "POST",
            "/v1/orders/tables/704/lock",
            Value::Null,
            &[]
        )
        .await
        .status,
        200
    );
    let blocked = call(
        &e,
        mgr(),
        "POST",
        "/v1/orders/tables/704/lock",
        Value::Null,
        &[],
    )
    .await;
    assert_eq!(blocked.status, 409);
    assert!(
        blocked.json()["message"]
            .as_str()
            .unwrap()
            .starts_with("Mesa bloqueada por: Mario Mesero")
    );
    let renew = call(
        &e,
        w1(),
        "POST",
        "/src/api/orders/renew_lock.php",
        json!({"table_number": 704}),
        &[],
    )
    .await;
    assert_eq!(renew.json(), json!({"success": true}));
    let renew_other = call(
        &e,
        mgr(),
        "POST",
        "/src/api/orders/renew_lock.php",
        json!({"table_number": 704}),
        &[],
    )
    .await;
    assert_eq!(renew_other.json(), json!({"success": false}));
    assert_eq!(
        call(
            &e,
            w1(),
            "POST",
            "/src/api/orders/unlock_table.php",
            json!({"table_number": 704}),
            &[]
        )
        .await
        .json(),
        json!({"success": true})
    );
    assert_eq!(
        call(
            &e,
            mgr(),
            "POST",
            "/v1/orders/tables/704/lock",
            Value::Null,
            &[]
        )
        .await
        .status,
        200
    );
}

#[tokio::test]
async fn concurrent_lock_has_single_winner() {
    let Some(e) = env().await else { return };
    open_table(&e, TENANT_A, W1, Role::Waiter, 705).await;
    let e = Arc::new(e);
    let mut handles = vec![];
    for i in 0..12 {
        let e = e.clone();
        handles.push(tokio::spawn(async move {
            let (u, role) = if i % 2 == 0 {
                (W1, Role::Waiter)
            } else {
                (MGR, Role::Manager)
            };
            let r = call(
                &e,
                who(TENANT_A, u, role),
                "POST",
                "/v1/orders/tables/705/lock",
                Value::Null,
                &[],
            )
            .await;
            (u, r.status)
        }));
    }
    let mut winners = std::collections::HashSet::new();
    for h in handles {
        let (u, st) = h.await.unwrap();
        if st == 200 {
            winners.insert(u);
        } else {
            assert!(st == 409, "estado inesperado {st}");
        }
    }
    assert_eq!(
        winners.len(),
        1,
        "dos usuarios obtuvieron el bloqueo: {winners:?}"
    );
}

#[tokio::test]
async fn send_order_stock_aggregation_atomicity_and_idempotency() {
    let Some(e) = env().await else { return };
    open_table(&e, TENANT_A, W1, Role::Waiter, 706).await;
    let w1 = || who(TENANT_A, W1, Role::Waiter);
    set_stock(&e, 136, Some(5)).await;

    // 3 + 3 de "La regia" con stock 5: el PHP lo aceptaba; aquí se rechaza y nada se escribe.
    let over = json!({"table_number": 706, "times": [
        {"service_time": 1, "items": [{"id": 136, "quantity": 3}, {"id": 115, "quantity": 1}]},
        {"service_time": 2, "items": [{"id": 136, "quantity": 3}]}]});
    let r = call(
        &e,
        w1(),
        "POST",
        "/v1/orders/send",
        over,
        &[("idempotency-key", key(1).as_str())],
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.body);
    assert_eq!(
        r.json()["message"],
        "Stock insuficiente: solo quedan 5 de La regia."
    );
    assert_eq!(stock(&e, 136).await, Some(5), "rollback del stock");
    let cur = call(
        &e,
        w1(),
        "GET",
        "/src/api/orders/get_active_order_id.php?table_number=706",
        Value::Null,
        &[],
    )
    .await
    .json();
    assert_eq!(
        cur["order_id"],
        Value::Null,
        "no debe quedar orden a medias"
    );

    // Comanda válida con clave de idempotencia; el reintento no duplica.
    let ok = json!({"table_number": 706, "times": [
        {"service_time": 1, "items": [{"id": 136, "quantity": 2, "modifier_id": 26}, {"id": 155, "quantity": 1, "comment": "sin azúcar"}]}]});
    let k2 = key(2);
    let key = [("idempotency-key", k2.as_str())];
    let a = call(&e, w1(), "POST", "/v1/orders/send", ok.clone(), &key).await;
    assert_eq!(a.status, 200, "{}", a.body);
    let b = call(&e, w1(), "POST", "/v1/orders/send", ok.clone(), &key).await;
    assert_eq!(b.body, a.body, "la repetición devuelve la misma respuesta");
    assert_eq!(stock(&e, 136).await, Some(3));

    // Misma clave con otro contenido: rechazo.
    let reused = call(
        &e,
        w1(),
        "POST",
        "/v1/orders/send",
        json!({"table_number": 706, "times": [{"service_time": 1, "items": [{"id": 115}]}]}),
        &key,
    )
    .await;
    assert_eq!(reused.json()["code"], "IDEMPOTENCY_KEY_REUSED");

    let cur = call(
        &e,
        w1(),
        "GET",
        "/src/api/orders/get_active_order_id.php?table_number=706",
        Value::Null,
        &[],
    )
    .await
    .json();
    let order_id = cur["order_id"].as_i64().expect("orden activa");
    let detail = call(
        &e,
        w1(),
        "GET",
        &format!("/v1/orders/{order_id}"),
        Value::Null,
        &[],
    )
    .await
    .json();
    let items = detail["times"][0]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "sin duplicados por idempotencia");
    // Total = 2*(116+0 picadillo) + 87 = 319
    assert_eq!(detail["total"], 319.0);
    assert!(items.iter().any(|i| i["name"] == "La regia (Picadillo)"));

    // Producto 86 → error; por el alias legado el error llega con HTTP 200 (contrato PHP).
    let legacy = call(
        &e,
        w1(),
        "POST",
        "/src/api/orders/tpv/send_order.php",
        json!({"table_number": 706, "times": [{"service_time": 1, "items": [{"id": 117}]}]}),
        &[],
    )
    .await;
    assert_eq!(legacy.status, 200);
    assert_eq!(legacy.json()["success"], false);
    assert_eq!(legacy.json()["message"], "El producto está AGOTADO (86).");

    // Eventos publicados vía outbox.
    let evs = e.sink.events.lock().unwrap().clone();
    assert!(
        evs.iter()
            .any(|ev| ev.detail_type == "order.sent" && ev.detail.contains("\"table_number\":706"))
    );
    set_stock(&e, 136, Some(5)).await;
}

#[tokio::test]
async fn waiter_cannot_send_to_other_waiters_table_and_kitchen_cannot_send() {
    let Some(e) = env().await else { return };
    open_table(&e, TENANT_A, W1, Role::Waiter, 707).await;
    let body = json!({"table_number": 707, "times": [{"service_time": 1, "items": [{"id": 115}]}]});
    let r = call(
        &e,
        who(TENANT_A, W2, Role::Waiter),
        "POST",
        "/v1/orders/send",
        body.clone(),
        &[("idempotency-key", key(3).as_str())],
    )
    .await;
    assert_eq!(r.status, 403);
    let k = call(
        &e,
        who(TENANT_A, 4, Role::Kitchen),
        "POST",
        "/v1/orders/send",
        body,
        &[("idempotency-key", key(4).as_str())],
    )
    .await;
    assert_eq!(k.status, 403);
    assert_eq!(
        k.json()["message"],
        "Acceso denegado: solo meseros y gerentes pueden enviar órdenes."
    );
}

#[tokio::test]
async fn advanced_options_require_manager_and_move_keeps_state() {
    let Some(e) = env().await else { return };
    open_table(&e, TENANT_A, W1, Role::Waiter, 708).await;
    open_table(&e, TENANT_A, W1, Role::Waiter, 709).await;
    let w1 = || who(TENANT_A, W1, Role::Waiter);
    let mgr = || who(TENANT_A, MGR, Role::Manager);

    // Sin autorización de gerente, el mesero no puede (en el PHP sí podía llamando directo).
    let r = call(
        &e,
        w1(),
        "POST",
        "/src/api/orders/advanced_options/change_guest_count.php",
        json!({"table_number": 708, "new_guest_count": 4}),
        &[],
    )
    .await;
    assert_eq!(r.status, 403);
    let r = call(
        &e,
        mgr(),
        "POST",
        "/src/api/orders/advanced_options/change_guest_count.php",
        json!({"table_number": 708, "new_guest_count": 4}),
        &[],
    )
    .await;
    assert_eq!(
        r.json()["message"],
        "El número de comensales en la Mesa 708 fue actualizado a 4."
    );

    // verify_manager: contraseña incorrecta / correcta (seed: test1234 o PIN 1234).
    let bad = call(
        &e,
        w1(),
        "POST",
        "/src/api/orders/auth/verify_manager.php",
        json!({"password": "nope"}),
        &[],
    )
    .await;
    assert_eq!(
        bad.json(),
        json!({"success": false, "message": "Contraseña no válida."})
    );
    let good = call(
        &e,
        w1(),
        "POST",
        "/src/api/orders/auth/verify_manager.php",
        json!({"password": "1234"}),
        &[],
    )
    .await;
    assert_eq!(good.json()["success"], true);

    // Mover: enviar a cocina, marcar LISTO un ítem, moverlo y comprobar que conserva estado.
    let send = call(&e, w1(), "POST", "/v1/orders/send",
        json!({"table_number": 708, "times": [{"service_time": 2, "items": [{"id": 115}, {"id": 152}]}]}),
        &[("idempotency-key", key(5).as_str())]).await;
    assert_eq!(send.status, 200, "{}", send.body);
    let data = call(
        &e,
        mgr(),
        "GET",
        "/v1/orders/move-data?source_table=708",
        Value::Null,
        &[],
    )
    .await
    .json();
    let src_order = data["source_order_id"]
        .as_i64()
        .unwrap_or_else(|| panic!("move-data: {data}"));
    let first = data["products"][0]["detail_id"].as_i64().unwrap();
    let ctx = kl_db::TenantCtx::system(TENANT_A.parse().unwrap(), BranchId(1), "test");
    kl_db::scoped(&ctx, "UPDATE order_details SET item_status = 'LISTO' WHERE tenant_id = :tenant AND detail_id = ?")
        .unwrap().bind(first).execute(e.db.pool()).await.unwrap();
    let mv = call(&e, mgr(), "POST", "/src/api/orders/advanced_options/execute_move.php",
        json!({"source_order_id": src_order, "destination_table_number": 709, "items": [{"detail_id": first}]}), &[]).await;
    assert_eq!(mv.status, 200, "{}", mv.body);
    assert_eq!(
        mv.json()["message"],
        "Se movieron 1 productos de la Mesa 708 a la Mesa 709."
    );
    let moved = kl_db::scoped(&ctx, "SELECT item_status, preparation_area, service_time FROM order_details WHERE tenant_id = :tenant AND detail_id = ?")
        .unwrap().bind(first).fetch_one_json(e.db.pool()).await.unwrap().unwrap();
    assert_eq!(moved["item_status"], "LISTO");
    assert_eq!(moved["service_time"], 2);

    // Cancelar con razón corta → 400; válida → ok y total recalculado.
    let data = call(
        &e,
        mgr(),
        "GET",
        "/v1/orders/cancel-data?source_table=708",
        Value::Null,
        &[],
    )
    .await
    .json();
    let rest = data["products"][0]["detail_id"].as_i64().unwrap();
    let short = call(
        &e,
        mgr(),
        "POST",
        "/v1/orders/cancel-items",
        json!({"order_id": src_order, "items_to_cancel": [rest], "reason": "no"}),
        &[],
    )
    .await;
    assert_eq!(short.status, 400);
    let ok = call(&e, mgr(), "POST", "/v1/orders/cancel-items", json!({"order_id": src_order, "items_to_cancel": [rest], "reason": "cliente se arrepintió"}), &[]).await;
    assert_eq!(
        ok.json()["message"],
        format!("Se canceló 1 ítems de la orden {src_order}.").replace("canceló", "cancelaron")
    );
    let total = call(
        &e,
        mgr(),
        "GET",
        &format!("/v1/orders/{src_order}"),
        Value::Null,
        &[],
    )
    .await
    .json();
    assert_eq!(total["total"], 0.0);

    // Auditoría registrada.
    let n = kl_db::scoped(&ctx, "SELECT COUNT(*) AS n FROM audit_log WHERE tenant_id = :tenant AND action IN ('order.item_moved', 'order.item_cancelled')")
        .unwrap().fetch_one_json(e.db.pool()).await.unwrap().unwrap()["n"].as_i64().unwrap();
    assert!(n >= 2);
}

#[tokio::test]
async fn menu_reads_are_tenant_scoped() {
    let Some(e) = env().await else { return };
    let a = call(
        &e,
        who(TENANT_A, W1, Role::Waiter),
        "GET",
        "/src/api/orders/tpv/get_products_by_category.php?category_id=1",
        Value::Null,
        &[],
    )
    .await
    .json();
    assert!(
        a["products"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "Mi amor bonito")
    );
    // La categoría 1 del tenant A no existe para el tenant B.
    let b = call(
        &e,
        who(TENANT_B, 102, Role::Waiter),
        "GET",
        "/src/api/orders/tpv/get_products_by_category.php?category_id=1",
        Value::Null,
        &[],
    )
    .await
    .json();
    assert_eq!(b["products"], json!([]));
    let s = call(
        &e,
        who(TENANT_B, 102, Role::Waiter),
        "GET",
        "/v1/orders/menu/search?query=taco",
        Value::Null,
        &[],
    )
    .await
    .json();
    assert_eq!(s["products"][0]["name"], "Taco de pastor");
    let s = call(
        &e,
        who(TENANT_B, 102, Role::Waiter),
        "GET",
        "/v1/orders/menu/search?query=%25",
        Value::Null,
        &[],
    )
    .await
    .json();
    assert_eq!(s["products"], json!([]), "el comodín % ya no lista todo");
    let m = call(
        &e,
        who(TENANT_A, W1, Role::Waiter),
        "GET",
        "/src/api/orders/tpv/get_product_modifiers.php?group_id=1",
        Value::Null,
        &[],
    )
    .await
    .json();
    assert_eq!(m["group_name"], "Guiso a Elegir");
}

/// Apartados 85 (holds.rs): dos meseros no pueden tomar la misma última pieza y el envío respeta
/// lo apartado por otros. Requiere también KL_TEST_DDB_ENDPOINT (DynamoDB Local).
#[tokio::test]
async fn stock_holds_are_concurrency_safe() {
    let (Some(base), Ok(ep)) = (env().await, std::env::var("KL_TEST_DDB_ENDPOINT")) else {
        return;
    };
    let conf = aws_sdk_dynamodb::Config::builder()
        .behavior_version(aws_sdk_dynamodb::config::BehaviorVersion::latest())
        .region(aws_sdk_dynamodb::config::Region::new("mx-central-1"))
        .endpoint_url(&ep)
        .credentials_provider(aws_sdk_dynamodb::config::Credentials::new(
            "local", "local", None, None, "t",
        ))
        .build();
    let ddb = kl_ddb::Ddb {
        client: aws_sdk_dynamodb::Client::from_conf(conf),
    };
    let holds = Arc::new(kl_ddb::Holds::new(ddb.clone(), "kl-local-sessions".into()));
    let e = Env {
        router: router(AppState {
            db: base.db.clone(),
            events: Arc::new(Publisher::new(Arc::new(base.sink.clone()))),
            sessions: None,
            holds: Some(holds.clone()),
        }),
        sink: base.sink.clone(),
        db: base.db.clone(),
    };
    const P: i64 = 119;
    let t: TenantId = TENANT_A.parse().unwrap();
    ddb.client
        .delete_item()
        .table_name("kl-local-sessions")
        .key(
            "pk",
            aws_sdk_dynamodb::types::AttributeValue::S(format!("HOLD#{t}#P#{P}")),
        )
        .send()
        .await
        .unwrap();
    open_table(&e, TENANT_A, W1, Role::Waiter, 720).await;
    open_table(&e, TENANT_A, W2, Role::Waiter, 721).await;
    set_stock(&e, P, Some(3)).await;
    let w1 = || who(TENANT_A, W1, Role::Waiter);
    let w2 = || who(TENANT_A, W2, Role::Waiter);
    let hold = |table: i64, q: i64| json!({"table_number": table, "items": [{"kind": "product", "id": P, "quantity": q}]});
    let granted = |r: &HttpResponse| r.json()["items"][0]["granted"].as_i64().unwrap();
    let available = |r: &HttpResponse| r.json()["items"][0]["available"].as_i64().unwrap();

    // W1 aparta 2 de 3.
    let a = call(&e, w1(), "POST", "/v1/orders/holds", hold(720, 2), &[]).await;
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!((granted(&a), available(&a)), (2, 1));
    // W2 pide 5: solo entra la que queda.
    let b = call(&e, w2(), "POST", "/v1/orders/holds", hold(721, 5), &[]).await;
    assert_eq!((granted(&b), available(&b)), (1, 0));
    // El listado muestra 0 (agotado para nuevos pedidos) sin tocar el stock real.
    let cat = kl_db::scoped(
        &kl_db::TenantCtx::system(t, BranchId(1), "test"),
        "SELECT category_id FROM products WHERE tenant_id = :tenant AND product_id = ?",
    )
    .unwrap()
    .bind(P)
    .fetch_one_json(e.db.pool())
    .await
    .unwrap()
    .unwrap()["category_id"]
        .as_i64()
        .unwrap();
    let list = call(
        &e,
        w1(),
        "GET",
        &format!("/v1/orders/menu/categories/{cat}/products"),
        Value::Null,
        &[],
    )
    .await
    .json();
    let row = list["products"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["product_id"] == P)
        .unwrap()
        .clone();
    assert_eq!(row["stock_quantity"], 0);
    assert_eq!(stock(&e, P).await, Some(3));

    // W2 intenta enviar 2 (solo tiene 1 apartada): se rechaza sin descontar nada.
    let over = json!({"table_number": 721, "times": [{"service_time": 1, "items": [{"id": P, "quantity": 2}]}]});
    let r = call(
        &e,
        w2(),
        "POST",
        "/v1/orders/send",
        over,
        &[("idempotency-key", key(900).as_str())],
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.body);
    assert_eq!(r.json()["code"], "STOCK_INSUFFICIENT");
    assert_eq!(stock(&e, P).await, Some(3));

    // Cada quien envía lo suyo: ambos pasan y los apartados se liberan.
    let s1 = json!({"table_number": 720, "times": [{"service_time": 1, "items": [{"id": P, "quantity": 2}]}]});
    let r1 = call(
        &e,
        w1(),
        "POST",
        "/v1/orders/send",
        s1,
        &[("idempotency-key", key(901).as_str())],
    )
    .await;
    assert_eq!(r1.status, 200, "{}", r1.body);
    let s2 = json!({"table_number": 721, "times": [{"service_time": 1, "items": [{"id": P, "quantity": 1}]}]});
    let r2 = call(
        &e,
        w2(),
        "POST",
        "/v1/orders/send",
        s2,
        &[("idempotency-key", key(902).as_str())],
    )
    .await;
    assert_eq!(r2.status, 200, "{}", r2.body);
    assert_eq!(stock(&e, P).await, Some(0));
    assert_eq!(
        holds
            .totals(t, &[(kl_ddb::HoldKind::Product, P)])
            .await
            .unwrap()
            .get(&(kl_ddb::HoldKind::Product, P))
            .copied()
            .unwrap_or(0),
        0
    );

    // Salir de la mesa libera lo apartado.
    set_stock(&e, P, Some(4)).await;
    let a = call(&e, w1(), "POST", "/v1/orders/holds", hold(720, 3), &[]).await;
    assert_eq!(granted(&a), 3);
    call(
        &e,
        w1(),
        "POST",
        "/v1/orders/tables/720/unlock",
        json!({"table_number": 720}),
        &[],
    )
    .await;
    let b = call(&e, w2(), "POST", "/v1/orders/holds", hold(721, 4), &[]).await;
    assert_eq!(
        granted(&b),
        4,
        "lo que W1 soltó al salir vuelve a estar disponible"
    );
    call(
        &e,
        w2(),
        "POST",
        "/v1/orders/holds",
        json!({"table_number": 721, "items": []}),
        &[],
    )
    .await;

    // 12 meseros a la vez por 5 piezas: nunca se aparta de más.
    set_stock(&e, P, Some(5)).await;
    let tasks: Vec<_> = (0..12)
        .map(|i| {
            let h = holds.clone();
            tokio::spawn(async move {
                h.set(t, kl_ddb::HoldKind::Product, P, &format!("race-{i}"), 1, 5)
                    .await
            })
        })
        .collect();
    let mut total = 0;
    for task in tasks {
        total += task.await.unwrap().unwrap_or(0);
    }
    assert_eq!(total, 5, "la suma apartada no puede pasar del stock");
    for i in 0..12 {
        holds
            .set(t, kl_ddb::HoldKind::Product, P, &format!("race-{i}"), 0, 0)
            .await
            .unwrap();
    }
    set_stock(&e, P, None).await;
    cleanup_table(&e, TENANT_A, 720).await;
    cleanup_table(&e, TENANT_A, 721).await;
}
