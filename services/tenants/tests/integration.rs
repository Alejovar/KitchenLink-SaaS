//! Ciclo de vida completo de un tenant en local (MySQL + DynamoDB Local).
//! Requiere KL_TEST_DATABASE_URL y KL_TEST_DDB_ENDPOINT.

use kl_authz::Principal;
use kl_core::{BranchId, Plan, Role, TenantId, UserId};
use kl_events::{MemorySink, Publisher};
use kl_http::{HttpRequest, HttpResponse};
use kl_reports::LocalStore;
use kl_tenants::{AppState, InlineWorkflows, NoIdentity, NoSignupLimit, StepDeps, router};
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
        signup_limiter: Arc::new(NoSignupLimit),
        quotes: Arc::new(kl_tenants::quotes::MemoryQuotes::default()),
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

/// Limitador de prueba: deja pasar `n` altas y luego niega.
struct CountingLimit(std::sync::atomic::AtomicU32, u32);

#[async_trait::async_trait]
impl kl_tenants::SignupLimiter for CountingLimit {
    async fn allow(&self, _: &str) -> kl_core::Result<()> {
        if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < self.1 {
            Ok(())
        } else {
            Err(kl_core::AppError::too_many_requests())
        }
    }
}

#[tokio::test]
async fn public_signup_creates_trial_tenant() {
    let (Ok(url), Ok(ep)) = (
        std::env::var("KL_TEST_DATABASE_URL"),
        std::env::var("KL_TEST_DDB_ENDPOINT"),
    ) else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let directory = Arc::new(kl_ddb::Directory::new(
        ddb(&ep),
        "kl-local-directory".into(),
    ));
    let store = Arc::new(LocalStore {
        dir: std::env::temp_dir().join(format!("kl-signup-{}", std::process::id())),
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
        signup_limiter: Arc::new(CountingLimit(Default::default(), 1)),
        quotes: Arc::new(kl_tenants::quotes::MemoryQuotes::default()),
    });
    // Rutas públicas: sin authorizer.
    let call = |method: &str, path: &str, body: Value| HttpRequest {
        method: method.into(),
        path: path.into(),
        headers: [("content-type".to_string(), "application/json".to_string())].into(),
        body: (!body.is_null()).then(|| body.to_string().into_bytes()),
        ..Default::default()
    };
    let slug = format!(
        "s{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
            % 100_000_000
    );

    let plans = api
        .handle(call("GET", "/v1/tenants/signup/plans", Value::Null))
        .await;
    assert_eq!(plans.status, 200);
    let plans = plans.json();
    assert_eq!(plans["plans"].as_array().unwrap().len(), 4);
    assert_eq!(plans["trial_days"], 14);

    let q = |path: &str, slug: &str| HttpRequest {
        method: "GET".into(),
        path: path.into(),
        query: [("slug".to_string(), slug.to_string())].into(),
        ..Default::default()
    };
    let chk = |s: &str| q("/v1/tenants/signup/check", s);
    assert_eq!(api.handle(chk("demo")).await.json()["available"], false);
    assert_eq!(api.handle(chk("admin")).await.json()["reason"], "invalid");
    assert_eq!(api.handle(chk(&slug)).await.json()["available"], true);

    let good = json!({"restaurant_name": "Fonda Registro", "slug": slug, "owner_name": "Rosa Pérez",
        "email": "rosa@example.com", "password": "segura123", "plan_interest": "pro", "accept_terms": true});
    let mut bad = good.clone();
    bad["accept_terms"] = json!(false);
    assert_eq!(
        api.handle(call("POST", "/v1/tenants/signup", bad))
            .await
            .status,
        400
    );
    let mut bot = good.clone();
    bot["website"] = json!("http://spam.example");
    assert_eq!(
        api.handle(call("POST", "/v1/tenants/signup", bot))
            .await
            .status,
        400
    );
    let mut mail = good.clone();
    mail["email"] = json!("no-es-correo");
    assert_eq!(
        api.handle(call("POST", "/v1/tenants/signup", mail))
            .await
            .status,
        400
    );

    let r = api
        .handle(call("POST", "/v1/tenants/signup", good.clone()))
        .await;
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json()["username"], "gerente");
    // En local el flujo corre en línea: el alta ya quedó activa, en plan Prueba.
    let st = api
        .handle(q("/v1/tenants/signup/status", &slug))
        .await
        .json();
    assert_eq!(st["status"], "ACTIVE");
    let e = directory.by_slug(&slug).await.unwrap().unwrap();
    assert_eq!(e.plan, Plan::Trial);
    // El gerente lleva el nombre del responsable y la prueba vence en 14 días.
    let t = kl_db::PlatformToken::system("prueba de registro");
    let row = kl_db::PlatformQuery::new(&t,
        "SELECT u.name, DATEDIFF(s.current_period_end, UTC_TIMESTAMP()) AS days FROM users u \
         JOIN subscriptions s ON s.tenant_id = u.tenant_id WHERE u.tenant_id = ? AND u.user = 'gerente'")
        .bind(e.tenant_id.to_string())
        .fetch_one_json(db.pool())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row["name"], "Rosa Pérez");
    assert!((13..=14).contains(&row["days"].as_i64().unwrap()), "{row}");

    // El limitador (1 alta permitida en esta prueba) niega la siguiente con 429.
    let mut other = good.clone();
    other["slug"] = json!(format!("{slug}x"));
    assert_eq!(
        api.handle(call("POST", "/v1/tenants/signup", other))
            .await
            .status,
        429
    );
}

