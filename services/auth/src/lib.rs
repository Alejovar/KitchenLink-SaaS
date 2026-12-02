//! Servicio `auth`.
//!
//! Rutas:
//! - `POST /v1/auth/login` (pública) `{tenant, username, password}`
//! - `POST /v1/auth/refresh` (pública) `{refresh_token, id_token}`
//! - `POST /v1/auth/logout` (autenticada): revoca TODAS las sesiones del usuario
//! - `GET  /v1/auth/me` (autenticada)
//! - `POST /v1/auth/face-login` (pública) `{tenant, descriptor[128], pin}`
//!
//! Sesión única: cada login incrementa `session_version` (DynamoDB) y el token lleva `kl_sv`;
//! el authorizer rechaza tokens con versión anterior. En Cognito el incremento ocurre en el
//! trigger Pre Token Generation (solo tras validar la contraseña: nadie puede "tumbar" la
//! sesión de otro con una contraseña incorrecta).
//!
//! Cambios respecto a `login_handler.php` (ver cambios-de-contrato.md):
//! - Mensaje genérico "Usuario o contraseña incorrectos." (antes revelaba si el usuario existía).
//! - Bloqueo por intentos por (tenant, usuario) e IP, no por cookie de dispositivo (que el
//!   atacante podía borrar).

pub mod cognito;
pub mod cognito_users;
pub mod face;
pub mod triggers;
pub mod users;

use aws_sdk_cognitoidentityprovider::Client as CognitoClient;
use kl_core::{AppError, Result, Role, TenantId, UserId};
use kl_db::audit::{self, AuditAction};
use kl_db::{Db, TenantCtx, scoped};
use kl_ddb::{Directory, Sessions, TenantEntry};
use kl_http::{Reply, Req, Router, opts};
use kl_jwt::{LocalSigner, SessionClaims, Verifier};
use serde_json::{Value, json};
use std::sync::Arc;

pub const MAX_FAILED_ATTEMPTS: i64 = 5;
pub const LOCKOUT_MINUTES: i64 = 3;
/// Ventana para refrescar con un id_token expirado.
pub const REFRESH_WINDOW_SECS: u64 = 12 * 3600;

pub enum Mode {
    /// Desarrollo local: bcrypt contra `users` y JWT HS256.
    Local(LocalSigner),
    /// AWS: Cognito (USER_PASSWORD_AUTH) + verificador RS256.
    Cognito {
        client: CognitoClient,
        client_id: String,
        user_pool_id: String,
        verifier: Verifier,
    },
}

