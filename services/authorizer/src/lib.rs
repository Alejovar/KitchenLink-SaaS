//! Lambda authorizer.
//!
//! Atiende dos formatos:
//! - **HTTP API (payload 2.0, respuesta simple)**: token en `Authorization: Bearer`.
//!   Respuesta `{"isAuthorized": bool, "context": {...}}`.
//! - **WebSocket `$connect` (REQUEST)**: token en `?token=` (el navegador no envía headers).
//!   Respuesta política IAM con `context`.
//!
//! Pasos: verificar JWT → sesión única (`kl_sv` == versión vigente en DynamoDB) → tenant
//! operativo en el directorio → rate limit por tenant → contexto (`Principal`).
//! La caché de API Gateway (TTL configurable, 60 s por defecto) hace que la revocación de
//! sesión tarde como máximo ese TTL en surtir efecto (ADR-0004).

use async_trait::async_trait;
use kl_authz::Principal;
use kl_core::{AppError, Plan, Result, TenantId, UserId};
use kl_jwt::{SessionClaims, Verifier};
use serde_json::{Value, json};

#[async_trait]
pub trait SessionStore: Send + Sync {
    async fn current(&self, t: TenantId, u: UserId) -> Result<i64>;
}

#[async_trait]
pub trait TenantDirectory: Send + Sync {
    /// (operativo, plan, célula)
    async fn status(&self, t: TenantId) -> Result<Option<(bool, Plan, String)>>;
}

#[async_trait]
pub trait Limiter: Send + Sync {
    async fn check(&self, t: TenantId, plan: Plan) -> Result<()>;
}

#[async_trait]
impl SessionStore for kl_ddb::Sessions {
    async fn current(&self, t: TenantId, u: UserId) -> Result<i64> {
        kl_ddb::Sessions::current(self, t, u).await
    }
}

#[async_trait]
impl TenantDirectory for kl_ddb::Directory {
    async fn status(&self, t: TenantId) -> Result<Option<(bool, Plan, String)>> {
        Ok(self
            .by_id(t)
            .await?
            .map(|e| (e.is_operational(), e.plan, e.cell)))
    }
}

#[async_trait]
impl Limiter for kl_ddb::RateLimiter {
    async fn check(&self, t: TenantId, plan: Plan) -> Result<()> {
        kl_ddb::RateLimiter::check(self, t, plan).await
    }
}

/// Limitador desactivado (`KL_RATE_LIMIT=off`).
pub struct NoLimit;

#[async_trait]
impl Limiter for NoLimit {
    async fn check(&self, _: TenantId, _: Plan) -> Result<()> {
        Ok(())
    }
}

pub struct Authorizer {
    pub verifier: Verifier,
    pub sessions: Box<dyn SessionStore>,
    pub directory: Box<dyn TenantDirectory>,
    pub limiter: Box<dyn Limiter>,
}

impl Authorizer {
    /// Decide sobre un token. Devuelve el principal o el motivo del rechazo.
    pub async fn authorize(&self, token: &str) -> Result<Principal> {
        let claims: SessionClaims = self.verifier.verify(token, 0).await?;
        // Superadmin: tenant de plataforma, sin directorio ni plan.
        if claims.tenant_id.is_platform() {
            let current = self
                .sessions
                .current(claims.tenant_id, claims.user_id)
                .await?;
            if claims.session_version != current {
                return Err(AppError::session_revoked());
            }
            return Ok(claims.to_principal(Plan::Enterprise, "platform"));
        }
        let (operational, plan, cell) =
            self.directory
                .status(claims.tenant_id)
                .await?
                .ok_or_else(|| {
                    AppError::tenant_inactive().with_internal("tenant no está en el directorio")
                })?;
        if !operational {
            return Err(AppError::tenant_inactive());
        }
        let current = self
            .sessions
            .current(claims.tenant_id, claims.user_id)
            .await?;
        if claims.session_version != current {
            return Err(AppError::session_revoked());
        }
        self.limiter.check(claims.tenant_id, plan).await?;
        Ok(claims.to_principal(plan, &cell))
    }

