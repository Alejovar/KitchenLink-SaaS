//! Administración de usuarios del restaurante (gerente). Alias `manager/users/*.php`.
//!
//! En AWS cada usuario existe también en Cognito (`{slug}#{usuario}`) con sus atributos de tenant
//! y rol; aquí se mantienen sincronizados. En local solo se usa la tabla `users`.

use crate::{AppState, Mode};
use kl_authz::Permission;
use kl_core::plan::LimitedResource;
use kl_core::{AppError, Result, Role, UserId};
use kl_db::audit::{self, AuditAction};
use kl_db::{PlatformQuery, PlatformToken, TenantCtx, scoped};
use kl_http::{Reply, Req};
use serde_json::json;
use std::sync::Arc;

/// Días que se conserva la plantilla biométrica tras la baja (a validar por el abogado).
pub const BIOMETRIC_RETENTION_DAYS: i64 = 30;

fn manager(r: &Req) -> Result<(&kl_authz::Principal, TenantCtx)> {
    let p = r.principal()?;
    p.require(Permission::UsersManage)
        .map_err(|_| AppError::forbidden("No autorizado"))?;
    Ok((p, TenantCtx::from_principal(p)))
}

pub fn valid_username(u: &str) -> bool {
    (3..=25).contains(&u.len())
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

pub fn valid_password(p: &str) -> bool {
    p.chars().count() >= 8 && p.chars().count() <= 128
}

pub async fn list(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = manager(&r)?;
    let rows = scoped(&ctx,
        "SELECT u.id, u.name, u.user, u.rol_id, u.status, r.rol_name, \
                IF(EXISTS(SELECT 1 FROM face_templates f WHERE f.tenant_id = :tenant AND f.user_id = u.id), 1, 0) AS has_face, \
                IF(u.pin_hash IS NULL, 0, 1) AS has_pin \
         FROM users u LEFT JOIN roles r ON u.rol_id = r.id WHERE u.tenant_id = :tenant ORDER BY u.id ASC")?
        .fetch_json(s.db.pool()).await?;
    Ok(Reply::ok(json!({"users": rows})))
}

pub async fn roles(s: Arc<AppState>, r: Req) -> Result<Reply> {
    manager(&r)?;
    let t = PlatformToken::system("catálogo de roles (solo lectura)");
    let rows = PlatformQuery::new(&t, "SELECT id, rol_name FROM roles ORDER BY id ASC")
        .fetch_json(s.db.pool())
        .await?;
    Ok(Reply::ok(json!({"roles": rows})))
}

pub async fn save(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = manager(&r)?;
    let name = r.str("name").unwrap_or_default().trim().to_string();
    let user = r.str("user").unwrap_or_default().trim().to_string();
    let role_id = r.int("role_id").unwrap_or(0) as i32;
    let password = r.str("password").unwrap_or_default();
    if name.is_empty() || user.is_empty() || role_id == 0 {
        return Err(AppError::bad_request("Faltan datos obligatorios"));
    }
    if name.chars().count() > 255 || !valid_username(&user) {
        return Err(AppError::bad_request(
            "Usuario inválido (3–25 caracteres: letras, números, punto, guion).",
        ));
    }
    let role =
        Role::from_legacy_id(role_id).ok_or_else(|| AppError::bad_request("Rol inválido."))?;
    // El superadmin solo existe en el tenant de plataforma: un gerente no puede asignarlo.
    if role == Role::SuperAdmin {
        return Err(AppError::forbidden("Rol inválido."));
    }
    let slug = s
        .directory
        .by_id(p.tenant_id)
        .await?
        .map(|e| e.slug)
        .unwrap_or_default();

    let mut tx = s.db.begin().await?;
    let id = match r.int("id").filter(|i| *i > 0) {
        Some(id) => {
            let dup = scoped(
                &ctx,
                "SELECT id FROM users WHERE tenant_id = :tenant AND user = ? AND id != ?",
            )?
            .bind(user.as_str())
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            if dup.is_some() {
                return Err(AppError::conflict(
                    "DUPLICATE",
                    format!("El nombre de usuario '{user}' ya está en uso."),
                ));
            }
            if !password.is_empty() {
                if !valid_password(&password) {
                    return Err(AppError::bad_request(
                        "La contraseña debe tener al menos 8 caracteres.",
                    ));
                }
                let pw = password.clone();
                let hash = tokio::task::spawn_blocking(move || bcrypt::hash(pw, 10))
                    .await
                    .map_err(|e| AppError::internal(e.to_string()))?
                    .map_err(|e| AppError::internal(e.to_string()))?;
                scoped(&ctx, "UPDATE users SET name = ?, user = ?, rol_id = ?, password = ? WHERE tenant_id = :tenant AND id = ?")?
                    .bind(name.as_str()).bind(user.as_str()).bind(role_id).bind(hash).bind(id).execute(&mut *tx).await?;
            } else {
                scoped(&ctx, "UPDATE users SET name = ?, user = ?, rol_id = ? WHERE tenant_id = :tenant AND id = ?")?
                    .bind(name.as_str()).bind(user.as_str()).bind(role_id).bind(id).execute(&mut *tx).await?;
            }
            // Un cambio de rol invalida las sesiones (el token trae el rol anterior).
            s.sessions.revoke(p.tenant_id, UserId(id)).await?;
            audit::record(
                &mut tx,
                &ctx,
                Some(p.user_id),
                AuditAction::UserUpdated,
                "user",
                id,
                json!({"role": role.as_str()}),
            )
            .await?;
            id
        }
        None => {
            if password.is_empty() {
                return Err(AppError::bad_request("La contraseña es obligatoria."));
            }
            if !valid_password(&password) {
                return Err(AppError::bad_request(
                    "La contraseña debe tener al menos 8 caracteres.",
                ));
            }
            let count = scoped(
                &ctx,
                "SELECT COUNT(*) AS n FROM users WHERE tenant_id = :tenant AND status = 'ACTIVO'",
            )?
            .fetch_one_json(&mut *tx)
            .await?
            .and_then(|r| r["n"].as_i64())
            .unwrap_or(0);
            p.plan
                .limits()
                .check(LimitedResource::Users, count as u32)?;
            let dup = scoped(
                &ctx,
                "SELECT id FROM users WHERE tenant_id = :tenant AND user = ?",
            )?
            .bind(user.as_str())
            .fetch_optional(&mut *tx)
            .await?;
            if dup.is_some() {
                return Err(AppError::conflict(
                    "DUPLICATE",
                    format!("El usuario '{user}' ya existe."),
                ));
            }
            let pw = password.clone();
            let hash = tokio::task::spawn_blocking(move || bcrypt::hash(pw, 10))
                .await
                .map_err(|e| AppError::internal(e.to_string()))?
                .map_err(|e| AppError::internal(e.to_string()))?;
            let (_, id) = scoped(&ctx, "INSERT INTO users (tenant_id, branch_id, name, user, password, rol_id) VALUES (:tenant, :branch, ?, ?, ?, ?)")?
                .bind(name.as_str()).bind(user.as_str()).bind(hash).bind(role_id).execute(&mut *tx).await?;
            audit::record(
                &mut tx,
                &ctx,
                Some(p.user_id),
                AuditAction::UserCreated,
                "user",
                id,
                json!({"role": role.as_str()}),
            )
            .await?;
            id as i64
        }
    };
    // Cognito primero, commit después: si Cognito falla, no queda el usuario a medias en la BD.
    if let Mode::Cognito {
        client,
        user_pool_id,
        ..
    } = &s.mode
    {
        crate::cognito_users::upsert(
            client,
            user_pool_id,
            &format!("{slug}#{user}"),
            &p.tenant_id.to_string(),
            p.branch_id.0,
            role,
            id,
            &name,
            (!password.is_empty()).then_some(password.as_str()),
        )
        .await?;
    }
    kl_db::commit(tx).await?;
    Ok(Reply::ok(json!({"id": id})))
}

pub async fn toggle_status(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = manager(&r)?;
    let id = r.int("id").filter(|i| *i > 0);
    let status = r.str("status").unwrap_or_default();
    let (Some(id), true) = (id, status == "ACTIVO" || status == "INACTIVO") else {
        return Err(AppError::bad_request("Datos inválidos"));
    };
    if id == p.user_id.0 && status == "INACTIVO" {
        return Err(AppError::bad_request(
            "No puedes desactivar tu propia cuenta.",
        ));
    }
    let mut tx = s.db.begin().await?;
    let u = scoped(
        &ctx,
        "SELECT user FROM users WHERE tenant_id = :tenant AND id = ? FOR UPDATE",
    )?
    .bind(id)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("Error al actualizar estado."))?;
    scoped(
        &ctx,
        "UPDATE users SET status = ? WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(status.as_str())
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if status == "INACTIVO" {
        s.sessions.revoke(p.tenant_id, UserId(id)).await?;
        // Retención biométrica: la plantilla se borra N días después de la baja (job de purga).
        scoped(&ctx, "UPDATE face_templates SET expires_at = UTC_TIMESTAMP() + INTERVAL ? DAY WHERE tenant_id = :tenant AND user_id = ?")?
            .bind(BIOMETRIC_RETENTION_DAYS).bind(id).execute(&mut *tx).await?;
    } else {
        scoped(
            &ctx,
            "UPDATE face_templates SET expires_at = NULL WHERE tenant_id = :tenant AND user_id = ?",
        )?
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::UserStatusChanged,
        "user",
        id,
        json!({"status": status}),
    )
    .await?;
    if let Mode::Cognito {
        client,
        user_pool_id,
        ..
    } = &s.mode
    {
        let slug = s
            .directory
            .by_id(p.tenant_id)
            .await?
            .map(|e| e.slug)
            .unwrap_or_default();
        crate::cognito_users::set_enabled(
            client,
            user_pool_id,
            &format!("{slug}#{}", u["user"].as_str().unwrap_or_default()),
            status == "ACTIVO",
        )
        .await?;
    }
    kl_db::commit(tx).await?;
    Ok(Reply::ok(json!({})))
}

/// PIN de 4–8 dígitos (segundo factor del login facial y autorización de gerente).
pub async fn set_pin(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = TenantCtx::from_principal(p);
    let id = r
        .int("user_id")
        .filter(|i| *i > 0)
        .ok_or_else(|| AppError::bad_request("Usuario inválido."))?;
    // El gerente asigna a cualquiera; cada quien puede cambiar el suyo.
    if !(p.can(Permission::UsersManage) || p.user_id.0 == id) {
        return Err(AppError::forbidden("No autorizado"));
    }
    let pin = r.str("pin").unwrap_or_default();
    if !(4..=8).contains(&pin.len()) || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::bad_request("El PIN debe tener de 4 a 8 dígitos."));
    }
    let hash = tokio::task::spawn_blocking(move || bcrypt::hash(pin, 10))
        .await
        .map_err(|e| AppError::internal(e.to_string()))?
        .map_err(|e| AppError::internal(e.to_string()))?;
    let mut tx = s.db.begin().await?;
    let (n, _) = scoped(
        &ctx,
        "UPDATE users SET pin_hash = ? WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(hash)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if n == 0 {
        return Err(AppError::not_found("Usuario no encontrado."));
    }
    audit::record(
        &mut tx,
        &ctx,
        Some(p.user_id),
        AuditAction::UserUpdated,
        "user",
        id,
        json!({"pin": "changed"}),
    )
    .await?;
    kl_db::commit(tx).await?;
    Ok(Reply::message("PIN actualizado."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_and_password_rules() {
        assert!(valid_username("mesero.1"));
        assert!(!valid_username("ab"));
        assert!(!valid_username("con espacio"));
        assert!(
            !valid_username("x#y"),
            "# es el separador tenant#usuario en Cognito"
        );
        assert!(valid_password("12345678") && !valid_password("1234567"));
    }
}
