//! Login facial con segundo factor (PIN).
//!
//! Reemplaza el inicio facial anterior, que creaba sesión para CUALQUIER `user_id` recibido (bypass
//! total de autenticación). Ahora: descriptor → identificación en servidor contra plantillas
//! cifradas del tenant → PIN del empleado (bcrypt) → reglas comunes → sesión.

use crate::{
    AppState, Mode, generic_login_error, load_user_by_id, login_response, on_login_success,
    post_auth_checks, record_failure, tenant_by_slug,
};
use kl_biometric::store::FaceStore;
use kl_biometric::{Descriptor, MatchResult};
use kl_core::{AppError, BranchId, Result, UserId};
use kl_db::audit::AuditAction;
use kl_db::{TenantCtx, scoped};
use kl_http::{Reply, Req};
use std::sync::Arc;

/// Envoltura para compartir el almacén entre `auth` y `attendance`.
pub struct FaceIdentifier {
    pub store: FaceStore,
}

pub async fn face_login(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let face = s
        .face
        .as_ref()
        .ok_or_else(|| AppError::forbidden("El login facial no está habilitado."))?;
    let tenant = r.str("tenant").unwrap_or_default();
    let pin = r.str("pin").unwrap_or_default();
    let ip = r.source_ip.clone().unwrap_or_default();
    let probe = Descriptor::many_from_request(
        r.field("descriptors"),
        r.field("descriptor"),
        kl_biometric::MAX_FRAMES,
    )?;
    if pin.len() < 4 || pin.len() > 12 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::bad_request("PIN inválido."));
    }
    let entry = tenant_by_slug(&s.directory, &tenant).await?;
    if !entry.plan.limits().facial_attendance {
        return Err(AppError::plan_limit(
            "Tu plan no incluye reconocimiento facial.",
        ));
    }
    let branch = r.int("branch_id").unwrap_or(1) as i32;
    let ctx = TenantCtx::system(entry.tenant_id, BranchId(branch), "face-login");
    let attempt_key = format!("face:{ip}");

    let user_id = match face.store.identify_frames(&ctx, &probe).await? {
        MatchResult::Match { user_id, distance } => {
            tracing::info!(user_id, distance, "rostro identificado");
            user_id
        }
        MatchResult::Ambiguous => {
            return Err(AppError::unauthorized(
                "No se pudo distinguir el rostro. Usa usuario y contraseña.",
            ));
        }
        MatchResult::NoMatch => {
            record_failure(&s.db, &ctx, &attempt_key, &ip).await?;
            return Err(AppError::unauthorized("Rostro no reconocido."));
        }
    };
    let user = load_user_by_id(&s.db, &ctx, user_id)
        .await?
        .ok_or_else(generic_login_error)?;
    let pin_ok = match user.pin_hash.clone() {
        Some(h) => tokio::task::spawn_blocking(move || bcrypt::verify(pin, &h).unwrap_or(false))
            .await
            .map_err(|e| AppError::internal(e.to_string()))?,
        None => {
            return Err(AppError::forbidden(
                "El usuario no tiene PIN configurado. Pide al gerente que lo asigne.",
            ));
        }
    };
    if !pin_ok {
        record_failure(&s.db, &ctx, &attempt_key, &ip).await?;
        return Err(generic_login_error());
    }
    post_auth_checks(&s.db, &ctx, &user).await?;

    match &s.mode {
        Mode::Local(signer) => {
            let sv = s.sessions.bump(entry.tenant_id, UserId(user.id)).await?;
            let token = signer.issue(&crate::claims_for(entry.tenant_id, &user, sv))?;
            on_login_success(&s, &ctx, &user, &attempt_key, &ip, AuditAction::FacialLogin).await?;
            Ok(login_response(&token, Some(&token), signer.ttl_secs, &user))
        }
        Mode::Cognito {
            client,
            client_id,
            user_pool_id,
            ..
        } => {
            let username = scoped(
                &ctx,
                "SELECT user FROM users WHERE tenant_id = :tenant AND id = ?",
            )?
            .bind(user.id)
            .fetch_one_json(s.db.pool())
            .await?
            .and_then(|u| u["user"].as_str().map(str::to_string))
            .ok_or_else(generic_login_error)?;
            let cognito_user = format!("{}#{}", entry.slug, username);
            let nonce = uuid::Uuid::new_v4().to_string();
            s.sessions.put_face_nonce(&cognito_user, &nonce, 60).await?;
            let out = crate::cognito::custom_auth_with_nonce(
                client,
                user_pool_id,
                client_id,
                &cognito_user,
                &nonce,
            )
            .await?;
            on_login_success(&s, &ctx, &user, &attempt_key, &ip, AuditAction::FacialLogin).await?;
            Ok(login_response(
                &out.id_token,
                out.refresh_token.as_deref(),
                out.expires_in,
                &user,
            ))
        }
    }
}
