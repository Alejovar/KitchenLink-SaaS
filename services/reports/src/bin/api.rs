use kl_reports::{AppState, S3Store, SqsQueue, router};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), lambda_http::Error> {
    kl_obs::init("reports-api");
    let db = kl_db::Db::global().await?.clone();
    let conf = aws_config::load_from_env().await;
    let queue = Arc::new(SqsQueue {
        client: aws_sdk_sqs::Client::new(&conf),
        url: std::env::var("KL_REPORTS_QUEUE_URL")?,
    });
    let store = Arc::new(S3Store {
        client: aws_sdk_s3::Client::new(&conf),
        bucket: std::env::var("KL_REPORTS_BUCKET")?,
    });
    let events = Arc::new(kl_events::Publisher::from_env().await);
    kl_http::run(router(AppState {
        db,
        queue,
        store,
        events,
    }))
    .await
}
