use kl_attendance::{AppState, router};
use kl_biometric::store::{FaceStore, KeyProvider, KmsKeys, LocalKeys};

#[tokio::main]
async fn main() -> Result<(), lambda_http::Error> {
    kl_obs::init("attendance");
    let db = kl_db::Db::global().await?.clone();
    let keys: Box<dyn KeyProvider> = if std::env::var("KL_ENV").as_deref() == Ok("local") {
        Box::new(LocalKeys::from_env()?)
    } else {
        Box::new(KmsKeys::from_env().await?)
    };
    let faces = FaceStore::new(db.clone(), keys);
    let ddb = kl_ddb::Ddb::from_env().await;
    let kiosk = kl_attendance::kiosk::KioskDeps {
        directory: std::sync::Arc::new(kl_ddb::Directory::from_env(ddb.clone())?),
        kiosks: kl_ddb::Kiosks::from_env(ddb.clone())?,
        limiter: kl_ddb::RateLimiter::from_env(ddb)?,
    };
    kl_http::run(router(AppState {
        db,
        faces,
        kiosk: Some(kiosk),
    }))
    .await
}
