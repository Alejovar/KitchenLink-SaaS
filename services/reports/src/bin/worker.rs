//! Consumidor SQS de trabajos de reporte (respuesta con fallos parciales).
use kl_reports::{JobMsg, S3Store, process_job};
use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::{Value, json};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("reports-worker");
    let db = kl_db::Db::global().await?.clone();
    let conf = aws_config::load_from_env().await;
    let store = Arc::new(S3Store {
        client: aws_sdk_s3::Client::new(&conf),
        bucket: std::env::var("KL_REPORTS_BUCKET")?,
    });
    let events = Arc::new(kl_events::Publisher::from_env().await);
    lambda_runtime::run(service_fn(move |ev: LambdaEvent<Value>| {
        let (db, store, events) = (db.clone(), store.clone(), events.clone());
        async move {
            let mut failures = vec![];
            for r in ev.payload["Records"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let id = r["messageId"].as_str().unwrap_or_default().to_string();
                let res =
                    match serde_json::from_str::<JobMsg>(r["body"].as_str().unwrap_or_default()) {
                        Ok(m) => process_job(&db, store.as_ref(), &events, &m)
                            .await
                            .map_err(|e| e.to_string()),
                        Err(e) => Err(e.to_string()),
                    };
                if let Err(e) = res {
                    tracing::error!(error = %e, message_id = %id, "trabajo falló");
                    failures.push(json!({"itemIdentifier": id}));
                }
            }
            Ok::<Value, Error>(json!({"batchItemFailures": failures}))
        }
    }))
    .await
}
