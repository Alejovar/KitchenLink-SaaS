//! Tokens de sesión.
//!
//! - **Cognito** (AWS): ID token RS256; se valida firma con el JWKS del user pool (caché por
//!   `kid`, recarga como máximo una vez por minuto ante un `kid` desconocido), `iss`, `aud`
//!   (client id), `token_use = id` y expiración.
//! - **Local** (`KL_AUTH_MODE=local`, solo con `KL_ENV=local`): HS256 con `KL_LOCAL_JWT_SECRET`.
//!
//! Claims que usa KitchenLink: `custom:tenant_id`, `custom:branch_id`, `custom:role`,
//! `custom:legacy_user_id`, `name`, `kl_sv` (versión de sesión, ver sesión única).

use jsonwebtoken::{
    Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, decode_header, encode,
};
use kl_core::{AppError, BranchId, Plan, Result, Role, TenantId, UserId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

/// Claims normalizados.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionClaims {
    pub sub: String,
    pub tenant_id: TenantId,
    pub branch_id: BranchId,
    pub user_id: UserId,
    pub role: Role,
    pub name: String,
    pub session_version: i64,
    pub exp: i64,
    pub iat: i64,
}

impl SessionClaims {
    pub fn to_principal(&self, plan: Plan, cell: &str) -> kl_authz::Principal {
        kl_authz::Principal {
            tenant_id: self.tenant_id,
            branch_id: self.branch_id,
            user_id: self.user_id,
            role: self.role,
            session_version: self.session_version,
            plan,
            cell: cell.to_string(),
            name: self.name.clone(),
        }
    }
}

