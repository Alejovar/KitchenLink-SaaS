//! Integración de autenticación en modo local contra MySQL + DynamoDB Local (local/docker-compose.yml).
//! Requiere KL_TEST_DATABASE_URL y KL_TEST_DDB_ENDPOINT (p. ej. http://127.0.0.1:38000).

use kl_auth::{AppState, Mode, router};
use kl_authorizer::{Authorizer, NoLimit};
use kl_biometric::store::{FaceStore, LocalKeys};
use kl_core::{BranchId, TenantId};
use kl_http::{HttpRequest, HttpResponse, Router};
use kl_jwt::{LocalSigner, Verifier};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

const SECRET: &[u8] = b"local-only-test-secret-0123456789abcdef";
const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";

fn ddb(endpoint: &str) -> kl_ddb::Ddb {
    let conf = aws_sdk_dynamodb::Config::builder()
        .behavior_version(aws_sdk_dynamodb::config::BehaviorVersion::latest())
        .region(aws_sdk_dynamodb::config::Region::new("mx-central-1"))
        .endpoint_url(endpoint)
        .credentials_provider(aws_sdk_dynamodb::config::Credentials::new(
            "local", "local", None, None, "test",
        ))
        .build();
    kl_ddb::Ddb {
        client: aws_sdk_dynamodb::Client::from_conf(conf),
    }
}

struct Env {
    auth: Router<AppState>,
    authz: Authorizer,
    db: kl_db::Db,
}

async fn env() -> Option<Env> {
    let url = std::env::var("KL_TEST_DATABASE_URL").ok()?;
    let ep = std::env::var("KL_TEST_DDB_ENDPOINT").ok()?;
    let db = kl_db::Db::connect(&url).await.unwrap();
    let d = ddb(&ep);
    let sessions = Arc::new(kl_ddb::Sessions::new(d.clone(), "kl-local-sessions".into()));
    let directory = Arc::new(kl_ddb::Directory::new(
        d.clone(),
        "kl-local-directory".into(),
    ));
    let face = Arc::new(kl_auth::face::FaceIdentifier {
        store: FaceStore::new(db.clone(), Box::new(LocalKeys::new(&[9u8; 32]))),
    });
    let auth = router(AppState {
        db: db.clone(),
        sessions,
        directory,
        mode: Mode::Local(LocalSigner::new(SECRET)),
        legacy_compat: false,
        face: Some(face),
    });
    let authz = Authorizer {
        verifier: Verifier::Local(LocalSigner::new(SECRET)),
        sessions: Box::new(kl_ddb::Sessions::new(d.clone(), "kl-local-sessions".into())),
        directory: Box::new(kl_ddb::Directory::new(d, "kl-local-directory".into())),
        limiter: Box::new(NoLimit),
    };
    Some(Env { auth, authz, db })
}

async fn post(e: &Env, path: &str, body: Value, ip: &str) -> HttpResponse {
    e.auth
        .handle(HttpRequest {
            method: "POST".into(),
            path: path.into(),
            headers: [("content-type".to_string(), "application/json".to_string())].into(),
            body: Some(body.to_string().into_bytes()),
            source_ip: Some(ip.into()),
            ..Default::default()
        })
        .await
}

async fn allowed(e: &Env, token: &str) -> bool {
    e.authz
        .handle(&json!({"version": "2.0", "headers": {"authorization": format!("Bearer {token}")}}))
        .await["isAuthorized"]
        == true
}

#[tokio::test]
async fn login_single_session_logout_refresh() {
    let Some(e) = env().await else { return };
    let ip = "10.0.0.1";
    let r1 = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "demo", "username": "caja", "password": "test1234"}),
        ip,
    )
    .await;
    assert_eq!(r1.status, 200, "{}", r1.body);
    let b1 = r1.json();
    assert_eq!(b1["user"]["role"], "cashier");
    assert_eq!(b1["redirect"], "/src/php/cashier.php");
    let t1 = b1["id_token"].as_str().unwrap().to_string();
    assert!(allowed(&e, &t1).await);

    // Segundo login (otro dispositivo): el primer token deja de servir.
    let t2 = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "demo", "username": "caja", "password": "test1234"}),
        ip,
    )
    .await
    .json()["id_token"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(allowed(&e, &t2).await);
    assert!(
        !allowed(&e, &t1).await,
        "sesión única: el token anterior debe ser rechazado"
    );

    // Refresh con la sesión vieja falla; con la vigente funciona.
    let old = post(&e, "/v1/auth/refresh", json!({"id_token": t1}), ip).await;
    assert_eq!(old.json()["code"], "SESSION_REVOKED");
    let new = post(&e, "/v1/auth/refresh", json!({"id_token": t2}), ip).await;
    assert_eq!(new.status, 200, "{}", new.body);

    // Logout revoca todo.
    let ctx_auth = e
        .authz
        .authorize(&t2)
        .await
        .unwrap()
        .to_authorizer_context();
    let lo = e
        .auth
        .handle(HttpRequest {
            method: "POST".into(),
            path: "/v1/auth/logout".into(),
            authorizer: ctx_auth,
            ..Default::default()
        })
        .await;
    assert_eq!(lo.status, 200, "{}", lo.body);
    assert!(!allowed(&e, &t2).await);
}

