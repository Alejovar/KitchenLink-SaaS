//! Barrido programado del outbox: publica eventos que quedaron sin publicar (p. ej. si una
//! Lambda murió entre el commit y la publicación). Regla programada cada minuto.

use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::{Value, json};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("outbox-sweeper");
    let db = kl_db::Db::global().await?.clone();
    let publisher = Arc::new(kl_events::Publisher::from_env().await);
    lambda_runtime::run(service_fn(move |_ev: LambdaEvent<Value>| {
        let (db, publisher) = (db.clone(), publisher.clone());
        async move {
            let n = publisher
                .sweep(&db, 30, 500)
                .await
                .map_err(|e| Error::from(e.to_string()))?;
            if n > 0 {
                tracing::warn!(published = n, "eventos rezagados publicados por el barrido");
            }
            kl_obs::metric(
                "outbox-sweeper",
                None,
                "OutboxSwept",
                n as f64,
                kl_obs::Unit::Count,
            );
            Ok::<Value, Error>(json!({"published": n}))
        }
    }))
    .await
}
