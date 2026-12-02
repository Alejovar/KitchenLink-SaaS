//! Triggers de Cognito (binario `kl-auth-triggers`).
//!
//! - `TokenGeneration_*` (Pre Token Generation V2): agrega `kl_sv` al ID token. En login
//!   (`TokenGeneration_Authentication`) INCREMENTA la versión de sesión (sesión única); en
//!   refresh (`TokenGeneration_RefreshTokens`) usa la vigente y, si llega `expected_sv` en
//!   ClientMetadata, exige que coincida (VERIFICAR en la región que Cognito pase ClientMetadata
//!   a este trigger en refresh; si no, la verificación previa en `/v1/auth/refresh` cubre el caso).
//! - `UserMigration_Authentication`: primer login de un usuario del PHP. Valida la contraseña
//!   contra el hash bcrypt de `users` y crea el usuario en Cognito con sus atributos; así se
//!   migra sin pedir a nadie que cambie su contraseña.
//! - `DefineAuthChallenge_Authentication` / `CreateAuthChallenge_Authentication` /
//!   `VerifyAuthChallengeResponse_Authentication`: login facial vía CUSTOM_AUTH con nonce de un
//!   solo uso creado por `/v1/auth/face-login`.

use kl_core::{AppError, BranchId, Result, TenantId, UserId};
use kl_db::{Db, TenantCtx};
use kl_ddb::{Directory, Sessions};
use serde_json::{Value, json};

pub struct TriggerState {
    pub db: Db,
    pub sessions: Sessions,
    pub directory: Directory,
}

fn attr<'a>(ev: &'a Value, k: &str) -> Option<&'a str> {
    ev.pointer(&format!("/request/userAttributes/{}", k.replace('/', "~1")))
        .and_then(|v| v.as_str())
}

pub async fn handle(st: &TriggerState, mut ev: Value) -> Result<Value> {
    let source = ev["triggerSource"].as_str().unwrap_or_default().to_string();
    tracing::info!(source = %source, "trigger de Cognito");
    if source.starts_with("TokenGeneration_") {
        let tenant: TenantId = attr(&ev, "custom:tenant_id")
            .ok_or_else(|| AppError::internal("sin tenant"))?
            .parse()?;
        let user = UserId(
            attr(&ev, "custom:legacy_user_id")
                .and_then(|u| u.parse().ok())
                .ok_or_else(|| AppError::internal("sin user"))?,
        );
        let sv = if source == "TokenGeneration_RefreshTokens" {
            let current = st.sessions.current(tenant, user).await?;
            if let Some(exp) = ev
                .pointer("/request/clientMetadata/expected_sv")
                .and_then(|v| v.as_str())
                && exp.parse::<i64>().ok() != Some(current)
            {
                return Err(AppError::session_revoked());
            }
            current
        } else {
            st.sessions.bump(tenant, user).await?
        };
        ev["response"] = json!({"claimsAndScopeOverrideDetails": {
            "idTokenGeneration": {"claimsToAddOrOverride": {"kl_sv": sv.to_string()}},
            "accessTokenGeneration": {"claimsToAddOrOverride": {"kl_sv": sv.to_string()}}
        }});
        return Ok(ev);
    }
    match source.as_str() {
        "UserMigration_Authentication" => {
            let username = ev["userName"].as_str().unwrap_or_default().to_string();
            let password = ev
                .pointer("/request/password")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let (slug, user) = username
                .split_once('#')
                .ok_or_else(|| AppError::unauthorized("usuario inválido"))?;
            let entry = st
                .directory
                .by_slug(slug)
                .await?
                .filter(|e| e.is_operational())
                .ok_or_else(|| AppError::unauthorized("tenant"))?;
            let ctx = TenantCtx::system(entry.tenant_id, BranchId(1), "cognito user migration");
            let row = crate::load_user(&st.db, &ctx, user)
                .await?
                .ok_or_else(|| AppError::unauthorized("usuario"))?;
            let h = row.password_hash.clone();
            let ok =
                tokio::task::spawn_blocking(move || bcrypt::verify(password, &h).unwrap_or(false))
                    .await
                    .map_err(|e| AppError::internal(e.to_string()))?;
            if !ok || !row.active {
                // Cognito traduce el error en NotAuthorizedException.
                return Err(AppError::unauthorized("Usuario o contraseña incorrectos."));
            }
            ev["response"] = json!({
                "userAttributes": {
                    "custom:tenant_id": entry.tenant_id.to_string(),
                    "custom:branch_id": row.branch_id.to_string(),
                    "custom:role": row.role.as_str(),
                    "custom:legacy_user_id": row.id.to_string(),
                    "name": row.name,
                },
                "finalUserStatus": "CONFIRMED",
                "messageAction": "SUPPRESS",
            });
            Ok(ev)
        }
        "DefineAuthChallenge_Authentication" => {
            let session = ev
                .pointer("/request/session")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let last_ok = session
                .last()
                .and_then(|c| c["challengeResult"].as_bool())
                .unwrap_or(false);
            ev["response"] = if session.is_empty() {
                json!({"challengeName": "CUSTOM_CHALLENGE", "issueTokens": false, "failAuthentication": false})
            } else if last_ok && session.len() == 1 {
                json!({"issueTokens": true, "failAuthentication": false})
            } else {
                json!({"issueTokens": false, "failAuthentication": true})
            };
            Ok(ev)
        }
        "CreateAuthChallenge_Authentication" => {
            ev["response"] = json!({"publicChallengeParameters": {"type": "kl-face"}, "privateChallengeParameters": {}, "challengeMetadata": "KL_FACE"});
            Ok(ev)
        }
        "VerifyAuthChallengeResponse_Authentication" => {
            let username = ev["userName"].as_str().unwrap_or_default().to_string();
            let answer = ev
                .pointer("/request/challengeAnswer")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let ok =
                !answer.is_empty() && st.sessions.consume_face_nonce(&username, &answer).await?;
            ev["response"] = json!({"answerCorrect": ok});
            Ok(ev)
        }
        other => {
            tracing::warn!(
                source = other,
                "trigger no manejado; se devuelve el evento sin cambios"
            );
            Ok(ev)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn attr_paths_with_colons() {
        let ev = json!({"request": {"userAttributes": {"custom:tenant_id": "x"}}});
        assert_eq!(super::attr(&ev, "custom:tenant_id"), Some("x"));
    }
}