#[tokio::test]
async fn failures_are_generic_and_lock_out() {
    let Some(e) = env().await else { return };
    let ip = format!("10.9.{}.{}", std::process::id() % 250, rand_octet());
    let unknown = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "demo", "username": "no-existe", "password": "x"}),
        &ip,
    )
    .await;
    let wrong = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "demo", "username": "barra", "password": "mala"}),
        &ip,
    )
    .await;
    assert_eq!(
        unknown.json()["message"],
        wrong.json()["message"],
        "no se revela si el usuario existe"
    );
    assert_eq!(wrong.json()["message"], "Usuario o contraseña incorrectos.");
    for _ in 0..5 {
        post(
            &e,
            "/v1/auth/login",
            json!({"tenant": "demo", "username": "barra", "password": "mala"}),
            &ip,
        )
        .await;
    }
    let locked = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "demo", "username": "barra", "password": "test1234"}),
        &ip,
    )
    .await;
    assert_eq!(locked.status, 429, "{}", locked.body);
    // Tenant inexistente: mismo mensaje genérico.
    let t = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "nadie", "username": "x", "password": "y"}),
        "10.0.0.7",
    )
    .await;
    assert_eq!(t.json()["message"], "Usuario o contraseña incorrectos.");
    // Limpia los intentos para no afectar otras pruebas.
    let ctx = kl_db::TenantCtx::system(A.parse::<TenantId>().unwrap(), BranchId(1), "test");
    kl_db::scoped(
        &ctx,
        "DELETE FROM login_attempts WHERE tenant_id = :tenant AND ip_address = ?",
    )
    .unwrap()
    .bind(ip.as_str())
    .execute(e.db.pool())
    .await
    .unwrap();
}

fn rand_octet() -> u32 {
    (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
        % 250)
        + 1
}

#[tokio::test]
async fn business_rules_on_login() {
    let Some(e) = env().await else { return };
    let inactive = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "demo", "username": "inactivo", "password": "test1234"}),
        "10.0.1.1",
    )
    .await;
    assert_eq!(inactive.status, 403);
    assert_eq!(
        inactive.json()["message"],
        "Esta cuenta de usuario ha sido desactivada. Contacte al administrador."
    );
    // Tenant `otro` tiene la caja cerrada: el mesero no entra; el gerente sí.
    let waiter = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "otro", "username": "mesero1", "password": "test1234"}),
        "10.0.1.2",
    )
    .await;
    assert_eq!(waiter.json()["code"], "SHIFT_CLOSED");
    let mgr = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "otro", "username": "gerente", "password": "test1234"}),
        "10.0.1.3",
    )
    .await;
    assert_eq!(mgr.status, 200);
    // El mismo usuario "gerente" de otro tenant no da acceso al tenant demo con ese token.
    let tok = mgr.json()["id_token"].as_str().unwrap().to_string();
    let p = e.authz.authorize(&tok).await.unwrap();
    assert_eq!(
        p.tenant_id.to_string(),
        "bbbbbbbb-0000-4000-8000-000000000002"
    );
}

