//! Integración de reportes (requiere KL_TEST_DATABASE_URL).

use kl_authz::Principal;
use kl_core::{BranchId, Plan, Role, TenantId, UserId};
use kl_events::{MemorySink, Publisher};
use kl_http::HttpRequest;
use kl_reports::{AppState, InlineQueue, LocalStore, router};
use serde_json::{Value, json};
use std::sync::Arc;

const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";

fn who(role: Role, plan: Plan) -> std::collections::HashMap<String, Value> {
    Principal {
        tenant_id: A.parse::<TenantId>().unwrap(),
        branch_id: BranchId(1),
        user_id: UserId(1),
        role,
        session_version: 1,
        plan,
        cell: "c1".into(),
        name: "t".into(),
    }
    .to_authorizer_context()
}

#[tokio::test]
async fn sync_reports_and_async_export() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let dir = std::env::temp_dir().join(format!("kl-reports-{}", std::process::id()));
    let store = Arc::new(LocalStore { dir: dir.clone() });
    let events = Arc::new(Publisher::new(Arc::new(MemorySink::default())));
    let queue = Arc::new(InlineQueue {
        db: db.clone(),
        store: store.clone(),
        events: events.clone(),
    });
    let r = router(AppState {
        db,
        queue,
        store,
        events,
    });
    let post = |auth, path: &str, body: Value| HttpRequest {
        method: "POST".into(),
        path: path.into(),
        headers: [("content-type".to_string(), "application/json".to_string())].into(),
        body: Some(body.to_string().into_bytes()),
        authorizer: auth,
        ..Default::default()
    };

    let denied = r
        .handle(post(
            who(Role::Waiter, Plan::Pro),
            "/src/api/manager/reports/reports_api.php",
            json!({"action": "get_product_mix"}),
        ))
        .await;
    assert_eq!(
        (denied.status, denied.json()["success"].clone()),
        (200, json!(false))
    );
    let mix = r.handle(post(who(Role::Manager, Plan::Pro), "/src/api/manager/reports/reports_api.php",
        json!({"action": "get_product_mix", "start_date": "2020-01-01", "end_date": "2020-02-01"}))).await;
    assert_eq!(mix.json()["success"], true, "{}", mix.body);
    let too_long = r.handle(post(who(Role::Manager, Plan::Pro), "/v1/reports",
        json!({"action": "get_product_mix", "start_date": "2020-01-01", "end_date": "2026-01-01"}))).await;
    assert!(
        too_long.json()["message"]
            .as_str()
            .unwrap()
            .contains("exportación")
    );

    let job = r.handle(post(who(Role::Manager, Plan::Pro), "/v1/reports/exports",
        json!({"kind": "get_table_rotation", "start_date": "2023-06-01", "end_date": "2026-01-01"}))).await;
    assert_eq!(job.status, 202, "{}", job.body);
    let id = job.json()["job_id"].as_str().unwrap().to_string();
    let mut done = false;
    for _ in 0..50 {
        let st = r
            .handle(HttpRequest {
                method: "GET".into(),
                path: format!("/v1/reports/exports/{id}"),
                authorizer: who(Role::Manager, Plan::Pro),
                ..Default::default()
            })
            .await
            .json();
        if st["job"]["status"] == "DONE" {
            assert!(st["download_url"].as_str().unwrap().ends_with(".csv"));
            done = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(done, "el trabajo asíncrono terminó");
    let csv = std::fs::read_to_string(dir.join(format!("{A}/reports/{id}.csv"))).unwrap();
    assert!(
        csv.starts_with("avg_minutes_occupied") || csv.starts_with("total_tables_closed"),
        "{csv}"
    );
}
