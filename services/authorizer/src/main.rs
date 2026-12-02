use kl_authorizer::{Authorizer, Limiter, NoLimit};
use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::Value;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("authorizer");
    let ddb = kl_ddb::Ddb::from_env().await;
    let limiter: Box<dyn Limiter> = if std::env::var("KL_RATE_LIMIT").as_deref() == Ok("off") {
        Box::new(NoLimit)
    } else {
        Box::new(kl_ddb::RateLimiter::from_env(ddb.clone())?)
    };
    let authz = Arc::new(Authorizer {
        verifier: kl_jwt::Verifier::from_env()?,
        sessions: Box::new(kl_ddb::Sessions::from_env(ddb.clone())?),
        directory: Box::new(kl_ddb::Directory::from_env(ddb)?),
        limiter,
    });
    lambda_runtime::run(service_fn(move |ev: LambdaEvent<Value>| {
        let authz = authz.clone();
        async move { Ok::<Value, Error>(authz.handle(&ev.payload).await) }
    }))
    .await
}