    /// Maneja el evento crudo de API Gateway.
    pub async fn handle(&self, event: &Value) -> Value {
        let is_ws_connect = event.get("methodArn").is_some()
            || event
                .pointer("/requestContext/eventType")
                .and_then(|v| v.as_str())
                == Some("CONNECT");
        let token = if is_ws_connect {
            event
                .pointer("/queryStringParameters/token")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        } else {
            header(event, "authorization").and_then(|h| kl_jwt::bearer(&h).map(str::to_string))
        };
        let decision = match token {
            Some(t) => self.authorize(&t).await,
            None => Err(AppError::unauthorized("Sin token")),
        };
        let tenant = decision.as_ref().ok().map(|p| p.tenant_id.to_string());
        match &decision {
            Ok(p) => {
                tracing::info!(tenant_id = %p.tenant_id, user_id = p.user_id.0, ws = is_ws_connect, "autorizado")
            }
            Err(e) => tracing::warn!(error = %e, ws = is_ws_connect, "denegado"),
        }
        kl_obs::metric(
            "authorizer",
            tenant.as_deref(),
            if decision.is_ok() {
                "Authorized"
            } else {
                "Denied"
            },
            1.0,
            kl_obs::Unit::Count,
        );
        if is_ws_connect {
            ws_policy(event, decision)
        } else {
            match decision {
                Ok(p) => json!({"isAuthorized": true, "context": p.to_authorizer_context()}),
                Err(_) => json!({"isAuthorized": false}),
            }
        }
    }
}

