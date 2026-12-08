use kl_orders::{AppState, router};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), lambda_http::Error> {
    kl_obs::init("orders");
    let db = kl_db::Db::global().await?.clone();
    let events = Arc::new(kl_events::Publisher::from_env().await);
    let ddb = kl_ddb::Ddb::from_env().await;
    let sessions = kl_ddb::Sessions::from_env(ddb.clone()).ok().map(Arc::new);
    let holds = kl_ddb::Holds::from_env(ddb).ok().map(Arc::new);
    kl_http::run(router(AppState {
        db,
        events,
        sessions,
        holds,
    }))
    .await
}
