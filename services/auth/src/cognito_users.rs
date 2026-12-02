//! Sincronización de usuarios con Cognito (modo AWS).

use aws_sdk_cognitoidentityprovider::Client;
use aws_sdk_cognitoidentityprovider::types::{AttributeType, MessageActionType};
use kl_core::{AppError, Result, Role};

fn attr(name: &str, value: impl Into<String>) -> AttributeType {
    AttributeType::builder()
        .name(name)
        .value(value)
        .build()
        .expect("atributo válido")
}

fn err<E: std::fmt::Display>(e: E) -> AppError {
    AppError::internal(format!("cognito: {e}"))
}

/// Crea o actualiza el usuario en Cognito con sus atributos; fija contraseña si se da.
#[allow(clippy::too_many_arguments)]
pub async fn upsert(
    c: &Client,
    pool: &str,
    username: &str,
    tenant_id: &str,
    branch_id: i32,
    role: Role,
    legacy_user_id: i64,
    name: &str,
    password: Option<&str>,
) -> Result<()> {
    let attrs = vec![
        attr("custom:tenant_id", tenant_id),
        attr("custom:branch_id", branch_id.to_string()),
        attr("custom:role", role.as_str()),
        attr("custom:legacy_user_id", legacy_user_id.to_string()),
        attr("name", name),
    ];
    let exists = c
        .admin_get_user()
        .user_pool_id(pool)
        .username(username)
        .send()
        .await
        .is_ok();
    if exists {
        c.admin_update_user_attributes()
            .user_pool_id(pool)
            .username(username)
            .set_user_attributes(Some(attrs))
            .send()
            .await
            .map_err(err)?;
    } else {
        c.admin_create_user()
            .user_pool_id(pool)
            .username(username)
            .set_user_attributes(Some(attrs))
            .message_action(MessageActionType::Suppress)
            .send()
            .await
            .map_err(err)?;
    }
    if let Some(pw) = password {
        c.admin_set_user_password()
            .user_pool_id(pool)
            .username(username)
            .password(pw)
            .permanent(true)
            .send()
            .await
            .map_err(err)?;
    }
    Ok(())
}

pub async fn set_enabled(c: &Client, pool: &str, username: &str, enabled: bool) -> Result<()> {
    if enabled {
        c.admin_enable_user()
            .user_pool_id(pool)
            .username(username)
            .send()
            .await
            .map_err(err)?;
    } else {
        c.admin_disable_user()
            .user_pool_id(pool)
            .username(username)
            .send()
            .await
            .map_err(err)?;
        let _ = c
            .admin_user_global_sign_out()
            .user_pool_id(pool)
            .username(username)
            .send()
            .await;
    }
    Ok(())
}
