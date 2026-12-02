use kl_auth::{AppState, Mode, face::FaceIdentifier, router};
use kl_biometric::store::{FaceStore, KeyProvider, KmsKeys, LocalKeys};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), lambda_http::Error> {
    kl_obs::init("auth");
    let db = kl_db::Db::global().await?.clone();
    let ddb = kl_ddb::Ddb::from_env().await;
    let sessions = Arc::new(kl_ddb::Sessions::from_env(ddb.clone())?);
    let directory = Arc::new(kl_ddb::Directory::from_env(ddb)?);
    let local = std::env::var("KL_AUTH_MODE").as_deref() == Ok("local");
    let mode = if local {
        Mode::Local(kl_jwt::LocalSigner::from_env()?)
    } else {
        let conf = aws_config::load_from_env().await;
        Mode::Cognito {
            client: aws_sdk_cognitoidentityprovider::Client::new(&conf),
            client_id: std::env::var("KL_COGNITO_CLIENT_ID")?,
            user_pool_id: std::env::var("KL_COGNITO_USER_POOL_ID")?,
            verifier: kl_jwt::Verifier::from_env()?,
        }
    };
    let keys: Option<Box<dyn KeyProvider>> = if local {
        LocalKeys::from_env()
            .ok()
            .map(|k| Box::new(k) as Box<dyn KeyProvider>)
    } else {
        KmsKeys::from_env()
            .await
            .ok()
            .map(|k| Box::new(k) as Box<dyn KeyProvider>)
    };
    let face = keys.map(|k| {
        Arc::new(FaceIdentifier {
            store: FaceStore::new(db.clone(), k),
        })
    });
    let legacy_compat = std::env::var("KL_LEGACY_COMPAT").as_deref() == Ok("1");
    kl_http::run(router(AppState {
        db,
        sessions,
        directory,
        mode,
        legacy_compat,
        face,
    }))
    .await
}
