//! Lambda fuera de la VPC: `{"op": "...", "form": [[k, v], ...]}` → `{"status": n, "body": {...}}`.

use kl_stripe_egress::{Request, call};
use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::Value;

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("stripe-egress");
    let conf = aws_config::load_from_env().await;
    let mut api_key = String::new();
    if let Ok(arn) = std::env::var("KL_STRIPE_SECRET_ARN") {
        let sm = aws_sdk_secretsmanager::Client::new(&conf);
        if let Ok(out) = sm.get_secret_value().secret_id(arn).send().await {
            let v: Value =
                serde_json::from_str(out.secret_string().unwrap_or("{}")).unwrap_or_default();
            api_key = v["api_key"].as_str().unwrap_or_default().to_string();
        }
    }
    let http = reqwest::Client::new();
    let (http, api_key) = (&http, api_key.as_str());
    lambda_runtime::run(service_fn(move |ev: LambdaEvent<Value>| async move {
        let req: Request = serde_json::from_value(ev.payload)
            .map_err(|e| Error::from(format!("solicitud no válida: {e}")))?;
        let res = call(http, api_key, &req).await;
        tracing::info!(op = ?req.op, status = res.status, "stripe");
        Ok::<_, Error>(serde_json::to_value(res)?)
    }))
    .await
}