pub struct AppState {
    pub db: Db,
    pub sessions: Arc<Sessions>,
    pub directory: Arc<Directory>,
    pub mode: Mode,
    /// Durante el strangler: invalidar también la sesión PHP (`users.session_token`).
    pub legacy_compat: bool,
    pub face: Option<Arc<face::FaceIdentifier>>,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("auth", state)
        .post("/v1/auth/login", opts().public(), login)
        .post("/v1/auth/refresh", opts().public(), refresh)
        .post("/v1/auth/logout", opts(), logout)
        .get("/v1/auth/me", opts(), me)
        .post("/v1/auth/face-login", opts().public(), face::face_login)
        // Administración de usuarios (gerente); alias de manager/users/*.php
        .get(
            "/v1/auth/users",
            opts()
                .alias("/src/api/manager/users/get_all_users.php")
                .legacy_errors_200(),
            users::list,
        )
        .get(
            "/v1/auth/roles",
            opts()
                .alias("/src/api/manager/users/get_roles.php")
                .legacy_errors_200(),
            users::roles,
        )
        .post(
            "/v1/auth/users",
            opts()
                .alias("/src/api/manager/users/save_user.php")
                .legacy_errors_200(),
            users::save,
        )
        .post(
            "/v1/auth/users/status",
            opts()
                .alias("/src/api/manager/users/toggle_user_status.php")
                .legacy_errors_200(),
            users::toggle_status,
        )
        .post("/v1/auth/users/pin", opts(), users::set_pin)
        .get("/v1/auth/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

/// Fila de usuario necesaria para emitir sesión.
#[derive(Debug, Clone)]
pub struct UserRow {
    pub id: i64,
    pub branch_id: i32,
    pub name: String,
    pub role: Role,
    pub active: bool,
    pub password_hash: String,
    pub pin_hash: Option<String>,
}

pub async fn load_user(db: &Db, ctx: &TenantCtx, username: &str) -> Result<Option<UserRow>> {
    let row = scoped(
        ctx,
        "SELECT id, branch_id, name, rol_id, status, password, pin_hash FROM users WHERE tenant_id = :tenant AND user = ?",
    )?
    .bind(username)
    .fetch_one_json(db.pool())
    .await?;
    Ok(row.and_then(|r| row_to_user(&r)))
}

pub async fn load_user_by_id(db: &Db, ctx: &TenantCtx, id: i64) -> Result<Option<UserRow>> {
    let row = scoped(
        ctx,
        "SELECT id, branch_id, name, rol_id, status, password, pin_hash FROM users WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(id)
    .fetch_one_json(db.pool())
    .await?;
    Ok(row.and_then(|r| row_to_user(&r)))
}

fn row_to_user(r: &Value) -> Option<UserRow> {
    Some(UserRow {
        id: r["id"].as_i64()?,
        branch_id: r["branch_id"].as_i64().unwrap_or(1) as i32,
        name: r["name"].as_str().unwrap_or_default().to_string(),
        role: Role::from_legacy_id(r["rol_id"].as_i64()? as i32)?,
        active: r["status"].as_str() == Some("ACTIVO"),
        password_hash: r["password"].as_str().unwrap_or_default().to_string(),
        pin_hash: r["pin_hash"].as_str().map(str::to_string),
    })
}

pub fn generic_login_error() -> AppError {
    AppError::unauthorized("Usuario o contraseña incorrectos.")
}

/// Tenant operativo por slug.
pub async fn tenant_by_slug(dir: &Directory, slug: &str) -> Result<TenantEntry> {
    let slug = slug.trim().to_ascii_lowercase();
    if slug.is_empty()
        || slug.len() > 63
        || !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(generic_login_error());
    }
    let e = dir.by_slug(&slug).await?.ok_or_else(generic_login_error)?;
    if !e.is_operational() {
        return Err(AppError::tenant_inactive());
    }
    Ok(e)
}

async fn too_many_attempts(db: &Db, ctx: &TenantCtx, username: &str, ip: &str) -> Result<bool> {
    let n = scoped(
        ctx,
        "SELECT COUNT(*) AS n FROM login_attempts WHERE tenant_id = :tenant \
         AND (username = ? OR ip_address = ?) AND attempt_time > NOW() - INTERVAL ? MINUTE",
    )?
    .bind(username)
    .bind(ip)
    .bind(LOCKOUT_MINUTES)
    .fetch_one_json(db.pool())
    .await?
    .and_then(|r| r["n"].as_i64())
    .unwrap_or(0);
    Ok(n >= MAX_FAILED_ATTEMPTS)
}

pub async fn record_failure(db: &Db, ctx: &TenantCtx, username: &str, ip: &str) -> Result<()> {
    scoped(
        ctx,
        "INSERT INTO login_attempts (tenant_id, branch_id, ip_address, username, attempt_time) VALUES (:tenant, :branch, ?, ?, NOW())",
    )?
    .bind(ip)
    .bind(username.chars().take(25).collect::<String>())
    .execute(db.pool())
    .await?;
    Ok(())
}

/// Reglas comunes tras verificar la identidad (contraseña o rostro+PIN).
pub async fn post_auth_checks(db: &Db, ctx: &TenantCtx, user: &UserRow) -> Result<()> {
    if !user.active {
        return Err(AppError::forbidden(
            "Esta cuenta de usuario ha sido desactivada. Contacte al administrador.",
        ));
    }
    if user.role == Role::Waiter && kl_db::common::open_shift(db.pool(), ctx).await?.is_none() {
        return Err(AppError::blocked(
            "SHIFT_CLOSED",
            "El turno de caja está cerrado. El cajero o gerente debe iniciar sesión para abrir.",
        ));
    }
    Ok(())
}

/// Efectos de un login exitoso: limpia intentos, invalida la sesión PHP, audita.
pub async fn on_login_success(
    s: &AppState,
    ctx: &TenantCtx,
    user: &UserRow,
    username: &str,
    ip: &str,
    method: AuditAction,
) -> Result<()> {
    let mut tx = s.db.begin().await?;
    scoped(
        ctx,
        "DELETE FROM login_attempts WHERE tenant_id = :tenant AND (username = ? OR ip_address = ?)",
    )?
    .bind(username)
    .bind(ip)
    .execute(&mut *tx)
    .await?;
    if s.legacy_compat {
        // Sesión única también contra el PHP durante la convivencia.
        let token = hex::encode(rand::random::<[u8; 32]>());
        scoped(
            ctx,
            "UPDATE users SET session_token = ? WHERE tenant_id = :tenant AND id = ?",
        )?
        .bind(token)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    }
    audit::record(
        &mut tx,
        ctx,
        Some(UserId(user.id)),
        method,
        "user",
        user.id,
        json!({"ip": ip}),
    )
    .await?;
    kl_db::commit(tx).await
}

pub fn login_response(
    id_token: &str,
    refresh_token: Option<&str>,
    expires_in: i64,
    user: &UserRow,
) -> Reply {
    Reply::ok(json!({
        "message": "Login correcto",
        "id_token": id_token,
        "refresh_token": refresh_token,
        "expires_in": expires_in,
        "user": {"id": user.id, "name": user.name, "role": user.role.as_str(), "role_id": user.role.legacy_id()},
        "redirect": user.role.home_path(),
    }))
}

pub async fn login(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let tenant = r.str("tenant").unwrap_or_default();
    let username = r
        .str("username")
        .or_else(|| r.str("user"))
        .unwrap_or_default()
        .trim()
        .to_string();
    let password = r.str("password").unwrap_or_default();
    let ip = r.source_ip.clone().unwrap_or_default();
    if username.is_empty() || password.is_empty() {
        return Err(AppError::bad_request("Usuario y contraseña requeridos"));
    }
    let entry = tenant_by_slug(&s.directory, &tenant).await?;
    let ctx = TenantCtx::system(entry.tenant_id, kl_core::BranchId(1), "login");
    if too_many_attempts(&s.db, &ctx, &username, &ip).await? {
        return Err(AppError::too_many_requests().with_internal("bloqueo de login")).map_err(
            |mut e| {
                e.message = format!("Demasiados intentos. Intente en {LOCKOUT_MINUTES} minutos.");
                e
            },
        );
    }

    match &s.mode {
        Mode::Local(signer) => {
            let user = load_user(&s.db, &ctx, &username).await?;
            let ok = match &user {
                Some(u) => {
                    let (pw, h) = (password.clone(), u.password_hash.clone());
                    tokio::task::spawn_blocking(move || bcrypt::verify(pw, &h).unwrap_or(false))
                        .await
                        .map_err(|e| AppError::internal(e.to_string()))?
                }
                None => {
                    // Tiempo constante aproximado para no revelar si el usuario existe.
                    let _ = tokio::task::spawn_blocking(|| bcrypt::hash("x", 10)).await;
                    false
                }
            };
            let Some(user) = user.filter(|_| ok) else {
                record_failure(&s.db, &ctx, &username, &ip).await?;
                return Err(generic_login_error());
            };
            let ctx =
                TenantCtx::system(entry.tenant_id, kl_core::BranchId(user.branch_id), "login");
            post_auth_checks(&s.db, &ctx, &user).await?;
            let sv = s.sessions.bump(entry.tenant_id, UserId(user.id)).await?;
            let token = signer.issue(&claims_for(entry.tenant_id, &user, sv))?;
            on_login_success(&s, &ctx, &user, &username, &ip, AuditAction::Login).await?;
            Ok(login_response(&token, Some(&token), signer.ttl_secs, &user))
        }
        Mode::Cognito {
            client, client_id, ..
        } => {
            let cognito_user = format!("{}#{}", entry.slug, username);
            let out =
                match cognito::password_auth(client, client_id, &cognito_user, &password).await {
                    Ok(o) => o,
                    Err(e) if e.code == "UNAUTHORIZED" => {
                        record_failure(&s.db, &ctx, &username, &ip).await?;
                        return Err(generic_login_error());
                    }
                    Err(e) => return Err(e),
                };
            let claims = kl_jwt::normalize(&kl_jwt::unverified_payload(&out.id_token)?)?;
            if claims.tenant_id != entry.tenant_id {
                return Err(generic_login_error().with_internal("tenant del token distinto"));
            }
            let user = load_user_by_id(&s.db, &ctx, claims.user_id.0)
                .await?
                .ok_or_else(generic_login_error)?;
            let ctx =
                TenantCtx::system(entry.tenant_id, kl_core::BranchId(user.branch_id), "login");
            if let Err(e) = post_auth_checks(&s.db, &ctx, &user).await {
                // Ya se emitió sesión en Cognito: revocarla.
                s.sessions.revoke(entry.tenant_id, UserId(user.id)).await?;
                return Err(e);
            }
            on_login_success(&s, &ctx, &user, &username, &ip, AuditAction::Login).await?;
            Ok(login_response(
                &out.id_token,
                out.refresh_token.as_deref(),
                out.expires_in,
                &user,
            ))
        }
    }
}

pub fn claims_for(tenant: TenantId, user: &UserRow, sv: i64) -> SessionClaims {
    SessionClaims {
        sub: format!("local-{tenant}-{}", user.id),
        tenant_id: tenant,
        branch_id: kl_core::BranchId(user.branch_id),
        user_id: UserId(user.id),
        role: user.role,
        name: user.name.clone(),
        session_version: sv,
        exp: 0,
        iat: 0,
    }
}

pub async fn refresh(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let id_token = r
        .str("id_token")
        .ok_or_else(|| AppError::unauthorized("Sesion expirada o no valida."))?;
    let verifier_claims = match &s.mode {
        Mode::Local(signer) => signer.verify(&id_token, REFRESH_WINDOW_SECS)?,
        Mode::Cognito { verifier, .. } => verifier.verify(&id_token, REFRESH_WINDOW_SECS).await?,
    };
    // La sesión debe seguir vigente (no hubo login en otro dispositivo ni logout).
    let current = s
        .sessions
        .current(verifier_claims.tenant_id, verifier_claims.user_id)
        .await?;
    if current != verifier_claims.session_version {
        return Err(AppError::session_revoked());
    }
    if !verifier_claims.tenant_id.is_platform() {
        let e = s
            .directory
            .by_id(verifier_claims.tenant_id)
            .await?
            .ok_or_else(AppError::tenant_inactive)?;
        if !e.is_operational() {
            return Err(AppError::tenant_inactive());
        }
    }
    let ctx = TenantCtx::system(
        verifier_claims.tenant_id,
        verifier_claims.branch_id,
        "refresh",
    );
    let user = load_user_by_id(&s.db, &ctx, verifier_claims.user_id.0)
        .await?
        .filter(|u| u.active)
        .ok_or_else(AppError::session_revoked)?;
    match &s.mode {
        Mode::Local(signer) => {
            let t = signer.issue(&claims_for(verifier_claims.tenant_id, &user, current))?;
            Ok(login_response(&t, Some(&t), signer.ttl_secs, &user))
        }
        Mode::Cognito {
            client, client_id, ..
        } => {
            let rt = r
                .str("refresh_token")
                .ok_or_else(|| AppError::unauthorized("Sesion expirada o no valida."))?;
            let out = cognito::refresh(client, client_id, &rt, current).await?;
            Ok(login_response(
                &out.id_token,
                Some(&rt),
                out.expires_in,
                &user,
            ))
        }
    }
}

pub async fn logout(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    s.sessions.revoke(p.tenant_id, p.user_id).await?;
    if let Mode::Cognito {
        client,
        user_pool_id,
        ..
    } = &s.mode
    {
        // Revoca refresh tokens en Cognito (best effort).
        let slug = s
            .directory
            .by_id(p.tenant_id)
            .await?
            .map(|e| e.slug)
            .unwrap_or_default();
        let ctx = TenantCtx::from_principal(p);
        if let Some(u) = scoped(
            &ctx,
            "SELECT user FROM users WHERE tenant_id = :tenant AND id = ?",
        )?
        .bind(p.user_id.0)
        .fetch_one_json(s.db.pool())
        .await?
        {
            let name = format!("{slug}#{}", u["user"].as_str().unwrap_or_default());
            if let Err(e) = client
                .admin_user_global_sign_out()
                .user_pool_id(user_pool_id)
                .username(name)
                .send()
                .await
            {
                tracing::warn!(error = %e, "global sign out falló");
            }
        }
    }
    let ctx = TenantCtx::from_principal(p);
    let mut tx = s.db.begin().await?;
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::SessionRevoked,
        "user",
        p.user_id.0,
        json!({"reason": "logout"}),
    )
    .await?;
    kl_db::commit(tx).await?;
    Ok(Reply::ok(
        json!({"message": "Sesión cerrada.", "redirect": "/index.php?status=logout"}),
    ))
}

pub async fn me(_s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    Ok(Reply::ok(json!({
        "user": {"id": p.user_id.0, "name": p.name, "role": p.role.as_str(), "role_id": p.role.legacy_id()},
        "tenant_id": p.tenant_id, "branch_id": p.branch_id.0, "plan": p.plan.as_str(),
    })))
}
