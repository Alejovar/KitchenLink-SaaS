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

/// Formularios públicos (DynamoDB `usage`, falla cerrado):
/// - altas: 3 por IP por hora y 30 por día en toda la plataforma;
/// - cotizaciones: 5 por IP por hora y 100 por día.
struct DdbSignupLimiter(kl_ddb::RateLimiter);

/// Bandeja de cotizaciones en DynamoDB `leads`.
struct DdbQuotes(kl_ddb::Leads);

#[async_trait::async_trait]
impl kl_tenants::quotes::QuoteStore for DdbQuotes {
    async fn save(&self, id: &str, doc: &Value) -> kl_core::Result<()> {
        self.0.put(id, "NEW", doc).await
    }
    async fn list(&self, limit: i32) -> kl_core::Result<Vec<Value>> {
        self.0.list(limit).await
    }
    async fn set_status(&self, id: &str, status: &str, note: &str) -> kl_core::Result<bool> {
        self.0.set_status(id, status, note).await
    }
}

#[async_trait::async_trait]
impl kl_tenants::SignupLimiter for DdbSignupLimiter {
    async fn allow(&self, ip: &str) -> kl_core::Result<()> {
        self.0.hit(&format!("SIGNUP#IP#{ip}"), 3600, 3).await?;
        self.0.hit("SIGNUP#GLOBAL", 86_400, 30).await
    }
    async fn allow_quote(&self, ip: &str) -> kl_core::Result<()> {
        self.0.hit(&format!("QUOTE#IP#{ip}"), 3600, 5).await?;
        self.0.hit("QUOTE#GLOBAL", 86_400, 100).await
    }
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    kl_obs::init("tenants");
    let db = kl_db::Db::global().await?.clone();
    let conf = aws_config::load_from_env().await;
    let ddb = kl_ddb::Ddb::from_env().await;
    let directory = Arc::new(kl_ddb::Directory::from_env(ddb.clone())?);
    let quotes = Arc::new(DdbQuotes(kl_ddb::Leads::from_env(ddb.clone())?));
    let signup_limiter = Arc::new(DdbSignupLimiter(kl_ddb::RateLimiter::from_env(ddb)?));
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
        signup_limiter,
        quotes,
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
