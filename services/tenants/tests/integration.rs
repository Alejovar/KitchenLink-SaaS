//! Ciclo de vida completo de un tenant en local (MySQL + DynamoDB Local).
//! Requiere KL_TEST_DATABASE_URL y KL_TEST_DDB_ENDPOINT.

use kl_authz::Principal;
use kl_core::{BranchId, Plan, Role, TenantId, UserId};
use kl_events::{MemorySink, Publisher};
use kl_http::{HttpRequest, HttpResponse};
use kl_reports::LocalStore;
use kl_tenants::{AppState, InlineWorkflows, NoIdentity, StepDeps, router};
use serde_json::{Value, json};
use std::sync::Arc;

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

fn superadmin() -> std::collections::HashMap<String, Value> {
    Principal {
        tenant_id: TenantId::PLATFORM,
        branch_id: BranchId(0),
        user_id: UserId(1),
        role: Role::SuperAdmin,
        session_version: 1,
        plan: Plan::Enterprise,
        cell: "platform".into(),
        name: "ops".into(),
    }
    .to_authorizer_context()
}

#[tokio::test]
async fn tenant_lifecycle_provision_suspend_export_offboard() {
    let (Ok(url), Ok(ep)) = (
        std::env::var("KL_TEST_DATABASE_URL"),
        std::env::var("KL_TEST_DDB_ENDPOINT"),
    ) else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let d = ddb(&ep);
    let directory = Arc::new(kl_ddb::Directory::new(
        d.clone(),
        "kl-local-directory".into(),
    ));
    let store = Arc::new(LocalStore {
        dir: std::env::temp_dir().join(format!("kl-tenants-{}", std::process::id())),
    });
    let deps = Arc::new(StepDeps {
        db: db.clone(),
        directory: directory.clone(),
        identity: Arc::new(NoIdentity),
        store: store.clone(),
    });
    let api = router(AppState {
        db: db.clone(),
        directory: directory.clone(),
        workflows: Arc::new(InlineWorkflows { deps }),
        identity: Arc::new(NoIdentity),
        store,
        events: Arc::new(Publisher::new(Arc::new(MemorySink::default()))),
    });
    let call = |method: &str, path: &str, body: Value, auth| HttpRequest {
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
    };
    let slug = format!(
        "t{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
            % 100_000_000
    );

    // Un gerente de restaurante no es superadmin.
    let mgr = Principal {
        tenant_id: "aaaaaaaa-0000-4000-8000-000000000001".parse().unwrap(),
        branch_id: BranchId(1),
        user_id: UserId(1),
        role: Role::Manager,
        session_version: 1,
        plan: Plan::Pro,
        cell: "c1".into(),
        name: "g".into(),
    }
    .to_authorizer_context();
    assert_eq!(
        api.handle(call("GET", "/v1/tenants", Value::Null, mgr))
            .await
            .status,
        403
    );

    // El tenant de plataforma no se puede suspender, cambiar de plan, tocar flags ni dar de baja,
    // y no aparece en la lista de clientes.
    let platform = "/v1/tenants/00000000-0000-0000-0000-000000000000";
    for (m, path, body) in [
        (
            "POST",
            format!("{platform}/suspend"),
            json!({"reason": "x"}),
        ),
        ("POST", format!("{platform}/plan"), json!({"plan": "trial"})),
        (
            "PUT",
            format!("{platform}/flags"),
            json!({"flags": {"realtime_ws": false}}),
        ),
        (
            "DELETE",
            platform.to_string(),
            json!({"confirm_slug": "platform"}),
        ),
    ] {
        assert_eq!(
            api.handle(call(m, &path, body, superadmin())).await.status,
            403,
            "{m} {path}"
        );
    }
    let listed = api
        .handle(call("GET", "/v1/tenants", Value::Null, superadmin()))
        .await
        .json();
    assert!(
        listed["tenants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["slug"] != "platform")
    );

    // Alta.
    assert_eq!(
        api.handle(call(
            "POST",
            "/v1/tenants",
            json!({"name": "X", "slug": "admin", "admin_password": "segura123"}),
            superadmin()
        ))
        .await
        .status,
        400
    );
    let created: HttpResponse = api.handle(call("POST", "/v1/tenants",
        json!({"name": "Taquería Prueba", "slug": slug, "plan": "starter", "admin_username": "gerente", "admin_password": "segura123"}), superadmin())).await;
    assert_eq!(created.status, 202, "{}", created.body);
    let tid = created.json()["tenant_id"].as_str().unwrap().to_string();
    let dup = api
        .handle(call(
            "POST",
            "/v1/tenants",
            json!({"name": "Y", "slug": slug, "admin_password": "segura123"}),
            superadmin(),
        ))
        .await;
    assert_eq!(dup.json()["code"], "SLUG_TAKEN");
    let e = directory
        .by_slug(&slug)
        .await
        .unwrap()
        .expect("en directorio");
    assert_eq!((e.status.as_str(), e.plan), ("ACTIVE", Plan::Starter));

    // El gerente creado puede iniciar sesión (modo local) con la contraseña inicial.
    let auth = kl_auth::router(kl_auth::AppState {
        db: db.clone(),
        sessions: Arc::new(kl_ddb::Sessions::new(d.clone(), "kl-local-sessions".into())),
        directory: directory.clone(),
        mode: kl_auth::Mode::Local(kl_jwt::LocalSigner::new(
            b"0123456789abcdef0123456789abcdef",
        )),
        legacy_compat: false,
        face: None,
    });
    let login = auth
        .handle(call(
            "POST",
            "/v1/auth/login",
            json!({"tenant": slug, "username": "gerente", "password": "segura123"}),
            Default::default(),
        ))
        .await;
    assert_eq!(login.status, 200, "{}", login.body);

    // Suspender bloquea el login; reactivar lo restablece.
    assert_eq!(
        api.handle(call(
            "POST",
            &format!("/v1/tenants/{tid}/suspend"),
            json!({"reason": "falta de pago"}),
            superadmin()
        ))
        .await
        .status,
        200
    );
    let fresh = kl_ddb::Directory::new(d.clone(), "kl-local-directory".into());
    assert_eq!(
        fresh.by_slug(&slug).await.unwrap().unwrap().status,
        "SUSPENDED"
    );
    let auth2 = kl_auth::router(kl_auth::AppState {
        db: db.clone(),
        sessions: Arc::new(kl_ddb::Sessions::new(d.clone(), "kl-local-sessions".into())),
        directory: Arc::new(kl_ddb::Directory::new(
            d.clone(),
            "kl-local-directory".into(),
        )),
        mode: kl_auth::Mode::Local(kl_jwt::LocalSigner::new(
            b"0123456789abcdef0123456789abcdef",
        )),
        legacy_compat: false,
        face: None,
    });
    let blocked = auth2
        .handle(call(
            "POST",
            "/v1/auth/login",
            json!({"tenant": slug, "username": "gerente", "password": "segura123"}),
            Default::default(),
        ))
        .await;
    assert_eq!(blocked.json()["code"], "TENANT_INACTIVE");
    assert_eq!(
        api.handle(call(
            "POST",
            &format!("/v1/tenants/{tid}/reactivate"),
            Value::Null,
            superadmin()
        ))
        .await
        .status,
        200
    );

    // Uso, flags, exportación.
    let usage = api
        .handle(call(
            "GET",
            &format!("/v1/tenants/{tid}/usage"),
            Value::Null,
            superadmin(),
        ))
        .await
        .json();
    assert_eq!(usage["active_users"], 1);
    assert_eq!(usage["limits"]["max_users"], 15);
    assert_eq!(
        api.handle(call(
            "PUT",
            &format!("/v1/tenants/{tid}/flags"),
            json!({"flags": {"realtime_ws": true}}),
            superadmin()
        ))
        .await
        .status,
        200
    );
    assert_eq!(
        api.handle(call(
            "PUT",
            &format!("/v1/tenants/{tid}/flags"),
            json!({"flags": {"hack": true}}),
            superadmin()
        ))
        .await
        .status,
        400
    );
    let exp = api
        .handle(call(
            "POST",
            &format!("/v1/tenants/{tid}/export"),
            Value::Null,
            superadmin(),
        ))
        .await
        .json();
    let path = exp["download_url"]
        .as_str()
        .unwrap()
        .trim_start_matches("file://")
        .to_string();
    let dump: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(
        dump["tables"].as_array().unwrap().len(),
        10,
        "mesas sembradas"
    );
    assert!(
        dump["users"][0].get("password").is_none(),
        "la exportación no incluye hashes"
    );

    // Baja: requiere confirmación; borra datos y directorio.
    assert_eq!(
        api.handle(call(
            "DELETE",
            &format!("/v1/tenants/{tid}"),
            json!({"confirm_slug": "otro"}),
            superadmin()
        ))
        .await
        .status,
        400
    );
    let off = api
        .handle(call(
            "DELETE",
            &format!("/v1/tenants/{tid}"),
            json!({"confirm_slug": slug}),
            superadmin(),
        ))
        .await;
    assert_eq!(off.status, 202, "{}", off.body);
    let ctx = kl_db::TenantCtx::system(tid.parse().unwrap(), BranchId(1), "test");
    let users = kl_db::scoped(
        &ctx,
        "SELECT COUNT(*) AS n FROM users WHERE tenant_id = :tenant",
    )
    .unwrap()
    .fetch_one_json(db.pool())
    .await
    .unwrap()
    .unwrap();
    assert_eq!(users["n"], 0);
    assert!(
        kl_ddb::Directory::new(d, "kl-local-directory".into())
            .by_slug(&slug)
            .await
            .unwrap()
            .is_none()
    );
    let t = api
        .handle(call(
            "GET",
            &format!("/v1/tenants/{tid}"),
            Value::Null,
            superadmin(),
        ))
        .await
        .json();
    assert_eq!(t["tenant"]["status"], "DELETED");
}

#[tokio::test]
async fn purge_removes_only_expired_face_templates() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        eprintln!("omitida: falta KL_TEST_DATABASE_URL");
        return;
    };
    let db = kl_db::Db::connect(&url).await.expect("db");
    let pool = db.pool();
    // Tenant "otro" (bbbb…0002): usuarios 900001 (vencido) y 900002 (vigente), solo para esta prueba.
    let tenant = "bbbbbbbb-0000-4000-8000-000000000002";
    for (uid, exp) in [
        (900001, "UTC_TIMESTAMP() - INTERVAL 1 DAY"),
        (900002, "UTC_TIMESTAMP() + INTERVAL 1 DAY"),
    ] {
        let sql = format!(
            "INSERT INTO face_templates (tenant_id, branch_id, user_id, ciphertext, nonce, key_version, created_at, expires_at) \
             VALUES (?, 1, ?, X'00', X'000000000000000000000000', 1, UTC_TIMESTAMP(), {exp}) \
             ON DUPLICATE KEY UPDATE expires_at = VALUES(expires_at)"
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(tenant)
            .bind(uid)
            .execute(pool)
            .await
            .expect("insert");
    }
    let n = kl_tenants::purge_expired_biometrics(&db)
        .await
        .expect("purge");
    assert!(n >= 1);
    let left: Vec<i64> = sqlx::query_scalar(
        "SELECT user_id FROM face_templates WHERE tenant_id = ? AND user_id IN (900001, 900002) ORDER BY user_id",
    )
    .bind(tenant)
    .fetch_all(pool)
    .await
    .expect("select");
    assert_eq!(left, vec![900002]);
    sqlx::query("DELETE FROM face_templates WHERE tenant_id = ? AND user_id = 900002")
        .bind(tenant)
        .execute(pool)
        .await
        .expect("cleanup");
}