fn s(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Normaliza el payload crudo (Cognito o local) a [`SessionClaims`].
pub fn normalize(raw: &HashMap<String, Value>) -> Result<SessionClaims> {
    let get = |k: &str| raw.get(k).and_then(s);
    let bad = |k: &str| {
        AppError::unauthorized("Sesion expirada o no valida.").with_internal(format!("claim {k}"))
    };
    let role: Role = get("custom:role").ok_or_else(|| bad("role"))?.parse()?;
    let tenant_id: TenantId = get("custom:tenant_id")
        .ok_or_else(|| bad("tenant_id"))?
        .parse()?;
    let branch_id = BranchId(
        get("custom:branch_id")
            .and_then(|b| b.parse().ok())
            .unwrap_or(if role == Role::SuperAdmin { 0 } else { 1 }),
    );
    let user_id = UserId(
        get("custom:legacy_user_id")
            .and_then(|u| u.parse().ok())
            .ok_or_else(|| bad("legacy_user_id"))?,
    );
    Ok(SessionClaims {
        sub: get("sub").ok_or_else(|| bad("sub"))?,
        tenant_id,
        branch_id,
        user_id,
        role,
        name: get("name").unwrap_or_default(),
        session_version: get("kl_sv").and_then(|v| v.parse().ok()).unwrap_or(-1),
        exp: raw.get("exp").and_then(|v| v.as_i64()).unwrap_or(0),
        iat: raw.get("iat").and_then(|v| v.as_i64()).unwrap_or(0),
    })
}

/// Lee el payload SIN verificar firma. Solo para tokens recibidos directamente de Cognito por
/// TLS dentro de la misma petición (p. ej. tras InitiateAuth). Nunca para tokens de clientes.
pub fn unverified_payload(token: &str) -> Result<HashMap<String, Value>> {
    use base64::Engine;
    let part = token
        .split('.')
        .nth(1)
        .ok_or_else(|| AppError::unauthorized("token inválido"))?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(part.trim_end_matches('='))
        .map_err(|_| AppError::unauthorized("token inválido"))?;
    serde_json::from_slice(&bytes).map_err(|_| AppError::unauthorized("token inválido"))
}

#[derive(Debug, Deserialize)]
struct Jwk {
    kid: String,
    n: String,
    e: String,
    #[serde(default)]
    alg: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

/// Verificador de tokens.
pub enum Verifier {
    Cognito(CognitoVerifier),
    Local(LocalSigner),
}

impl Verifier {
    /// Según `KL_AUTH_MODE` (`cognito` por defecto, `local` solo con `KL_ENV=local`).
    pub fn from_env() -> Result<Self> {
        match std::env::var("KL_AUTH_MODE").as_deref() {
            Ok("local") => Ok(Verifier::Local(LocalSigner::from_env()?)),
            _ => Ok(Verifier::Cognito(CognitoVerifier::from_env()?)),
        }
    }

    /// Verifica firma y expiración (con `leeway_secs` de tolerancia para refresh).
    pub async fn verify(&self, token: &str, allow_expired_secs: u64) -> Result<SessionClaims> {
        match self {
            Verifier::Cognito(c) => c.verify(token, allow_expired_secs).await,
            Verifier::Local(l) => l.verify(token, allow_expired_secs),
        }
    }
}

pub struct CognitoVerifier {
    issuer: String,
    client_id: String,
    keys: RwLock<(HashMap<String, DecodingKey>, Option<Instant>)>,
    http: reqwest::Client,
}

impl CognitoVerifier {
    pub fn new(issuer: String, client_id: String) -> Self {
        Self {
            issuer,
            client_id,
            keys: RwLock::new((HashMap::new(), None)),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap_or_default(),
        }
    }

    pub fn from_env() -> Result<Self> {
        let issuer = std::env::var("KL_COGNITO_ISSUER")
            .map_err(|_| AppError::internal("falta KL_COGNITO_ISSUER"))?;
        let client = std::env::var("KL_COGNITO_CLIENT_ID")
            .map_err(|_| AppError::internal("falta KL_COGNITO_CLIENT_ID"))?;
        Ok(Self::new(issuer, client))
    }

    async fn refresh_keys(&self) -> Result<()> {
        {
            let k = self.keys.read().unwrap();
            if let Some(at) = k.1
                && at.elapsed() < Duration::from_secs(60)
            {
                return Ok(()); // no golpear el endpoint más de una vez por minuto
            }
        }
        let url = format!(
            "{}/.well-known/jwks.json",
            self.issuer.trim_end_matches('/')
        );
        let jwks: Jwks = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| AppError::internal(format!("jwks: {e}")))?
            .json()
            .await
            .map_err(|e| AppError::internal(format!("jwks json: {e}")))?;
        let mut map = HashMap::new();
        for k in jwks.keys {
            if k.alg.as_deref().is_some_and(|a| a != "RS256") {
                continue;
            }
            if let Ok(dk) = DecodingKey::from_rsa_components(&k.n, &k.e) {
                map.insert(k.kid, dk);
            }
        }
        *self.keys.write().unwrap() = (map, Some(Instant::now()));
        Ok(())
    }

    pub async fn verify(&self, token: &str, allow_expired_secs: u64) -> Result<SessionClaims> {
        let header = decode_header(token)
            .map_err(|_| AppError::unauthorized("Sesion expirada o no valida."))?;
        if header.alg != Algorithm::RS256 {
            return Err(AppError::unauthorized("Sesion expirada o no valida.")
                .with_internal("alg != RS256"));
        }
        let kid = header
            .kid
            .ok_or_else(|| AppError::unauthorized("Sesion expirada o no valida."))?;
        let key = { self.keys.read().unwrap().0.get(&kid).cloned() };
        let key = match key {
            Some(k) => k,
            None => {
                self.refresh_keys().await?;
                self.keys
                    .read()
                    .unwrap()
                    .0
                    .get(&kid)
                    .cloned()
                    .ok_or_else(|| {
                        AppError::unauthorized("Sesion expirada o no valida.")
                            .with_internal("kid desconocido")
                    })?
            }
        };
        let mut v = Validation::new(Algorithm::RS256);
        v.set_issuer(&[&self.issuer]);
        v.set_audience(&[&self.client_id]);
        v.leeway = allow_expired_secs;
        let data = decode::<HashMap<String, Value>>(token, &key, &v).map_err(|e| {
            AppError::unauthorized("Sesion expirada o no valida.").with_internal(e.to_string())
        })?;
        if data.claims.get("token_use").and_then(|t| t.as_str()) != Some("id") {
            return Err(AppError::unauthorized("Sesion expirada o no valida.")
                .with_internal("token_use != id"));
        }
        normalize(&data.claims)
    }
}

/// Emisor/verificador HS256 para desarrollo local (sin Cognito).
pub struct LocalSigner {
    secret: Vec<u8>,
    pub ttl_secs: i64,
}

pub const LOCAL_ISSUER: &str = "kitchenlink-local";

impl LocalSigner {
    pub fn new(secret: &[u8]) -> Self {
        Self {
            secret: secret.to_vec(),
            ttl_secs: 3600,
        }
    }

    pub fn from_env() -> Result<Self> {
        if std::env::var("KL_ENV").as_deref() != Ok("local") {
            return Err(AppError::internal(
                "KL_AUTH_MODE=local solo se permite con KL_ENV=local",
            ));
        }
        let secret = std::env::var("KL_LOCAL_JWT_SECRET")
            .map_err(|_| AppError::internal("falta KL_LOCAL_JWT_SECRET"))?;
        if secret.len() < 32 {
            return Err(AppError::internal(
                "KL_LOCAL_JWT_SECRET debe tener al menos 32 caracteres",
            ));
        }
        Ok(Self::new(secret.as_bytes()))
    }

    pub fn issue(&self, c: &SessionClaims) -> Result<String> {
        let now = chrono::Utc::now().timestamp();
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("sub".into(), Value::String(c.sub.clone()));
        m.insert("iss".into(), Value::String(LOCAL_ISSUER.into()));
        m.insert("token_use".into(), Value::String("id".into()));
        m.insert(
            "custom:tenant_id".into(),
            Value::String(c.tenant_id.to_string()),
        );
        m.insert(
            "custom:branch_id".into(),
            Value::String(c.branch_id.0.to_string()),
        );
        m.insert("custom:role".into(), Value::String(c.role.as_str().into()));
        m.insert(
            "custom:legacy_user_id".into(),
            Value::String(c.user_id.0.to_string()),
        );
        m.insert("name".into(), Value::String(c.name.clone()));
        m.insert("kl_sv".into(), Value::String(c.session_version.to_string()));
        m.insert("iat".into(), Value::from(now));
        m.insert("exp".into(), Value::from(now + self.ttl_secs));
        let key = EncodingKey::from_secret(&self.secret)
            .map_err(|e| AppError::internal(format!("jwt key: {e}")))?;
        encode(&Header::new(Algorithm::HS256), &m, &key)
            .map_err(|e| AppError::internal(format!("jwt: {e}")))
    }

    pub fn verify(&self, token: &str, allow_expired_secs: u64) -> Result<SessionClaims> {
        let mut v = Validation::new(Algorithm::HS256);
        v.set_issuer(&[LOCAL_ISSUER]);
        v.leeway = allow_expired_secs;
        v.validate_aud = false;
        let key = DecodingKey::from_secret(&self.secret)
            .map_err(|e| AppError::internal(format!("jwt key: {e}")))?;
        let data = decode::<HashMap<String, Value>>(token, &key, &v).map_err(|e| {
            AppError::unauthorized("Sesion expirada o no valida.").with_internal(e.to_string())
        })?;
        normalize(&data.claims)
    }
}

/// Extrae el token de `Authorization: Bearer <t>`.
pub fn bearer(header: &str) -> Option<&str> {
    let h = header.trim();
    h.strip_prefix("Bearer ")
        .or_else(|| h.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims() -> SessionClaims {
        SessionClaims {
            sub: "u-1".into(),
            tenant_id: "aaaaaaaa-0000-4000-8000-000000000001".parse().unwrap(),
            branch_id: BranchId(1),
            user_id: UserId(2),
            role: Role::Waiter,
            name: "Mario".into(),
            session_version: 7,
            exp: 0,
            iat: 0,
        }
    }

    #[test]
    fn local_roundtrip() {
        let s = LocalSigner::new(b"0123456789abcdef0123456789abcdef");
        let t = s.issue(&claims()).unwrap();
        let c = s.verify(&t, 0).unwrap();
        assert_eq!(c.user_id, UserId(2));
        assert_eq!(c.session_version, 7);
        assert_eq!(c.role, Role::Waiter);
    }

    #[test]
    fn local_rejects_tampering_and_other_secret() {
        let s = LocalSigner::new(b"0123456789abcdef0123456789abcdef");
        let t = s.issue(&claims()).unwrap();
        let other = LocalSigner::new(b"ffffffffffffffffffffffffffffffff");
        assert!(other.verify(&t, 0).is_err());
        // Cambiar el payload invalida la firma.
        let mut parts: Vec<String> = t.split('.').map(str::to_string).collect();
        let mut p = unverified_payload(&t).unwrap();
        p.insert("custom:role".into(), Value::String("manager".into()));
        use base64::Engine;
        parts[1] = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&p).unwrap());
        assert!(s.verify(&parts.join("."), 0).is_err());
    }

    #[test]
    fn local_rejects_expired() {
        let mut s = LocalSigner::new(b"0123456789abcdef0123456789abcdef");
        s.ttl_secs = -120;
        let t = s.issue(&claims()).unwrap();
        assert!(s.verify(&t, 0).is_err());
        assert!(
            s.verify(&t, 600).is_ok(),
            "refresh tolera expirados dentro de la ventana"
        );
    }

    #[test]
    fn rejects_alg_none() {
        // {"alg":"none"} con payload válido no debe aceptarse.
        let s = LocalSigner::new(b"0123456789abcdef0123456789abcdef");
        let t = s.issue(&claims()).unwrap();
        let payload = t.split('.').nth(1).unwrap();
        let forged = format!("eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.{payload}.");
        assert!(s.verify(&forged, 0).is_err());
    }

    #[test]
    fn bearer_parsing() {
        assert_eq!(bearer("Bearer abc"), Some("abc"));
        assert_eq!(bearer("bearer  abc "), Some("abc"));
        assert_eq!(bearer("Basic abc"), None);
        assert_eq!(bearer("Bearer "), None);
    }

    #[test]
    fn normalize_cognito_claims() {
        let raw: HashMap<String, Value> = serde_json::from_value(serde_json::json!({
            "sub": "abc", "custom:tenant_id": "aaaaaaaa-0000-4000-8000-000000000001",
            "custom:branch_id": "1", "custom:role": "cashier", "custom:legacy_user_id": "7",
            "name": "Camila", "kl_sv": 3, "exp": 10, "iat": 1
        }))
        .unwrap();
        let c = normalize(&raw).unwrap();
        assert_eq!(c.role, Role::Cashier);
        assert_eq!(c.session_version, 3);
        assert_eq!(c.user_id, UserId(7));
    }
}
