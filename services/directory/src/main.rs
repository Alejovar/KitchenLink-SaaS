use kl_directory::{AppState, router};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), lambda_http::Error> {
    kl_obs::init("directory");
    let ddb = kl_ddb::Ddb::from_env().await;
    let dir = Arc::new(kl_ddb::Directory::from_env(ddb)?);
    let domain = std::env::var("KL_DOMAIN").unwrap_or_default();
    let env = std::env::var("KL_ENV").unwrap_or_default();
    kl_http::run(router(AppState { dir, domain, env })).await
}
