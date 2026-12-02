//! Lambda de rutas WebSocket: `$connect`, `$disconnect`, `subscribe`, `ping`, `$default`.

use aws_sdk_apigatewaymanagement::primitives::Blob;
use kl_realtime::{
    ClientMsg, error_msg, parse_client, pong, subscribed, subscription_topics, ws_principal,
};
use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::{Value, json};
use std::sync::Arc;

struct St {
    conns: kl_ddb::Connections,
    mgmt: aws_sdk_apigatewaymanagement::Client,
}

async fn send(st: &St, conn: &str, msg: String) {
    if let Err(e) = st
        .mgmt
        .post_to_connection()
        .connection_id(conn)
        .data(Blob::new(msg.into_bytes()))
        .send()
        .await
    {
        tracing::warn!(error = %e, conn, "post_to_connection falló");
    }
}

async fn handle(st: &St, ev: Value) -> Result<Value, Error> {
    let route = ev
        .pointer("/requestContext/routeKey")
        .and_then(|v| v.as_str())
        .unwrap_or("$default")
        .to_string();
    let conn = ev
        .pointer("/requestContext/connectionId")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let ok = json!({"statusCode": 200});
    match route.as_str() {
        "$connect" => {
            // El authorizer ya validó el token; aquí solo se registra la conexión.
            let Some(p) = ws_principal(&ev) else {
                return Ok(json!({"statusCode": 401}));
            };
            st.conns
                .register(
                    &conn,
                    &p.tenant_id.to_string(),
                    p.branch_id.0,
                    p.user_id.0,
                    p.role.as_str(),
                )
                .await?;
            kl_obs::metric(
                "realtime",
                Some(&p.tenant_id.to_string()),
                "WsConnect",
                1.0,
                kl_obs::Unit::Count,
            );
            Ok(ok)
        }
        "$disconnect" => {
            if let Some(meta) = st.conns.meta(&conn).await? {
                st.conns.remove(&conn, &kl_ddb::meta_topics(&meta)).await?;
            }
            Ok(ok)
        }
        _ => {
            let body = ev["body"].as_str().unwrap_or_default();
            match parse_client(body) {
                Some(ClientMsg::Ping) => send(st, &conn, pong()).await,
                Some(ClientMsg::Subscribe { stations }) => {
                    // El principal en rutas distintas de $connect viene del contexto guardado.
                    let Some(p) = ws_principal(&ev) else {
                        send(st, &conn, error_msg("sin sesión")).await;
                        return Ok(ok);
                    };
                    match subscription_topics(&p, &stations) {
                        Ok(topics) => {
                            for t in &topics {
                                st.conns
                                    .subscribe(&conn, t, &p.tenant_id.to_string(), p.user_id.0)
                                    .await?;
                                st.conns.add_topic_to_meta(&conn, t).await?;
                            }
                            send(st, &conn, subscribed(&stations)).await;
                        }
                        Err(e) => send(st, &conn, error_msg(&e)).await,
                    }
                }
                None => send(st, &conn, error_msg("mensaje no reconocido")).await,
            }
            Ok(ok)
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("realtime-ws");
    let conf = aws_config::load_from_env().await;
    let endpoint = std::env::var("KL_WS_ENDPOINT")?;
    let mgmt_conf = aws_sdk_apigatewaymanagement::config::Builder::from(&conf)
        .endpoint_url(endpoint)
        .build();
    let ddb = kl_ddb::Ddb::from_env().await;
    let st = Arc::new(St {
        conns: kl_ddb::Connections::from_env(ddb)?,
        mgmt: aws_sdk_apigatewaymanagement::Client::from_conf(mgmt_conf),
    });
    lambda_runtime::run(service_fn(move |ev: LambdaEvent<Value>| {
        let st = st.clone();
        async move { handle(&st, ev.payload).await }
    }))
    .await
}
