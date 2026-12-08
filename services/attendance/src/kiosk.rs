//! Checador sin sesión de usuario (pantalla de login de la tablet del restaurante). ADR-0022.
//!
//! - **Manual** (`POST /v1/attendance/kiosk/record`): público. El empleado se identifica con su
//!   usuario y contraseña; el restaurante sale del subdominio (`tenant`). Límite de intentos por IP
//!   y por usuario; si el contador falla se niega.
//! - **Facial** (`POST /v1/attendance/kiosk/face`): solo con token de kiosco (`X-Kiosk-Token`), que
//!   un gerente emite para un dispositivo concreto. Sin token no hay identificación facial anónima
//!   (evita que alguien en internet use el API para saber de quién es un rostro).
//! - Gestión: el gerente activa el dispositivo y puede revocar todos los kioscos del restaurante.

use crate::{AppState, frames, identify_and_record, kind, record};
use kl_authz::Permission;
use kl_core::{AppError, BranchId, Result};
use kl_db::{TenantCtx, scoped};
use kl_ddb::{Directory, Kiosks, RateLimiter};
use kl_http::{Reply, Req};
use serde_json::json;
use std::sync::Arc;

/// Vigencia del token de un dispositivo kiosco.
pub const KIOSK_TTL_SECS: i64 = 90 * 86_400;

pub struct KioskDeps {
    pub directory: Arc<Directory>,
    pub kiosks: Kiosks,
    pub limiter: RateLimiter,
}

fn deps(s: &AppState) -> Result<&KioskDeps> {
    s.kiosk
        .as_ref()
        .ok_or_else(|| AppError::internal("modo kiosco no configurado"))
}

fn client_ip(r: &Req) -> String {
    r.headers
        .get("cloudfront-viewer-address")
        .and_then(|v| {
            v.rsplit_once(':')
                .map(|(ip, _)| ip.trim_matches(['[', ']']).to_string())
        })
        .or_else(|| r.source_ip.clone())
        .unwrap_or_else(|| "unknown".into())
}

fn token(r: &Req) -> Option<String> {
    r.headers
        .get("x-kiosk-token")
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Gerente: convierte este dispositivo en checador. El token se devuelve una sola vez.
pub async fn activate(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::FaceEnroll)?;
    if !p.plan.limits().facial_attendance {
        return Err(AppError::plan_limit(
            "Tu plan no incluye reconocimiento facial. El registro manual funciona sin activar el modo kiosco.",
        ));
    }
    let label: String = r
        .str("label")
        .unwrap_or_else(|| "Checador".into())
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let d = deps(&s)?;
    let token = d
        .kiosks
        .activate(
            p.tenant_id,
            p.branch_id.0 as i64,
            p.user_id.0,
            &label,
            KIOSK_TTL_SECS,
        )
        .await?;
    tracing::info!(tenant = %p.tenant_id, by = p.user_id.0, "kiosco activado");
    Ok(Reply::ok(json!({
        "token": token, "label": label, "expires_in_days": KIOSK_TTL_SECS / 86_400,
    }))
    .status(201))
}

/// Gerente: invalida todos los kioscos del restaurante.
pub async fn revoke_all(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::FaceEnroll)?;
    deps(&s)?.kiosks.revoke_all(p.tenant_id).await?;
    tracing::info!(tenant = %p.tenant_id, by = p.user_id.0, "kioscos revocados");
    Ok(Reply::message(
        "Se desactivaron todos los checadores del restaurante.",
    ))
}

/// Público con token: ¿este dispositivo sigue autorizado?
pub async fn status(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let d = deps(&s)?;
    let dev = match token(&r) {
        Some(t) => d.kiosks.resolve(&t).await?,
        None => None,
    };
    Ok(Reply::ok(match dev {
        Some(k) => json!({"active": true, "label": k.label}),
        None => json!({"active": false}),
    })
    .header("cache-control", "no-store"))
}

