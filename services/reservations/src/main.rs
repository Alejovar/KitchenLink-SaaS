use kl_reservations::{AppState, router};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), lambda_http::Error> {
    kl_obs::init("reservations");
    let db = kl_db::Db::global().await?.clone();
    let events = Arc::new(kl_events::Publisher::from_env().await);
    kl_http::run(router(AppState { db, events })).await
}
