//! `kl-tenants`: atiende API Gateway (superadministración) y las tareas de Step Functions
//! (`{"step": "...", "input": {...}}`) en la misma Lambda.

use kl_reports::S3Store;
use kl_tenants::{
    AppState, CognitoIdentity, SfnWorkflows, StepDeps, export_audit, purge_expired_biometrics,
    router, run_step,
};
use lambda_runtime::{Error, LambdaEvent, service_fn};
use serde_json::Value;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("tenants");
    let db = kl_db::Db::global().await?.clone();
    let conf = aws_config::load_from_env().await;
    let ddb = kl_ddb::Ddb::from_env().await;
    let directory = Arc::new(kl_ddb::Directory::from_env(ddb)?);
    let identity = Arc::new(CognitoIdentity {
        client: aws_sdk_cognitoidentityprovider::Client::new(&conf),
        pool: std::env::var("KL_COGNITO_USER_POOL_ID")?,
    });
    let store = Arc::new(S3Store {
        client: aws_sdk_s3::Client::new(&conf),
        bucket: std::env::var("KL_REPORTS_BUCKET")?,
    });
    let workflows = Arc::new(SfnWorkflows {
        client: aws_sdk_sfn::Client::new(&conf),
        provision_arn: std::env::var("KL_TENANT_PROVISION_SFN_ARN")?,
        offboard_arn: std::env::var("KL_TENANT_OFFBOARD_SFN_ARN").unwrap_or_default(),
    });
    // Bucket de auditoría con Object Lock (separado del de datos/reportes).
    let audit_store = Arc::new(S3Store {
        client: aws_sdk_s3::Client::new(&conf),
        bucket: std::env::var("KL_AUDIT_BUCKET").unwrap_or_default(),
    });
    let events = Arc::new(kl_events::Publisher::from_env().await);
    let deps = Arc::new(StepDeps {
        db: db.clone(),
        directory: directory.clone(),
        identity: identity.clone(),
        store: store.clone(),
    });
    let api = Arc::new(router(AppState {
        db,
        directory,
        workflows,
        identity,
        store,
        events,
    }));

    lambda_runtime::run(service_fn(move |ev: LambdaEvent<Value>| {
        let (api, deps, audit_store) = (api.clone(), deps.clone(), audit_store.clone());
        async move {
            if let Some(req) = kl_http::from_apigw_v2_json(&ev.payload) {
                let resp = api.handle(req).await;
                return Ok::<Value, Error>(kl_http::to_apigw_v2_json(&resp));
            }
            if ev.payload["task"] == "export_audit" {
                let out = export_audit(&deps.db, audit_store.as_ref(), ev.payload["day"].as_str())
                    .await
                    .map_err(|e| Error::from(e.to_string()))?;
                return Ok(out);
            }
            if ev.payload["task"] == "purge_expired_biometrics" {
                let n = purge_expired_biometrics(&deps.db)
                    .await
                    .map_err(|e| Error::from(e.to_string()))?;
                return Ok(serde_json::json!({"deleted": n}));
            }
            let step = ev.payload["step"].as_str().unwrap_or_default().to_string();
            let input = ev
                .payload
                .get("input")
                .cloned()
                .unwrap_or(ev.payload.clone());
            // El error se propaga a Step Functions (Retry/Catch en la máquina de estados).
            run_step(&deps, &step, input)
                .await
                .map_err(|e| Error::from(e.to_string()))
        }
    }))
    .await
}