fn header(event: &Value, name: &str) -> Option<String> {
    // Payload 2.0: headers en minúsculas; identitySource como arreglo.
    if let Some(v) = event
        .pointer(&format!("/headers/{name}"))
        .and_then(|v| v.as_str())
    {
        return Some(v.to_string());
    }
    event
        .get("identitySource")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn ws_policy(event: &Value, decision: Result<Principal>) -> Value {
    let arn = event
        .get("methodArn")
        .and_then(|v| v.as_str())
        .unwrap_or("*");
    match decision {
        Ok(p) => json!({
            "principalId": format!("{}:{}", p.tenant_id, p.user_id.0),
            "policyDocument": {"Version": "2012-10-17", "Statement": [
                {"Action": "execute-api:Invoke", "Effect": "Allow", "Resource": arn}]},
            "context": p.to_authorizer_context(),
        }),
        Err(_) => json!({
            "principalId": "denied",
            "policyDocument": {"Version": "2012-10-17", "Statement": [
                {"Action": "execute-api:Invoke", "Effect": "Deny", "Resource": arn}]},
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kl_core::{BranchId, Role};
    use kl_jwt::LocalSigner;
    use std::sync::Mutex;

    const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
    const T: &str = "aaaaaaaa-0000-4000-8000-000000000001";

    struct FakeSessions(i64);
    #[async_trait]
    impl SessionStore for FakeSessions {
        async fn current(&self, _: TenantId, _: UserId) -> Result<i64> {
            Ok(self.0)
        }
    }
    struct FakeDir(Option<(bool, Plan, String)>);
    #[async_trait]
    impl TenantDirectory for FakeDir {
        async fn status(&self, _: TenantId) -> Result<Option<(bool, Plan, String)>> {
            Ok(self.0.clone())
        }
    }
    struct CountLimit(Mutex<u32>, u32);
    #[async_trait]
    impl Limiter for CountLimit {
        async fn check(&self, _: TenantId, _: Plan) -> Result<()> {
            let mut n = self.0.lock().unwrap();
            *n += 1;
            if *n > self.1 {
                Err(AppError::too_many_requests())
            } else {
                Ok(())
            }
        }
    }

    fn token(sv: i64, tenant: &str, role: Role) -> String {
        LocalSigner::new(SECRET)
            .issue(&SessionClaims {
                sub: "s".into(),
                tenant_id: tenant.parse().unwrap(),
                branch_id: BranchId(1),
                user_id: UserId(2),
                role,
                name: "Mario".into(),
                session_version: sv,
                exp: 0,
                iat: 0,
            })
            .unwrap()
    }

    fn authz(sv: i64, dir: Option<(bool, Plan, String)>, limit: u32) -> Authorizer {
        Authorizer {
            verifier: Verifier::Local(LocalSigner::new(SECRET)),
            sessions: Box::new(FakeSessions(sv)),
            directory: Box::new(FakeDir(dir)),
            limiter: Box::new(CountLimit(Mutex::new(0), limit)),
        }
    }

    fn http_event(tok: &str) -> Value {
        json!({"version": "2.0", "type": "REQUEST", "routeArn": "arn:x", "identitySource": [format!("Bearer {tok}")],
               "headers": {"authorization": format!("Bearer {tok}")}})
    }

    #[tokio::test]
    async fn allows_valid_session_and_returns_context() {
        let a = authz(3, Some((true, Plan::Pro, "c1".into())), 10);
        let r = a.handle(&http_event(&token(3, T, Role::Waiter))).await;
        assert_eq!(r["isAuthorized"], true);
        assert_eq!(r["context"]["tenant_id"], T);
        assert_eq!(r["context"]["role"], "waiter");
        assert_eq!(r["context"]["role_id"], "2");
        assert_eq!(r["context"]["plan"], "pro");
    }

    #[tokio::test]
    async fn single_session_old_token_denied() {
        // Otro dispositivo inició sesión: la versión vigente es 4, el token trae 3.
        let a = authz(4, Some((true, Plan::Pro, "c1".into())), 10);
        let r = a.handle(&http_event(&token(3, T, Role::Waiter))).await;
        assert_eq!(r["isAuthorized"], false);
        assert_eq!(
            a.authorize(&token(3, T, Role::Waiter))
                .await
                .unwrap_err()
                .code,
            "SESSION_REVOKED"
        );
    }

    #[tokio::test]
    async fn suspended_or_unknown_tenant_denied() {
        let a = authz(3, Some((false, Plan::Pro, "c1".into())), 10);
        assert_eq!(
            a.authorize(&token(3, T, Role::Waiter))
                .await
                .unwrap_err()
                .code,
            "TENANT_INACTIVE"
        );
        let a = authz(3, None, 10);
        assert_eq!(
            a.authorize(&token(3, T, Role::Waiter))
                .await
                .unwrap_err()
                .code,
            "TENANT_INACTIVE"
        );
    }

    #[tokio::test]
    async fn rate_limited_tenant_denied() {
        let a = authz(3, Some((true, Plan::Trial, "c1".into())), 2);
        let t = token(3, T, Role::Waiter);
        assert!(a.authorize(&t).await.is_ok());
        assert!(a.authorize(&t).await.is_ok());
        assert_eq!(a.authorize(&t).await.unwrap_err().code, "RATE_LIMITED");
    }

    #[tokio::test]
    async fn missing_or_garbage_token_denied() {
        let a = authz(3, Some((true, Plan::Pro, "c1".into())), 10);
        assert_eq!(
            a.handle(&json!({"version": "2.0", "headers": {}})).await["isAuthorized"],
            false
        );
        assert_eq!(
            a.handle(&http_event("garbage")).await["isAuthorized"],
            false
        );
    }

    #[tokio::test]
    async fn websocket_connect_uses_query_token_and_iam_policy() {
        let a = authz(3, Some((true, Plan::Pro, "c1".into())), 10);
        let ev = json!({"type": "REQUEST", "methodArn": "arn:aws:execute-api:mx-central-1:1:abc/dev/$connect",
                        "queryStringParameters": {"token": token(3, T, Role::Kitchen)},
                        "requestContext": {"eventType": "CONNECT"}});
        let r = a.handle(&ev).await;
        assert_eq!(r["policyDocument"]["Statement"][0]["Effect"], "Allow");
        assert_eq!(r["context"]["role"], "kitchen");
        let mut bad = ev.clone();
        bad["queryStringParameters"]["token"] = json!(token(1, T, Role::Kitchen));
        assert_eq!(
            a.handle(&bad).await["policyDocument"]["Statement"][0]["Effect"],
            "Deny"
        );
    }

    #[tokio::test]
    async fn platform_superadmin_skips_directory() {
        let a = authz(1, None, 10);
        let p = a
            .authorize(&token(
                1,
                "00000000-0000-0000-0000-000000000000",
                Role::SuperAdmin,
            ))
            .await
            .unwrap();
        assert_eq!(p.role, Role::SuperAdmin);
    }
}
