//! Llamadas a Cognito (solo modo AWS).

use aws_sdk_cognitoidentityprovider::Client;
use aws_sdk_cognitoidentityprovider::types::AuthFlowType;
use kl_core::{AppError, Result};

pub struct Tokens {
    pub id_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: i64,
}

fn map_err<E: std::fmt::Display + aws_sdk_cognitoidentityprovider::error::ProvideErrorMetadata>(
    e: E,
) -> AppError {
    match e.code() {
        Some("NotAuthorizedException")
        | Some("UserNotFoundException")
        | Some("UserNotConfirmedException") => {
            AppError::unauthorized("Usuario o contraseña incorrectos.").with_internal(e.to_string())
        }
        Some("TooManyRequestsException") | Some("LimitExceededException") => {
            AppError::too_many_requests()
        }
        _ => AppError::internal(format!("cognito: {e}")),
    }
}

pub async fn password_auth(
    c: &Client,
    client_id: &str,
    username: &str,
    password: &str,
) -> Result<Tokens> {
    let out = c
        .initiate_auth()
        .auth_flow(AuthFlowType::UserPasswordAuth)
        .client_id(client_id)
        .auth_parameters("USERNAME", username)
        .auth_parameters("PASSWORD", password)
        .client_metadata("kl_action", "login")
        .send()
        .await
        .map_err(|e| map_err(e.into_service_error()))?;
    let r = out.authentication_result().ok_or_else(|| {
        // Retos (NEW_PASSWORD_REQUIRED, etc.) no soportados en el flujo del TPV.
        AppError::unauthorized("Se requiere completar el registro de la cuenta.")
            .with_internal(format!("challenge {:?}", out.challenge_name()))
    })?;
    Ok(Tokens {
        id_token: r.id_token().unwrap_or_default().to_string(),
        refresh_token: r.refresh_token().map(str::to_string),
        expires_in: r.expires_in() as i64,
    })
}

pub async fn refresh(
    c: &Client,
    client_id: &str,
    refresh_token: &str,
    expected_sv: i64,
) -> Result<Tokens> {
    let out = c
        .initiate_auth()
        .auth_flow(AuthFlowType::RefreshTokenAuth)
        .client_id(client_id)
        .auth_parameters("REFRESH_TOKEN", refresh_token)
        .client_metadata("kl_action", "refresh")
        .client_metadata("expected_sv", expected_sv.to_string())
        .send()
        .await
        .map_err(|e| map_err(e.into_service_error()))?;
    let r = out
        .authentication_result()
        .ok_or_else(AppError::session_revoked)?;
    Ok(Tokens {
        id_token: r.id_token().unwrap_or_default().to_string(),
        refresh_token: None,
        expires_in: r.expires_in() as i64,
    })
}

/// Login facial: CUSTOM_AUTH cuyo reto se responde con un nonce de un solo uso que solo este
/// servicio puede crear (tras validar rostro + PIN). VerifyAuthChallenge lo consume.
pub async fn custom_auth_with_nonce(
    c: &Client,
    user_pool_id: &str,
    client_id: &str,
    username: &str,
    nonce: &str,
) -> Result<Tokens> {
    let start = c
        .admin_initiate_auth()
        .user_pool_id(user_pool_id)
        .client_id(client_id)
        .auth_flow(AuthFlowType::CustomAuth)
        .auth_parameters("USERNAME", username)
        .client_metadata("kl_action", "login")
        .send()
        .await
        .map_err(|e| map_err(e.into_service_error()))?;
    let session = start
        .session()
        .ok_or_else(|| AppError::internal("CUSTOM_AUTH sin sesión"))?;
    let out = c
        .admin_respond_to_auth_challenge()
        .user_pool_id(user_pool_id)
        .client_id(client_id)
        .challenge_name(aws_sdk_cognitoidentityprovider::types::ChallengeNameType::CustomChallenge)
        .session(session)
        .challenge_responses("USERNAME", username)
        .challenge_responses("ANSWER", nonce)
        .client_metadata("kl_action", "login")
        .send()
        .await
        .map_err(|e| map_err(e.into_service_error()))?;
    let r = out
        .authentication_result()
        .ok_or_else(|| AppError::unauthorized("No se pudo validar el rostro."))?;
    Ok(Tokens {
        id_token: r.id_token().unwrap_or_default().to_string(),
        refresh_token: r.refresh_token().map(str::to_string),
        expires_in: r.expires_in() as i64,
    })
}
