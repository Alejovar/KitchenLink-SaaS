use crate::{App, now};
use axum::http::HeaderMap;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;
use std::fs;

#[derive(Debug, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub iss: String,
    pub aud: serde_json::Value,
    pub exp: i64,
    pub iat: i64,
    #[serde(rename = "custom:tenant_id")]
    pub tenant_id: String,
    #[serde(rename = "custom:branch_id")]
    pub branch_id: String,
    #[serde(rename = "custom:role")]
    pub role: String,
    #[serde(rename = "custom:legacy_user_id")]
    pub legacy_user_id: Option<String>,
}
impl App {
    pub async fn refresh_jwks(&self) -> Result<(), String> {
        let url = format!(
            "{}/.well-known/jwks.json",
            self.config.cognito_issuer.trim_end_matches('/')
        );
        let body = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .text()
            .await
            .map_err(|e| e.to_string())?;
        serde_json::from_str::<JwkSet>(&body).map_err(|e| e.to_string())?;
        let tmp = self.config.data_dir.join("jwks.json.tmp");
        fs::write(&tmp, body).map_err(|e| e.to_string())?;
        fs::rename(tmp, self.config.data_dir.join("jwks.json")).map_err(|e| e.to_string())
    }
    pub fn verify(&self, headers: &HeaderMap, offline: bool) -> Result<Claims, String> {
        let token = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or("Falta Authorization Bearer")?;
        self.verify_token(token, offline)
    }
    pub fn verify_token(&self, token: &str, offline: bool) -> Result<Claims, String> {
        let header = decode_header(token).map_err(|e| e.to_string())?;
        if header.alg != Algorithm::RS256 {
            return Err("Algoritmo no permitido".into());
        }
        let kid = header.kid.ok_or("Falta kid")?;
        let jwks: JwkSet = serde_json::from_slice(
            &fs::read(self.config.data_dir.join("jwks.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let jwk = jwks
            .keys
            .iter()
            .find(|j| j.common.key_id.as_deref() == Some(&kid))
            .ok_or("kid desconocido")?;
        let key = DecodingKey::from_jwk(jwk).map_err(|e| e.to_string())?;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[&self.config.cognito_client_id]);
        validation.set_issuer(&[&self.config.cognito_issuer]);
        validation.validate_exp = false;
        let claims = decode::<Claims>(token, &key, &validation)
            .map_err(|e| e.to_string())?
            .claims;
        let audience_ok = claims.aud.as_str() == Some(&self.config.cognito_client_id)
            || claims.aud.as_array().is_some_and(|a| {
                a.iter()
                    .any(|v| v.as_str() == Some(&self.config.cognito_client_id))
            });
        if !audience_ok
            || claims.iss != self.config.cognito_issuer
            || claims.tenant_id != self.config.tenant_id
            || claims.branch_id.parse::<i64>().ok() != Some(self.config.branch_id)
        {
            return Err("Identidad fuera del tenant o sucursal".into());
        }
        if !matches!(
            claims.role.as_str(),
            "manager" | "waiter" | "kitchen" | "bar" | "cashier" | "hostess"
        ) {
            return Err("Rol no permitido".into());
        }
        let now = now();
        let grace = if offline {
            self.config.offline_auth_grace_hours.saturating_mul(3600) as i64
        } else {
            0
        };
        if claims.exp.saturating_add(grace) < now {
            return Err("Token vencido".into());
        }
        if claims.iat > now + 60 {
            return Err("Token emitido en el futuro".into());
        }
        if offline {
            let state = self.connectivity.lock().map_err(|e| e.to_string())?;
            if claims.iat > state.offline_since.unwrap_or(now) {
                return Err("Token emitido tras desconexión".into());
            }
        }
        Ok(claims)
    }
}
