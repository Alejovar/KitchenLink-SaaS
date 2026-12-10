//! `kl-billing`: API (HTTP) + tarea programada `{"task": "enforce_grace"}`.

use kl_billing::{AppState, StripeConfig, enforce_grace, router};
use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::{Value, json};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("billing");
    let db = kl_db::Db::global().await?.clone();
    let conf = aws_config::load_from_env().await;
    let ddb = kl_ddb::Ddb::from_env().await;
    // Secreto {api_key, webhook_secret} en Secrets Manager (nunca en variables de entorno).
    let mut stripe = StripeConfig::default();
    if let Ok(arn) = std::env::var("KL_STRIPE_SECRET_ARN") {
        let sm = aws_sdk_secretsmanager::Client::new(&conf);
        if let Ok(out) = sm.get_secret_value().secret_id(arn).send().await {
            let v: Value =
                serde_json::from_str(out.secret_string().unwrap_or("{}")).unwrap_or_default();
            stripe.api_key = v["api_key"].as_str().unwrap_or_default().to_string();
            stripe.webhook_secret = v["webhook_secret"].as_str().unwrap_or_default().to_string();
        }
    }
    stripe.prices = std::env::var("KL_STRIPE_PRICES")
        .ok()
        .and_then(|p| serde_json::from_str(&p).ok())
        .unwrap_or_default();
    stripe.public_base_url = std::env::var("KL_PUBLIC_BASE_URL").unwrap_or_default();
    stripe.setup_prices = std::env::var("KL_STRIPE_SETUP_PRICES")
        .ok()
        .and_then(|p| serde_json::from_str(&p).ok())
        .unwrap_or_default();
    let non_empty = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    stripe.setup_coupon = non_empty("KL_STRIPE_SETUP_COUPON");
    stripe.setup_since = non_empty("KL_SETUP_FEE_SINCE");
    // Las Lambdas de la VPC no tienen salida a internet: la llamada a Stripe la hace kl-stripe-egress.
    if let Ok(function) = std::env::var("KL_STRIPE_EGRESS_FN").map(|f| f.trim().to_string())
        && !function.is_empty()
    {
        stripe.egress = Some((aws_sdk_lambda::Client::new(&conf), function));
    }
    let state = AppState {
        db,
        directory: Arc::new(kl_ddb::Directory::from_env(ddb)?),
        stripe,
        http: reqwest::Client::new(),
    };
    let api = Arc::new(router(state));
    lambda_runtime::run(service_fn(move |ev: LambdaEvent<Value>| {
        let api = api.clone();
        async move {
            if let Some(req) = kl_http::from_apigw_v2_json(&ev.payload) {
                return Ok::<Value, Error>(kl_http::to_apigw_v2_json(&api.handle(req).await));
            }
            if ev.payload["task"] == "enforce_grace" {
                let n = enforce_grace(api.state())
                    .await
                    .map_err(|e| Error::from(e.to_string()))?;
                return Ok(json!({"suspended": n}));
            }
            Err(Error::from("evento no reconocido"))
        }
    }))
    .await
}