#[tokio::test]
async fn export_audit_writes_verified_ndjson_and_manifest() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        eprintln!("omitida: falta KL_TEST_DATABASE_URL");
        return;
    };
    let db = kl_db::Db::connect(&url).await.expect("db");
    let tenant: TenantId = "aaaaaaaa-0000-4000-8000-000000000001".parse().unwrap();
    let ctx = kl_db::TenantCtx::system(tenant, BranchId(1), "test");
    for i in 0..3 {
        let mut tx = db.begin().await.unwrap();
        kl_db::audit::record(
            &mut tx,
            &ctx,
            Some(UserId(1)),
            kl_db::audit::AuditAction::Login,
            "export-test",
            i,
            json!({"i": i}),
        )
        .await
        .unwrap();
        kl_db::commit(tx).await.unwrap();
    }
    let dir = std::env::temp_dir().join(format!("kl-audit-{}", std::process::id()));
    let store = LocalStore { dir: dir.clone() };
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let out = kl_tenants::export_audit(&db, &store, Some(&today))
        .await
        .expect("export");
    let m = out["tenants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tenant_id"] == tenant.as_db())
        .expect("manifiesto del tenant demo");
    assert_eq!(m["chain_ok"], true, "{m}");
    assert!(m["count"].as_u64().unwrap() >= 3);
    let nd = std::fs::read_to_string(dir.join(format!("audit/{}/{today}.ndjson", tenant.as_db())))
        .expect("ndjson");
    assert_eq!(nd.lines().count() as u64, m["count"].as_u64().unwrap());
    let _ = std::fs::remove_dir_all(dir);
}
