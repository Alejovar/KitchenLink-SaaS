//! `kl-stripe-egress`: la única pieza que habla con `api.stripe.com`.
//!
//! Las Lambdas de negocio viven en subredes privadas sin NAT (ADR-0019, ADR-0027). Esta función
//! corre **fuera de la VPC**, no toca la base de datos y solo acepta una lista cerrada de
//! operaciones; `kl-billing` la invoca con `lambda:InvokeFunction` a través del endpoint privado
//! de Lambda. Así la red de datos sigue sin salida a internet y no se paga un NAT Gateway.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

pub const STRIPE_API: &str = "https://api.stripe.com/v1";
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// Operaciones permitidas. Cualquier otra se rechaza sin llamar a Stripe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    CheckoutSession,
    PortalSession,
}

impl Op {
    pub fn path(self) -> &'static str {
        match self {
            Op::CheckoutSession => "checkout/sessions",
            Op::PortalSession => "billing_portal/sessions",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub op: Op,
    pub form: Vec<(String, String)>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Value,
}

pub async fn call(http: &reqwest::Client, api_key: &str, req: &Request) -> Response {
    if api_key.is_empty() {
        return Response {
            status: 503,
            body: serde_json::json!({"error": {"message": "Stripe no configurado."}}),
        };
    }
    let sent = http
        .post(format!("{STRIPE_API}/{}", req.op.path()))
        .basic_auth(api_key, Some(""))
        .form(&req.form)
        .timeout(TIMEOUT)
        .send()
        .await;
    match sent {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let body = resp.json().await.unwrap_or(Value::Null);
            Response { status, body }
        }
        Err(e) => {
            tracing::error!(op = ?req.op, timeout = e.is_timeout(), "no se pudo contactar a Stripe");
            Response {
                status: 504,
                body: serde_json::json!({"error": {"message": "Stripe no respondió."}}),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn solo_operaciones_permitidas() {
        let ok: Request = serde_json::from_value(
            json!({"op": "checkout_session", "form": [["mode", "subscription"]]}),
        )
        .unwrap();
        assert_eq!(ok.op.path(), "checkout/sessions");
        let portal: Request =
            serde_json::from_value(json!({"op": "portal_session", "form": []})).unwrap();
        assert_eq!(portal.op.path(), "billing_portal/sessions");
        // Rutas arbitrarias (p. ej. reembolsos o clientes) no se pueden pedir.
        assert!(serde_json::from_value::<Request>(json!({"op": "refunds", "form": []})).is_err());
        assert!(
            serde_json::from_value::<Request>(json!({"op": "../customers", "form": []})).is_err()
        );
    }

    #[tokio::test]
    async fn sin_llave_no_llama_a_stripe() {
        let r = call(
            &reqwest::Client::new(),
            "",
            &Request {
                op: Op::PortalSession,
                form: vec![],
            },
        )
        .await;
        assert_eq!(r.status, 503);
    }
}
