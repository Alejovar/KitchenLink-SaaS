use kl_auth::triggers::{TriggerState, handle};
use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::Value;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("auth-triggers");
    let db = kl_db::Db::global().await?.clone();
    let ddb = kl_ddb::Ddb::from_env().await;
    let st = Arc::new(TriggerState {
        db,
        sessions: kl_ddb::Sessions::from_env(ddb.clone())?,
        directory: kl_ddb::Directory::from_env(ddb)?,
    });
    lambda_runtime::run(service_fn(move |ev: LambdaEvent<Value>| {
        let st = st.clone();
        async move {
            // Un error devuelto aquí hace que Cognito rechace la operación (comportamiento deseado).
            handle(&st, ev.payload)
                .await
                .map_err(|e| Error::from(e.to_string()))
        }
    }))
    .await
}
