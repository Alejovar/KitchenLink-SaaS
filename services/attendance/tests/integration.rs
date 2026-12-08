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
        kiosk: None,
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

fn ddb(ep: &str) -> kl_ddb::Ddb {
    let conf = aws_sdk_dynamodb::Config::builder()
        .behavior_version(aws_sdk_dynamodb::config::BehaviorVersion::latest())
        .region(aws_sdk_dynamodb::config::Region::new("mx-central-1"))
        .endpoint_url(ep)
        .credentials_provider(aws_sdk_dynamodb::config::Credentials::new(
            "local", "local", None, None, "t",
        ))
        .build();
    kl_ddb::Ddb {
        client: aws_sdk_dynamodb::Client::from_conf(conf),
    }
}

/// Checador sin sesión: manual con usuario/contraseña y facial con token de kiosco.
#[tokio::test]
async fn kiosk_and_public_manual() {
    let (Ok(url), Ok(ep)) = (
        std::env::var("KL_TEST_DATABASE_URL"),
        std::env::var("KL_TEST_DDB_ENDPOINT"),
    ) else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let d = ddb(&ep);
    // Contadores de intentos de esta ventana (para poder repetir la prueba).
    let w = chrono::Utc::now().timestamp() / 600;
    for k in [
        "ATTMAN#USER#demo#barra",
        "ATTMAN#USER#demo#nadie",
        "ATTMAN#IP#unknown",
    ] {
        d.client
            .delete_item()
            .table_name("kl-local-usage")
            .key(
                "pk",
                aws_sdk_dynamodb::types::AttributeValue::S(format!("{k}#{w}")),
            )
            .send()
            .await
            .unwrap();
    }
    let r = kl_attendance::router(kl_attendance::AppState {
        db: db.clone(),
        faces: FaceStore::new(db.clone(), Box::new(LocalKeys::new(&[3u8; 32]))),
        kiosk: Some(kl_attendance::kiosk::KioskDeps {
            directory: std::sync::Arc::new(kl_ddb::Directory::new(
                d.clone(),
                "kl-local-directory".into(),
            )),
            kiosks: kl_ddb::Kiosks::new(d.clone(), "kl-local-sessions".into()),
            limiter: kl_ddb::RateLimiter::new(d.clone(), "kl-local-usage".into()),
        }),
    });
    let ctx = kl_db::TenantCtx::system(A.parse().unwrap(), BranchId(1), "test");
    kl_db::scoped(
        &ctx,
        "DELETE FROM attendance_records WHERE tenant_id = :tenant AND user_id IN (5, 6)",
    )
    .unwrap()
    .execute(db.pool())
    .await
    .unwrap();
    let anon = HashMap::new;
    let mgr = || who(1, Role::Manager, Plan::Pro);
    let kiosk_call = |method: &str, path: &str, body: Value, token: Option<&str>| {
        let mut headers: HashMap<String, String> =
            [("content-type".to_string(), "application/json".to_string())].into();
        if let Some(t) = token {
            headers.insert("x-kiosk-token".into(), t.into());
        }
        HttpRequest {
            method: method.into(),
            path: path.into(),
            headers,
            body: (!body.is_null()).then(|| body.to_string().into_bytes()),
            ..Default::default()
        }
    };

    // Manual sin sesión: el restaurante sale del subdominio y el empleado de su contraseña.
    let manual = |user: &str, pw: &str, kind: &str| json!({"tenant": "demo", "username": user, "password": pw, "type": kind, "comment": "kiosco"});
    let bad = call(
        &r,
        anon(),
        "POST",
        "/v1/attendance/kiosk/record",
        manual("barra", "mala", "ENTRADA"),
    )
    .await;
    assert_eq!(bad.status, 401);
    let unknown = call(
        &r,
        anon(),
        "POST",
        "/v1/attendance/kiosk/record",
        manual("nadie", "test1234", "ENTRADA"),
    )
    .await;
    assert_eq!(unknown.status, 401);
    let ok = call(
        &r,
        anon(),
        "POST",
        "/v1/attendance/kiosk/record",
        manual("barra", "test1234", "ENTRADA"),
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    assert_eq!(ok.json()["user_id"], 5);
    assert_eq!(ok.json()["method"], "MANUAL");
    let twice = call(
        &r,
        anon(),
        "POST",
        "/v1/attendance/kiosk/record",
        manual("barra", "test1234", "ENTRADA"),
    )
    .await;
    assert_eq!(twice.json()["code"], "ALREADY_IN");
    let mut plat = manual("ops", "x", "ENTRADA");
    plat["tenant"] = json!("platform");
    assert_eq!(
        call(&r, anon(), "POST", "/v1/attendance/kiosk/record", plat)
            .await
            .status,
        401
    );

    // Facial sin token: no hay identificación anónima.
    let face: Vec<f64> = (0..128)
        .map(|i| ((i as f64) * 0.53 + 2.0).cos() * 0.2)
        .collect();
    let no_token = r
        .handle(kiosk_call(
            "POST",
            "/v1/attendance/kiosk/face",
            json!({"descriptor": face, "type": "ENTRADA"}),
            None,
        ))
        .await;
    assert_eq!(no_token.status, 401);

    // Solo el gerente activa, y solo con un plan que incluya reconocimiento facial.
    assert_eq!(
        call(
            &r,
            who(2, Role::Waiter, Plan::Pro),
            "POST",
            "/v1/attendance/kiosk/activate",
            json!({})
        )
        .await
        .status,
        403
    );
    assert_ne!(
        call(
            &r,
            who(1, Role::Manager, Plan::Starter),
            "POST",
            "/v1/attendance/kiosk/activate",
            json!({})
        )
        .await
        .status,
        201
    );
    let act = call(
        &r,
        mgr(),
        "POST",
        "/v1/attendance/kiosk/activate",
        json!({"label": "Tablet entrada"}),
    )
    .await;
    assert_eq!(act.status, 201, "{}", act.body);
    let token = act.json()["token"].as_str().unwrap().to_string();
    let st = r
        .handle(kiosk_call(
            "GET",
            "/v1/attendance/kiosk/status",
            Value::Null,
            Some(&token),
        ))
        .await
        .json();
    assert_eq!(
        (st["active"].as_bool(), st["label"].as_str()),
        (Some(true), Some("Tablet entrada"))
    );

    // Enrolar a "caja" (6) con varias muestras y checar con el token usando varios cuadros.
    call(&r, mgr(), "DELETE", "/v1/attendance/face/6", Value::Null).await;
    let shift = |d: f64| face.iter().map(|x| x + d).collect::<Vec<f64>>();
    let other: Vec<f64> = (0..128)
        .map(|i| ((i as f64) * 0.91 + 5.0).sin() * 0.2)
        .collect();
    let mixed = call(&r, mgr(), "POST", "/v1/attendance/face/enroll",
        json!({"user_id": 6, "descriptors": [face, other], "consent": {"accepted": true, "notice_version": "v0-draft"}})).await;
    assert_eq!(
        mixed.status, 400,
        "muestras de dos personas: {}",
        mixed.body
    );
    let en = call(&r, mgr(), "POST", "/v1/attendance/face/enroll",
        json!({"user_id": 6, "descriptors": [face, shift(0.004), shift(-0.004)], "consent": {"accepted": true, "notice_version": "v0-draft"}})).await;
    assert_eq!(en.status, 200, "{}", en.body);
    assert_eq!(en.json()["samples"], 3);
    // Cuadros que no coinciden con nadie no alcanzan mayoría.
    let weak = r
        .handle(kiosk_call(
            "POST",
            "/v1/attendance/kiosk/face",
            json!({"descriptors": [shift(0.002), other, other], "type": "ENTRADA"}),
            Some(&token),
        ))
        .await;
    assert_eq!(weak.status, 401, "{}", weak.body);
    let hit = r
        .handle(kiosk_call(
            "POST",
            "/v1/attendance/kiosk/face",
            json!({"descriptors": [shift(0.002), shift(-0.001), face], "type": "ENTRADA"}),
            Some(&token),
        ))
        .await;
    assert_eq!(hit.status, 200, "{}", hit.body);
    assert_eq!(
        (
            hit.json()["user_id"].as_i64(),
            hit.json()["method"].as_str()
        ),
        (Some(6), Some("FACIAL"))
    );

    // Revocar todos: el token deja de servir.
    assert_eq!(
        call(
            &r,
            mgr(),
            "POST",
            "/v1/attendance/kiosk/revoke-all",
            json!({})
        )
        .await
        .status,
        200
    );
    let st = r
        .handle(kiosk_call(
            "GET",
            "/v1/attendance/kiosk/status",
            Value::Null,
            Some(&token),
        ))
        .await
        .json();
    assert_eq!(st["active"], false);
    let after = r
        .handle(kiosk_call(
            "POST",
            "/v1/attendance/kiosk/face",
            json!({"descriptor": face, "type": "SALIDA"}),
            Some(&token),
        ))
        .await;
    assert_eq!(after.status, 401);
    call(&r, mgr(), "DELETE", "/v1/attendance/face/6", Value::Null).await;
}