#[tokio::test]
async fn face_login_requires_pin_and_plan() {
    let Some(e) = env().await else { return };
    let ctx = kl_db::TenantCtx::system(A.parse::<TenantId>().unwrap(), BranchId(1), "test");
    let store = FaceStore::new(e.db.clone(), Box::new(LocalKeys::new(&[9u8; 32])));
    let face: Vec<f64> = (0..128).map(|i| ((i as f64) * 0.11).cos() * 0.15).collect();
    store
        .enroll(
            &ctx,
            1,
            &[kl_biometric::Descriptor::from_slice(&face).unwrap()],
            "v0-draft",
            1,
        )
        .await
        .unwrap();
    let probe: Vec<f64> = face.iter().map(|x| x + 0.003).collect();
    let bad_pin = post(
        &e,
        "/v1/auth/face-login",
        json!({"tenant": "demo", "descriptor": probe, "pin": "9999"}),
        "10.0.2.1",
    )
    .await;
    assert_eq!(bad_pin.status, 401);
    let ok = post(
        &e,
        "/v1/auth/face-login",
        json!({"tenant": "demo", "descriptor": probe, "pin": "1234"}),
        "10.0.2.2",
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    assert_eq!(ok.json()["user"]["id"], 1);
    // Un rostro distinto no entra.
    let stranger: Vec<f64> = (0..128).map(|i| ((i as f64) * 0.53).sin() * 0.2).collect();
    let no = post(
        &e,
        "/v1/auth/face-login",
        json!({"tenant": "demo", "descriptor": stranger, "pin": "1234"}),
        "10.0.2.3",
    )
    .await;
    assert_eq!(no.status, 401);
    // Plan starter (tenant `otro`) no incluye biometría.
    let plan = post(
        &e,
        "/v1/auth/face-login",
        json!({"tenant": "otro", "descriptor": probe, "pin": "1234"}),
        "10.0.2.4",
    )
    .await;
    assert_eq!(plan.status, 402);
    // La plantilla está cifrada en reposo (no contiene los floats en claro).
    let raw = kl_db::scoped(
        &ctx,
        "SELECT HEX(ciphertext) AS c FROM face_templates WHERE tenant_id = :tenant AND user_id = 1",
    )
    .unwrap()
    .fetch_one_json(e.db.pool())
    .await
    .unwrap()
    .unwrap();
    let plain_hex: String = kl_biometric::Descriptor::from_slice(&face)
        .unwrap()
        .to_bytes()[..16]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    assert!(!raw["c"].as_str().unwrap().contains(&plain_hex));
    let _ = HashMap::<String, String>::new();
}

#[tokio::test]
async fn users_admin_create_deactivate_revokes_session() {
    let Some(e) = env().await else { return };
    let mgr_tok = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "demo", "username": "gerente", "password": "test1234"}),
        "10.0.3.1",
    )
    .await
    .json()["id_token"]
        .as_str()
        .unwrap()
        .to_string();
    let mgr_ctx = e
        .authz
        .authorize(&mgr_tok)
        .await
        .unwrap()
        .to_authorizer_context();
    let admin = |path: &str, body: Value| HttpRequest {
        method: "POST".into(),
        path: path.into(),
        headers: [("content-type".to_string(), "application/json".to_string())].into(),
        body: Some(body.to_string().into_bytes()),
        authorizer: mgr_ctx.clone(),
        ..Default::default()
    };
    let uname = format!(
        "tmp{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
            % 1_000_000
    );
    let weak = e
        .auth
        .handle(admin(
            "/src/api/manager/users/save_user.php",
            json!({"name": "Temporal", "user": uname, "role_id": 6, "password": "123"}),
        ))
        .await;
    assert_eq!(weak.json()["success"], false);
    let created = e
        .auth
        .handle(admin(
            "/src/api/manager/users/save_user.php",
            json!({"name": "Temporal", "user": uname, "role_id": 6, "password": "segura123"}),
        ))
        .await;
    assert_eq!(created.json()["success"], true, "{}", created.body);
    let id = created.json()["id"].as_i64().unwrap();
    let dup = e
        .auth
        .handle(admin(
            "/v1/auth/users",
            json!({"name": "Otro", "user": uname, "role_id": 2, "password": "segura123"}),
        ))
        .await;
    assert_eq!(dup.json()["success"], false);
    // El nuevo usuario inicia sesión; al desactivarlo su sesión muere.
    let t = post(
        &e,
        "/v1/auth/login",
        json!({"tenant": "demo", "username": uname, "password": "segura123"}),
        "10.0.3.2",
    )
    .await
    .json()["id_token"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(allowed(&e, &t).await);
    let off = e
        .auth
        .handle(admin(
            "/src/api/manager/users/toggle_user_status.php",
            json!({"id": id, "status": "INACTIVO"}),
        ))
        .await;
    assert_eq!(off.json()["success"], true, "{}", off.body);
    assert!(!allowed(&e, &t).await, "desactivar revoca la sesión");
    // No puede desactivarse a sí mismo.
    let selfoff = e
        .auth
        .handle(admin(
            "/v1/auth/users/status",
            json!({"id": 1, "status": "INACTIVO"}),
        ))
        .await;
    assert_eq!(
        selfoff.json()["message"],
        "No puedes desactivar tu propia cuenta."
    );
    // La lista incluye has_face/has_pin y nada de otros tenants.
    let list = e
        .auth
        .handle(HttpRequest {
            method: "GET".into(),
            path: "/src/api/manager/users/get_all_users.php".into(),
            authorizer: mgr_ctx.clone(),
            ..Default::default()
        })
        .await
        .json();
    let users = list["users"].as_array().unwrap();
    assert!(users.iter().any(|u| u["user"] == uname.as_str()));
    assert!(!users.iter().any(|u| u["name"] == "Otro Gerente"));
}
