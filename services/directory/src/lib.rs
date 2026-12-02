//! `kl-directory`: capa fina de enrutamiento de células.
//!
//! El navegador entra por `https://{slug}.{dominio}`; CloudFront sirve los estáticos y
//! `/config.json` llega aquí. Se resuelve el tenant en el directorio (DynamoDB) y se devuelve su
//! célula. El API REST es del mismo origen (CloudFront enruta `/v1/*` y `/src/api/*`, sin CORS);
//! el WebSocket va a `ws-{cell}.{dominio}`. Hoy la distribución apunta a UNA célula; con varias
//! células, la selección de origen por tenant en CloudFront queda pendiente (runbook de células).

use async_trait::async_trait;
use kl_core::{AppError, Result};
use kl_http::{Reply, Req, Router, opts};
use serde_json::json;
use std::sync::Arc;

#[async_trait]
pub trait Lookup: Send + Sync {
    async fn by_slug(&self, slug: &str) -> Result<Option<kl_ddb::TenantEntry>>;
}

#[async_trait]
impl Lookup for kl_ddb::Directory {
    async fn by_slug(&self, slug: &str) -> Result<Option<kl_ddb::TenantEntry>> {
        kl_ddb::Directory::by_slug(self, slug).await
    }
}

pub struct AppState {
    pub dir: Arc<dyn Lookup>,
    pub domain: String,
    pub env: String,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("directory", state)
        .get("/config.json", opts().public(), config)
        .get("/v1/directory/resolve", opts().public(), config)
        .get("/v1/directory/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

/// `demo.kitchenlink.app` → `demo` (si el host pertenece al dominio).
pub fn slug_from_host(host: &str, domain: &str) -> Option<String> {
    let host = host.split(':').next()?.to_ascii_lowercase();
    let sub = host.strip_suffix(&format!(".{}", domain.to_ascii_lowercase()))?;
    (!sub.is_empty() && !sub.contains('.')).then(|| sub.to_string())
}

pub async fn config(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let host = r
        .headers
        .get("x-forwarded-host")
        .or_else(|| r.headers.get("host"))
        .cloned()
        .unwrap_or_default();
    let slug = r
        .str("slug")
        .or_else(|| slug_from_host(&host, &s.domain))
        .ok_or_else(|| AppError::not_found("Restaurante no encontrado."))?;
    let e = s
        .dir
        .by_slug(&slug)
        .await?
        .ok_or_else(|| AppError::not_found("Restaurante no encontrado."))?;
    Ok(Reply::raw(
        200,
        json!({
            "tenant_slug": e.slug,
            // Mismo origen: CloudFront enruta /v1/* y /src/api/* al API de la celda (sin CORS).
            "api_base": "",
            "ws_url": format!("wss://ws-{}.{}", e.cell, s.domain),
            "cell": e.cell,
            "env": s.env,
            "status": e.status,
            "operational": e.is_operational(),
            // Strangler: solo el tenant piloto convive con el PHP (cookie para legacy-bridge).
            "legacy_bridge": std::env::var("KL_LEGACY_BRIDGE_TENANT")
                .is_ok_and(|t| t == e.tenant_id.to_string()),
        }),
    )
    .header("cache-control", "public, max-age=60"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kl_core::{Plan, TenantId};

    struct Fake;
    #[async_trait]
    impl Lookup for Fake {
        async fn by_slug(&self, slug: &str) -> Result<Option<kl_ddb::TenantEntry>> {
            Ok((slug == "demo").then(|| kl_ddb::TenantEntry {
                tenant_id: TenantId::generate(),
                slug: "demo".into(),
                cell: "c2".into(),
                status: "GRACE".into(),
                plan: Plan::Pro,
            }))
        }
    }

    #[test]
    fn host_parsing() {
        assert_eq!(
            slug_from_host("demo.kitchenlink.app", "kitchenlink.app").as_deref(),
            Some("demo")
        );
        assert_eq!(
            slug_from_host("DEMO.KitchenLink.app:443", "kitchenlink.app").as_deref(),
            Some("demo")
        );
        assert_eq!(
            slug_from_host("a.b.kitchenlink.app", "kitchenlink.app"),
            None
        );
        assert_eq!(slug_from_host("kitchenlink.app", "kitchenlink.app"), None);
        assert_eq!(slug_from_host("demo.evil.com", "kitchenlink.app"), None);
    }

    #[tokio::test]
    async fn resolves_cell_endpoints() {
        let r = router(AppState {
            dir: Arc::new(Fake),
            domain: "kitchenlink.app".into(),
            env: "prod".into(),
        });
        let resp = r
            .handle(kl_http::HttpRequest {
                method: "GET".into(),
                path: "/config.json".into(),
                headers: [("host".to_string(), "demo.kitchenlink.app".to_string())].into(),
                ..Default::default()
            })
            .await;
        let v = resp.json();
        assert_eq!(v["api_base"], "", "mismo origen (CloudFront → API)");
        assert_eq!(v["ws_url"], "wss://ws-c2.kitchenlink.app");
        assert_eq!(v["operational"], true);
        let missing = r
            .handle(kl_http::HttpRequest {
                method: "GET".into(),
                path: "/config.json".into(),
                headers: [("host".to_string(), "nadie.kitchenlink.app".to_string())].into(),
                ..Default::default()
            })
            .await;
        assert_eq!(missing.status, 404);
    }
}