/// Público con token: el propio dispositivo deja de ser kiosco.
pub async fn deactivate(s: Arc<AppState>, r: Req) -> Result<Reply> {
    if let Some(t) = token(&r) {
        deps(&s)?.kiosks.deactivate(&t).await?;
    }
    Ok(Reply::message("ok"))
}

/// Público con token de kiosco: identificación facial y registro.
pub async fn face(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let d = deps(&s)?;
    let Some(t) = token(&r) else {
        return Err(AppError::unauthorized(
            "Este dispositivo no está activado como checador.",
        ));
    };
    d.limiter
        .hit(&format!("KIOSKFACE#{}", kl_ddb::kiosk_hash(&t)), 60, 30)
        .await?;
    let Some(dev) = d.kiosks.resolve(&t).await? else {
        return Err(AppError::unauthorized(
            "Este dispositivo ya no está activado como checador. Pide al gerente que lo active de nuevo.",
        ));
    };
    let entry = d
        .directory
        .by_id(dev.tenant_id)
        .await?
        .filter(|e| e.is_operational())
        .ok_or_else(|| AppError::forbidden("El restaurante no está activo."))?;
    if !entry.plan.limits().facial_attendance {
        return Err(AppError::plan_limit(
            "Tu plan no incluye reconocimiento facial.",
        ));
    }
    let ctx = TenantCtx::system(
        dev.tenant_id,
        BranchId(dev.branch_id as i32),
        "checador en modo kiosco",
    );
    let probe = frames(&r)?;
    identify_and_record(
        &s,
        &ctx,
        &probe,
        &kind(&r),
        &r.str("comment").unwrap_or_default(),
    )
    .await
}

/// Público: registro manual con usuario y contraseña del empleado.
pub async fn record_manual(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let d = deps(&s)?;
    let slug = r
        .str("tenant")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let username = r.str("username").unwrap_or_default().trim().to_string();
    let password = r.str("password").unwrap_or_default();
    if slug.is_empty() || username.is_empty() || password.is_empty() || username.len() > 60 {
        return Err(AppError::bad_request("Usuario y contraseña requeridos"));
    }
    d.limiter
        .hit(&format!("ATTMAN#IP#{}", client_ip(&r)), 600, 30)
        .await?;
    d.limiter
        .hit(&format!("ATTMAN#USER#{slug}#{username}"), 600, 10)
        .await?;
    let entry = d
        .directory
        .by_slug(&slug)
        .await?
        .filter(|e| e.is_operational())
        .ok_or_else(|| AppError::unauthorized("Usuario o contraseña incorrectos."))?;
    if entry.tenant_id.is_platform() {
        return Err(AppError::unauthorized("Usuario o contraseña incorrectos."));
    }
    let lookup = TenantCtx::system(entry.tenant_id, BranchId(1), "checador manual");
    let row = scoped(
        &lookup,
        "SELECT id, branch_id, password, name, status FROM users WHERE tenant_id = :tenant AND user = ?",
    )?
    .bind(username.as_str())
    .fetch_one_json(s.db.pool())
    .await?;
    let ok = match &row {
        Some(u) => {
            let h = u["password"].as_str().unwrap_or_default().to_string();
            tokio::task::spawn_blocking(move || bcrypt::verify(password, &h).unwrap_or(false))
                .await
                .map_err(|e| AppError::internal(e.to_string()))?
        }
        None => false,
    };
    let Some(u) = row.filter(|_| ok) else {
        return Err(AppError::unauthorized("Usuario o contraseña incorrectos."));
    };
    if u["status"].as_str() != Some("ACTIVO") {
        return Err(AppError::forbidden("Cuenta desactivada"));
    }
    let branch = u["branch_id"].as_i64().unwrap_or(1) as i32;
    let ctx = TenantCtx::system(entry.tenant_id, BranchId(branch), "checador manual");
    record(
        &s,
        &ctx,
        u["id"].as_i64().unwrap_or(0),
        u["name"].as_str().unwrap_or_default(),
        &kind(&r),
        "MANUAL",
        &r.str("comment").unwrap_or_default(),
    )
    .await
}
