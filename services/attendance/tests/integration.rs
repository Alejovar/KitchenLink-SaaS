//! Integración del checador (requiere KL_TEST_DATABASE_URL).

use kl_authz::Principal;
use kl_biometric::store::{FaceStore, LocalKeys};
use kl_core::{BranchId, Plan, Role, TenantId, UserId};
use kl_http::{HttpRequest, HttpResponse, Router};
use serde_json::{Value, json};
use std::collections::HashMap;

const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";

fn who(user: i64, role: Role, plan: Plan) -> HashMap<String, Value> {
    Principal {
        tenant_id: A.parse::<TenantId>().unwrap(),
        branch_id: BranchId(1),
        user_id: UserId(user),
        role,
        session_version: 1,
        plan,
        cell: "c1".into(),
        name: "t".into(),
    }
    .to_authorizer_context()
}

async fn call(
    r: &Router<kl_attendance::AppState>,
    auth: HashMap<String, Value>,
    method: &str,
    path: &str,
    body: Value,
) -> HttpResponse {
    r.handle(HttpRequest {
        method: method.into(),
        path: path.into(),
        headers: [("content-type".to_string(), "application/json".to_string())].into(),
        body: if body.is_null() {
            None
        } else {
            Some(body.to_string().into_bytes())
        },
        authorizer: auth,
        ..Default::default()
    })
    .await
}

#[tokio::test]
async fn checador_flow() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let r = kl_attendance::router(kl_attendance::AppState {
        db: db.clone(),
        faces: FaceStore::new(db.clone(), Box::new(LocalKeys::new(&[3u8; 32]))),
    });
    let ctx = kl_db::TenantCtx::system(A.parse().unwrap(), BranchId(1), "test");
    kl_db::scoped(
        &ctx,
        "DELETE FROM attendance_records WHERE tenant_id = :tenant AND user_id = 3",
    )
    .unwrap()
    .execute(db.pool())
    .await
    .unwrap();
    let mgr = || who(1, Role::Manager, Plan::Pro);
    let face: Vec<f64> = (0..128)
        .map(|i| ((i as f64) * 0.29 + 1.0).sin() * 0.18)
        .collect();

    // Sin consentimiento no se enrola.
    let no = call(
        &r,
        mgr(),
        "POST",
        "/v1/attendance/face/enroll",
        json!({"user_id": 3, "descriptor": face}),
    )
    .await;
    assert_eq!(no.status, 400);
    let ok = call(&r, mgr(), "POST", "/v1/attendance/face/enroll",
        json!({"user_id": 3, "descriptor": face, "consent": {"accepted": true, "notice_version": "v0-draft"}})).await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    // Un mesero no puede enrolar a nadie.
    assert_eq!(call(&r, who(2, Role::Waiter, Plan::Pro), "POST", "/v1/attendance/face/enroll",
        json!({"user_id": 2, "descriptor": face, "consent": {"accepted": true, "notice_version": "v0"}})).await.status, 403);

    // El alias legado con user_id en modo FACIAL ya no permite checar por otra persona.
    let legacy = call(
        &r,
        mgr(),
        "POST",
        "/src/api/attendance/record_attendance.php",
        json!({"user_id": 3, "type": "ENTRADA", "method": "FACIAL"}),
    )
    .await;
    assert_eq!(legacy.status, 403);

    // Facial: identifica a Mónica (3) y registra ENTRADA; segunda ENTRADA → conflicto.
    let probe: Vec<f64> = face.iter().map(|x| x - 0.002).collect();
    let e1 = call(
        &r,
        mgr(),
        "POST",
        "/v1/attendance/face/match",
        json!({"descriptor": probe, "type": "ENTRADA"}),
    )
    .await;
    assert_eq!(e1.status, 200, "{}", e1.body);
    assert_eq!(e1.json()["user_name"], "Mónica Mesera");
    let e2 = call(
        &r,
        mgr(),
        "POST",
        "/v1/attendance/face/match",
        json!({"descriptor": probe, "type": "ENTRADA"}),
    )
    .await;
    assert_eq!(e2.json()["code"], "ALREADY_IN");
    // Plan sin biometría.
    assert_eq!(
        call(
            &r,
            who(1, Role::Manager, Plan::Starter),
            "POST",
            "/v1/attendance/face/match",
            json!({"descriptor": probe, "type": "SALIDA"})
        )
        .await
        .status,
        402
    );
    // Salida manual con usuario y contraseña.
    let out = call(&r, mgr(), "POST", "/src/api/attendance/record_attendance.php",
        json!({"type": "SALIDA", "method": "MANUAL", "username": "mesero2", "password": "test1234"})).await;
    assert_eq!(out.status, 200, "{}", out.body);
    assert!(out.json()["entry_timestamp"].is_string());

    // El mesero 2 solo ve sus registros aunque pida los de otro.
    let mine = call(
        &r,
        who(2, Role::Waiter, Plan::Pro),
        "GET",
        "/v1/attendance",
        Value::Null,
    )
    .await;
    assert_eq!(mine.status, 200, "{}", mine.body);
    assert!(
        mine.json()["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["user_id"] == 2)
    );
    let all = call(&r, mgr(), "GET", "/v1/attendance", Value::Null).await;
    assert!(
        all.json()["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["user_id"] == 3)
    );

    // Borrado (derecho de cancelación): ya no se reconoce.
    assert_eq!(
        call(&r, mgr(), "DELETE", "/v1/attendance/face/3", Value::Null)
            .await
            .status,
        200
    );
    assert_eq!(
        call(
            &r,
            mgr(),
            "POST",
            "/v1/attendance/face/match",
            json!({"descriptor": probe, "type": "ENTRADA"})
        )
        .await
        .status,
        401
    );
}
