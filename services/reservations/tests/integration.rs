//! Integración de reservaciones y lista de espera (requiere KL_TEST_DATABASE_URL).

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

async fn call(
    r: &Router<kl_reservations::AppState>,
    auth: HashMap<String, Value>,
    method: &str,
    path: &str,
    body: Option<(&str, String)>,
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
    let (ct, b) = body
        .map(|(c, b)| (c.to_string(), Some(b.into_bytes())))
        .unwrap_or(("application/json".into(), None));
    r.handle(HttpRequest {
        method: method.into(),
        path,
        query,
        headers: [("content-type".to_string(), ct)].into(),
        body: b,
        authorizer: auth,
        request_id: "it".into(),
        source_ip: None,
    })
    .await
}

fn form(s: &str) -> Option<(&'static str, String)> {
    Some(("application/x-www-form-urlencoded", s.to_string()))
}
fn js(v: Value) -> Option<(&'static str, String)> {
    Some(("application/json", v.to_string()))
}

#[tokio::test]
async fn reservations_and_waitlist_flow() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let r = kl_reservations::router(kl_reservations::AppState {
        db: db.clone(),
        events: Arc::new(Publisher::new(Arc::new(MemorySink::default()))),
    });
    let h = || who(A, 8, Role::Hostess);
    // Fecha futura con hora única por corrida para no chocar con corridas previas.
    let n = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        / 60)
        % 600;
    let date = format!("2030-{:02}-{:02}", 1 + (n % 12), 1 + (n % 28));
    let time = format!("{:02}:{:02}", 9 + (n % 12), n % 60);

    // Un mesero no gestiona reservaciones.
    assert_eq!(
        call(&r, who(A, 2, Role::Waiter), "GET", "/v1/reservations", None)
            .await
            .status,
        403
    );
    let body = format!(
        "table_ids%5B%5D=1&table_ids%5B%5D=2&customer_name=Mar%C3%ADa+Pe%C3%B1a&reservation_date={date}&reservation_time={time}&number_of_people=4&customer_phone=6641234567"
    );
    let ok = call(&r, h(), "POST", "/src/api/add_reservation.php", form(&body)).await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    let rid = ok.json()["id"].as_i64().unwrap();
    // Mismas mesas, mismo horario → conflicto.
    let dup = call(&r, h(), "POST", "/src/api/add_reservation.php", form(&body)).await;
    assert_eq!(dup.json()["code"], "TABLE_RESERVED");
    // Mesa de otro tenant → rechazo.
    let foreign = call(
        &r,
        h(),
        "POST",
        "/v1/reservations",
        form(&body.replace("table_ids%5B%5D=2", "table_ids%5B%5D=101")),
    )
    .await;
    assert_eq!(foreign.json()["message"], "Alguna mesa no existe.");
    // Fuera de horario y fecha pasada.
    let late = call(
        &r,
        h(),
        "POST",
        "/v1/reservations",
        form(&body.replace(&time, "23:30")),
    )
    .await;
    assert_eq!(
        late.json()["message"],
        "Las reservaciones son solo de 8:00 AM a 10:00 PM."
    );
    let past = call(
        &r,
        h(),
        "POST",
        "/v1/reservations",
        form(&body.replace(&date, "2020-01-01")),
    )
    .await;
    assert_eq!(
        past.json()["message"],
        "No se puede reservar en una fecha y hora pasadas."
    );

    let list = call(
        &r,
        h(),
        "GET",
        &format!("/src/api/get_reservations.php?date={date}"),
        None,
    )
    .await
    .json();
    let mine = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == rid)
        .expect("aparece en la agenda");
    assert_eq!(mine["table_names"], "Mesa 10, Mesa 11");
    assert_eq!(mine["customer_name"], "María Peña");
    // Otro tenant no la ve.
    let other = call(
        &r,
        who(B, 101, Role::Manager),
        "GET",
        &format!("/v1/reservations?date={date}"),
        None,
    )
    .await
    .json();
    assert!(!other.as_array().unwrap().iter().any(|x| x["id"] == rid));
    // Completar: archiva y ocupa las mesas.
    assert_eq!(
        call(
            &r,
            h(),
            "POST",
            "/src/api/archive_reservation.php",
            js(json!({"reservation_id": rid, "status": "completada"}))
        )
        .await
        .json()["success"],
        true
    );
    let st = call(&r, h(), "GET", "/src/api/get_table_status.php", None)
        .await
        .json();
    assert_eq!(
        st.as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == 1)
            .unwrap()["status"],
        "ocupado"
    );
    // Liberar manualmente.
    for id in [1, 2] {
        call(
            &r,
            h(),
            "POST",
            "/src/api/update_table_status.php",
            js(json!({"table_id": id})),
        )
        .await;
    }

    // Lista de espera: alta, sentar en mesa 3.
    let w = call(
        &r,
        h(),
        "POST",
        "/src/api/add_to_waitlist.php",
        form("customer_name=Jos%C3%A9&number_of_people=2"),
    )
    .await;
    let wid = w.json()["id"].as_i64().unwrap();
    let wl = call(&r, h(), "GET", "/src/api/get_waiting_list.php", None)
        .await
        .json();
    assert!(wl.as_array().unwrap().iter().any(|c| c["id"] == wid));
    let seat = call(
        &r,
        h(),
        "POST",
        "/src/api/seat_client.php",
        js(json!({"client_id": wid, "table_ids": [3]})),
    )
    .await;
    assert_eq!(seat.json()["message"], "Cliente sentado con éxito.");
    let again = call(
        &r,
        h(),
        "POST",
        "/src/api/seat_client.php",
        js(json!({"client_id": wid, "table_ids": [3]})),
    )
    .await;
    assert_eq!(again.status, 404);
    call(
        &r,
        h(),
        "POST",
        "/src/api/update_table_status.php",
        js(json!({"table_id": 3})),
    )
    .await;
}