#[tokio::test]
async fn quote_request_public_and_admin_inbox() {
    let (Ok(url), Ok(ep)) = (
        std::env::var("KL_TEST_DATABASE_URL"),
        std::env::var("KL_TEST_DDB_ENDPOINT"),
    ) else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let directory = Arc::new(kl_ddb::Directory::new(
        ddb(&ep),
        "kl-local-directory".into(),
    ));
    let store = Arc::new(LocalStore {
        dir: std::env::temp_dir().join(format!("kl-quotes-{}", std::process::id())),
    });
    let deps = Arc::new(StepDeps {
        db: db.clone(),
        directory: directory.clone(),
        identity: Arc::new(NoIdentity),
        store: store.clone(),
    });
    // Almacén real (DynamoDB Local) para probar también kl_ddb::Leads.
    struct Ddbq(kl_ddb::Leads);
    #[async_trait::async_trait]
    impl kl_tenants::quotes::QuoteStore for Ddbq {
        async fn save(&self, id: &str, doc: &Value) -> kl_core::Result<()> {
            self.0.put(id, "NEW", doc).await
        }
        async fn list(&self, limit: i32) -> kl_core::Result<Vec<Value>> {
            self.0.list(limit).await
        }
        async fn set_status(&self, id: &str, st: &str, note: &str) -> kl_core::Result<bool> {
            self.0.set_status(id, st, note).await
        }
    }
    let api = router(AppState {
        db,
        directory,
        workflows: Arc::new(InlineWorkflows { deps }),
        identity: Arc::new(NoIdentity),
        store,
        events: Arc::new(Publisher::new(Arc::new(MemorySink::default()))),
        signup_limiter: Arc::new(NoSignupLimit),
        quotes: Arc::new(Ddbq(kl_ddb::Leads::new(ddb(&ep), "kl-local-leads".into()))),
    });
    let call = |method: &str, path: &str, body: Value, auth| HttpRequest {
        method: method.into(),
        path: path.into(),
        headers: [("content-type".to_string(), "application/json".to_string())].into(),
        body: (!body.is_null()).then(|| body.to_string().into_bytes()),
        authorizer: auth,
        ..Default::default()
    };
    let none = std::collections::HashMap::new;

    let cat = api
        .handle(call(
            "GET",
            "/v1/tenants/quotes/catalog",
            Value::Null,
            none(),
        ))
        .await;
    assert_eq!(cat.status, 200);
    let cat = cat.json();
    assert_eq!(cat["kits"].as_array().unwrap().len(), 3);
    assert_eq!(cat["tax_included"], true);

    let good = json!({"name": "Rosa", "business": "Fonda Rosa", "email": "rosa@example.com",
        "phone": "55 1234 5678", "city": "CDMX", "kit": "basico", "accept_privacy": true,
        "config": {"waiters": 2, "kitchen": 1, "bar": 0, "registers": 1, "printer": "basic", "cash_drawer": true, "branches": 1},
        // El cliente no fija el total: se ignora y se recalcula.
        "total_mxn": 1});
    let mut bad = good.clone();
    bad["config"]["branches"] = json!(0);
    assert_eq!(
        api.handle(call("POST", "/v1/tenants/quotes/requests", bad, none()))
            .await
            .status,
        400
    );
    let mut bot = good.clone();
    bot["website"] = json!("x");
    assert_eq!(
        api.handle(call("POST", "/v1/tenants/quotes/requests", bot, none()))
            .await
            .status,
        400
    );

    let r = api
        .handle(call("POST", "/v1/tenants/quotes/requests", good, none()))
        .await;
    assert_eq!(r.status, 201, "{}", r.body);
    let r = r.json();
    let id = r["id"].as_str().unwrap().to_string();
    assert_eq!(r["total_mxn"], cat["kits"][0]["total_mxn"]);

    // La bandeja es solo de plataforma.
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
        api.handle(call("GET", "/v1/tenants/quotes/requests", Value::Null, mgr))
            .await
            .status,
        403
    );
    let inbox = api
        .handle(call(
            "GET",
            "/v1/tenants/quotes/requests",
            Value::Null,
            superadmin(),
        ))
        .await
        .json();
    let q = inbox["quotes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(
        (q["status"].as_str(), q["business"].as_str()),
        (Some("NEW"), Some("Fonda Rosa"))
    );

    let path = format!("/v1/tenants/quotes/requests/{id}");
    let up = api
        .handle(call(
            "PUT",
            &path,
            json!({"status": "contacted", "note": "Llamé el lunes"}),
            superadmin(),
        ))
        .await;
    assert_eq!(up.status, 200, "{}", up.body);
    assert_eq!(
        api.handle(call("PUT", &path, json!({"status": "NOPE"}), superadmin()))
            .await
            .status,
        400
    );
    assert_eq!(
        api.handle(call(
            "PUT",
            "/v1/tenants/quotes/requests/0000000000000-deadbeef",
            json!({"status": "WON"}),
            superadmin()
        ))
        .await
        .status,
        404
    );
    let inbox = api
        .handle(call(
            "GET",
            "/v1/tenants/quotes/requests",
            Value::Null,
            superadmin(),
        ))
        .await
        .json();
    let q = inbox["quotes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(
        (q["status"].as_str(), q["note"].as_str()),
        (Some("CONTACTED"), Some("Llamé el lunes"))
    );
}
