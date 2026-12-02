//! Consumidor SQS (eventos de EventBridge) → envío a las conexiones suscritas.
//! Respuesta con fallos parciales (`batchItemFailures`) para reintentar solo lo que falló.

use aws_sdk_apigatewaymanagement::primitives::Blob;
use kl_realtime::{event_topics, server_message};
use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::{Value, json};
use std::sync::Arc;

struct St {
    conns: kl_ddb::Connections,
    mgmt: aws_sdk_apigatewaymanagement::Client,
}

async fn deliver(st: &St, record_body: &str) -> Result<usize, Error> {
    let env: Value = serde_json::from_str(record_body)?;
    let (et, ev) =
        kl_events::parse_eventbridge_envelope(&env).map_err(|e| Error::from(e.to_string()))?;
    let mut sent = 0;
    for (station, topic) in event_topics(&ev, et) {
        let msg = server_message(&ev, et, &station);
        for c in st.conns.by_topic(&topic).await? {
            match st
                .mgmt
                .post_to_connection()
                .connection_id(&c.connection_id)
                .data(Blob::new(msg.clone().into_bytes()))
                .send()
                .await
            {
                Ok(_) => sent += 1,
                Err(e) => {
                    let gone = e.as_service_error().is_some_and(|s| s.is_gone_exception());
                    if gone {
                        // Conexión muerta: limpiar.
                        if let Some(meta) = st.conns.meta(&c.connection_id).await? {
                            st.conns
                                .remove(&c.connection_id, &kl_ddb::meta_topics(&meta))
                                .await?;
                        }
                    } else {
                        tracing::warn!(error = %e, conn = %c.connection_id, "envío falló");
                    }
                }
            }
        }
    }
    kl_obs::metric(
        "realtime",
        Some(&ev.tenant_id.to_string()),
        "WsMessagesSent",
        sent as f64,
        kl_obs::Unit::Count,
    );
    Ok(sent)
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("realtime-fanout");
    let conf = aws_config::load_from_env().await;
    let endpoint = std::env::var("KL_WS_ENDPOINT")?;
    let mgmt_conf = aws_sdk_apigatewaymanagement::config::Builder::from(&conf)
        .endpoint_url(endpoint)
        .build();
    let st = Arc::new(St {
        conns: kl_ddb::Connections::from_env(kl_ddb::Ddb::from_env().await)?,
        mgmt: aws_sdk_apigatewaymanagement::Client::from_conf(mgmt_conf),
    });
    lambda_runtime::run(service_fn(move |ev: LambdaEvent<Value>| {
        let st = st.clone();
        async move {
            let mut failures = vec![];
            for r in ev.payload["Records"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let id = r["messageId"].as_str().unwrap_or_default().to_string();
                if let Err(e) = deliver(&st, r["body"].as_str().unwrap_or_default()).await {
                    tracing::error!(error = %e, message_id = %id, "registro falló");
                    failures.push(json!({"itemIdentifier": id}));
                }
            }
            Ok::<Value, Error>(json!({"batchItemFailures": failures}))
        }
    }))
    .await
}
