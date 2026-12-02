//! Facturación del SaaS (Stripe).
//!
//! - Webhook `POST /v1/billing/stripe/webhook` (público, sin authorizer): verifica la firma
//!   `Stripe-Signature` (HMAC-SHA256 de `"{t}.{payload}"`, tolerancia 5 min) y es idempotente por
//!   `event.id` (tabla `billing_events`). Stripe reintenta: un evento repetido responde 200 sin
//!   reprocesar.
//! - Pago fallido → `GRACE` con `grace_until = ahora + N días` (el restaurante sigue operando);
//!   pago exitoso → `ACTIVE`; vencida la gracia → `SUSPENDED` (tarea programada `enforce_grace`).
//! - Checkout/Portal: sesiones de Stripe creadas con la API HTTPS (llave en Secrets Manager).
//!
//! La medición de uso se calcula por consulta (ventas, órdenes, usuarios) al facturar/consultar,
//! sin contadores calientes por orden (ADR-0009).

use hmac::{Hmac, Mac};
use kl_authz::Permission;
use kl_core::{AppError, Plan, Result, TenantId};
use kl_db::{Db, PlatformQuery, PlatformToken, TenantCtx, scoped};
use kl_ddb::Directory;
use kl_http::{Reply, Req, Router, opts};
use serde_json::{Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::Arc;

pub const SIGNATURE_TOLERANCE_SECS: i64 = 300;
pub const GRACE_DAYS: i64 = 7;

#[derive(Clone, Default)]
pub struct StripeConfig {
    pub api_key: String,
    pub webhook_secret: String,
    /// plan → price id de Stripe.
    pub prices: HashMap<String, String>,
    pub public_base_url: String,
}

pub struct AppState {
    pub db: Db,
    pub directory: Arc<Directory>,
    pub stripe: StripeConfig,
    pub http: reqwest::Client,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("billing", state)
        .post("/v1/billing/stripe/webhook", opts().public(), webhook)
        .get("/v1/billing/subscription", opts(), subscription)
        .post("/v1/billing/checkout", opts(), checkout)
        .post("/v1/billing/portal", opts(), portal)
        .get("/v1/billing/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

/// Verifica `Stripe-Signature: t=...,v1=...` (puede traer varios v1 durante rotación de secreto).
pub fn verify_signature(header: &str, payload: &[u8], secret: &str, now: i64) -> Result<()> {
    // Un HMAC con llave vacía es falsificable: nunca aceptar firmas sin secreto configurado.
    if secret.is_empty() {
        return Err(AppError::unauthorized("Firma inválida."));
    }
    let mut ts = None;
    let mut sigs = vec![];
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", v)) => ts = v.parse::<i64>().ok(),
            Some(("v1", v)) => sigs.push(v.to_string()),
            _ => {}
        }
    }
    let ts = ts.ok_or_else(|| AppError::unauthorized("firma inválida"))?;
    if (now - ts).abs() > SIGNATURE_TOLERANCE_SECS {
        return Err(AppError::unauthorized(
            "firma fuera de la ventana de tiempo",
        ));
    }
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes())
        .map_err(|_| AppError::internal("secreto"))?;
    mac.update(ts.to_string().as_bytes());
    mac.update(b".");
    mac.update(payload);
    let expected = mac.finalize().into_bytes();
    // Comparación en tiempo constante.
    let ok = sigs.iter().any(|s| {
        hex::decode(s)
            .map(|b| {
                b.len() == expected.len()
                    && b.iter()
                        .zip(expected.iter())
                        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
                        == 0
            })
            .unwrap_or(false)
    });
    if ok {
        Ok(())
    } else {
        Err(AppError::unauthorized("firma inválida"))
    }
}

/// Firma (para pruebas y herramientas).
pub fn sign(payload: &[u8], secret: &str, ts: i64) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes()).expect("hmac");
    mac.update(ts.to_string().as_bytes());
    mac.update(b".");
    mac.update(payload);
    format!("t={ts},v1={}", hex::encode(mac.finalize().into_bytes()))
}

/// Estado del tenant según el estado de la suscripción de Stripe.
pub fn tenant_status_for(sub_status: &str) -> &'static str {
    match sub_status {
        "active" | "trialing" => "ACTIVE",
        "past_due" | "unpaid" | "incomplete" => "GRACE",
        _ => "SUSPENDED", // canceled, incomplete_expired, paused
    }
}

fn plan_for_price(cfg: &StripeConfig, price: &str) -> Option<Plan> {
    cfg.prices
        .iter()
        .find(|(_, p)| p.as_str() == price)
        .and_then(|(k, _)| k.parse().ok())
}

async fn set_tenant_status(
    s: &AppState,
    t: &PlatformToken,
    tenant: TenantId,
    status: &str,
    plan: Option<Plan>,
) -> Result<()> {
    PlatformQuery::new(t, "UPDATE tenants SET status = ? WHERE tenant_id = ? AND status IN ('ACTIVE', 'GRACE', 'SUSPENDED')")
        .bind(status).bind(tenant.to_string()).execute(s.db.pool()).await?;
    if let Some(p) = plan {
        kl_tenants::apply_plan(&s.db, &s.directory, t, tenant, p).await?;
    }
    if let Some(mut e) = s.directory.by_id(tenant).await? {
        e.status = status.to_string();
        if let Some(p) = plan {
            e.plan = p;
        }
        s.directory.put(&e).await?;
    }
    Ok(())
}

pub async fn webhook(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let raw = r.raw_body.clone().unwrap_or_default();
    let sig = r
        .headers
        .get("stripe-signature")
        .cloned()
        .unwrap_or_default();
    if s.stripe.webhook_secret.is_empty() {
        return Err(AppError::new(
            kl_core::ErrorKind::Internal,
            "NOT_CONFIGURED",
            "Stripe no configurado.",
        ));
    }
    verify_signature(
        &sig,
        &raw,
        &s.stripe.webhook_secret,
        chrono::Utc::now().timestamp(),
    )?;
    let ev: Value = serde_json::from_slice(&raw)?;
    let id = ev["id"]
        .as_str()
        .ok_or_else(|| AppError::bad_request("evento sin id"))?;
    let kind = ev["type"].as_str().unwrap_or_default();
    let obj = &ev["data"]["object"];
    let t = PlatformToken::system("stripe webhook");
    let tenant: Option<TenantId> = obj["metadata"]["tenant_id"]
        .as_str()
        .or(obj["client_reference_id"].as_str())
        .and_then(|x| x.parse().ok());
    let hash = hex::encode(<Sha256 as sha2::Digest>::digest(&raw));

    // Idempotencia: el primero que inserta el id procesa; los reintentos devuelven 200.
    let (inserted, _) = PlatformQuery::new(&t,
        "INSERT IGNORE INTO billing_events (stripe_event_id, type, target_tenant_id, received_at, payload_hash) VALUES (?, ?, ?, UTC_TIMESTAMP(), ?)")
        .bind(id).bind(kind).bind(tenant.map(|x| x.to_string())).bind(hash).execute(s.db.pool()).await?;
    if inserted == 0 {
        return Ok(Reply::ok(json!({"duplicate": true})));
    }
    let Some(tenant) = tenant else {
        tracing::warn!(
            event = id,
            kind,
            "evento de Stripe sin tenant_id en metadata; se ignora"
        );
        return Ok(Reply::ok(json!({"ignored": true})));
    };
    let ctx = TenantCtx::system(tenant, kl_core::BranchId(1), "stripe webhook");
    match kind {
        "checkout.session.completed"
        | "customer.subscription.created"
        | "customer.subscription.updated" => {
            let sub_status = obj["status"].as_str().unwrap_or("active");
            let price = obj
                .pointer("/items/data/0/price/id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let plan = plan_for_price(&s.stripe, price);
            let period_end = obj["current_period_end"]
                .as_i64()
                .and_then(|e| chrono::DateTime::from_timestamp(e, 0))
                .map(|d| d.naive_utc());
            scoped(&ctx,
                "INSERT INTO subscriptions (tenant_id, stripe_customer_id, stripe_subscription_id, status, plan, current_period_end) \
                 VALUES (:tenant, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE stripe_customer_id = COALESCE(VALUES(stripe_customer_id), stripe_customer_id), \
                 stripe_subscription_id = COALESCE(VALUES(stripe_subscription_id), stripe_subscription_id), status = VALUES(status), \
                 plan = COALESCE(VALUES(plan), plan), current_period_end = COALESCE(VALUES(current_period_end), current_period_end)")?
                .bind(obj["customer"].as_str().map(str::to_string))
                .bind(obj["subscription"].as_str().or(obj["id"].as_str().filter(|_| kind.starts_with("customer.subscription"))).map(str::to_string))
                .bind(sub_status).bind(plan.map(|p| p.as_str().to_string())).bind(period_end)
                .execute(s.db.pool()).await?;
            set_tenant_status(&s, &t, tenant, tenant_status_for(sub_status), plan).await?;
        }
        "invoice.payment_failed" => {
            scoped(&ctx, "UPDATE subscriptions SET status = 'past_due', grace_until = COALESCE(grace_until, UTC_TIMESTAMP() + INTERVAL ? DAY) WHERE tenant_id = :tenant")?
                .bind(GRACE_DAYS).execute(s.db.pool()).await?;
            set_tenant_status(&s, &t, tenant, "GRACE", None).await?;
        }
        "invoice.paid" => {
            scoped(&ctx, "UPDATE subscriptions SET status = 'active', grace_until = NULL WHERE tenant_id = :tenant")?.execute(s.db.pool()).await?;
            set_tenant_status(&s, &t, tenant, "ACTIVE", None).await?;
        }
        "customer.subscription.deleted" => {
            scoped(
                &ctx,
                "UPDATE subscriptions SET status = 'canceled' WHERE tenant_id = :tenant",
            )?
            .execute(s.db.pool())
            .await?;
            set_tenant_status(&s, &t, tenant, "SUSPENDED", None).await?;
        }
        other => tracing::info!(kind = other, "evento de Stripe no manejado"),
    }
    PlatformQuery::new(
        &t,
        "UPDATE billing_events SET processed_at = UTC_TIMESTAMP() WHERE stripe_event_id = ?",
    )
    .bind(id)
    .execute(s.db.pool())
    .await?;
    Ok(Reply::ok(json!({"processed": kind})))
}

/// Tarea programada: suspende tenants con la gracia vencida.
pub async fn enforce_grace(s: &AppState) -> Result<u32> {
    let t = PlatformToken::system("enforce grace");
    let expired = PlatformQuery::new(&t,
        "SELECT s.tenant_id FROM subscriptions s JOIN tenants t ON t.tenant_id = s.tenant_id \
         WHERE t.status = 'GRACE' AND s.grace_until IS NOT NULL AND s.grace_until < UTC_TIMESTAMP()")
        .fetch_json(s.db.pool()).await?;
    let mut n = 0;
    for row in expired {
        if let Some(id) = row["tenant_id"].as_str().and_then(|x| x.parse().ok()) {
            set_tenant_status(s, &t, id, "SUSPENDED", None).await?;
            n += 1;
        }
    }
    Ok(n)
}

pub async fn subscription(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::BillingManage)?;
    let ctx = TenantCtx::from_principal(p);
    let sub = scoped(&ctx, "SELECT status, plan, current_period_end, grace_until FROM subscriptions WHERE tenant_id = :tenant")?
        .fetch_one_json(s.db.pool()).await?;
    let sales = scoped(
        &ctx,
        "SELECT COUNT(*) AS tickets, COALESCE(SUM(grand_total), 0) AS revenue FROM sales_history \
         WHERE tenant_id = :tenant AND payment_time >= DATE_FORMAT(UTC_TIMESTAMP(), '%Y-%m-01')",
    )?
    .fetch_one_json(s.db.pool())
    .await?;
    Ok(Reply::ok(
        json!({"subscription": sub, "plan": p.plan.as_str(), "limits": p.plan.limits(), "usage_this_month": sales}),
    ))
}

async fn stripe_post(s: &AppState, path: &str, form: &[(&str, String)]) -> Result<Value> {
    if s.stripe.api_key.is_empty() {
        return Err(AppError::new(
            kl_core::ErrorKind::Internal,
            "NOT_CONFIGURED",
            "Stripe no configurado.",
        ));
    }
    let resp = s
        .http
        .post(format!("https://api.stripe.com/v1/{path}"))
        .basic_auth(&s.stripe.api_key, Some(""))
        .form(form)
        .send()
        .await
        .map_err(|e| AppError::internal(format!("stripe: {e}")))?;
    let status = resp.status();
    let v: Value = resp
        .json()
        .await
        .map_err(|e| AppError::internal(format!("stripe json: {e}")))?;
    if !status.is_success() {
        return Err(AppError::internal(format!(
            "stripe {status}: {}",
            v["error"]["message"]
        )));
    }
    Ok(v)
}

pub async fn checkout(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::BillingManage)?;
    let plan = r.str("plan").unwrap_or_default();
    let price = s
        .stripe
        .prices
        .get(&plan)
        .ok_or_else(|| AppError::bad_request("Plan no disponible."))?;
    let tenant = p.tenant_id.to_string();
    let base = &s.stripe.public_base_url;
    let v = stripe_post(
        &s,
        "checkout/sessions",
        &[
            ("mode", "subscription".into()),
            ("line_items[0][price]", price.clone()),
            ("line_items[0][quantity]", "1".into()),
            ("client_reference_id", tenant.clone()),
            ("subscription_data[metadata][tenant_id]", tenant.clone()),
            ("metadata[tenant_id]", tenant),
            (
                "success_url",
                format!("{base}/src/php/manager_dashboard.html?billing=ok"),
            ),
            (
                "cancel_url",
                format!("{base}/src/php/manager_dashboard.html?billing=cancel"),
            ),
        ],
    )
    .await?;
    Ok(Reply::ok(json!({"url": v["url"]})))
}

pub async fn portal(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::BillingManage)?;
    let ctx = TenantCtx::from_principal(p);
    let customer = scoped(
        &ctx,
        "SELECT stripe_customer_id FROM subscriptions WHERE tenant_id = :tenant",
    )?
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["stripe_customer_id"].as_str().map(str::to_string))
    .ok_or_else(|| AppError::not_found("Aún no hay una suscripción de pago."))?;
    let v = stripe_post(
        &s,
        "billing_portal/sessions",
        &[
            ("customer", customer),
            (
                "return_url",
                format!(
                    "{}/src/php/manager_dashboard.html",
                    s.stripe.public_base_url
                ),
            ),
        ],
    )
    .await?;
    Ok(Reply::ok(json!({"url": v["url"]})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_secret_never_verifies() {
        let t = 1_700_000_000;
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(b"").unwrap();
        mac.update(format!("{t}.{{}}").as_bytes());
        let sig = hex::encode(mac.finalize().into_bytes());
        assert!(verify_signature(&format!("t={t},v1={sig}"), b"{}", "", t).is_err());
    }

    #[test]
    fn signature_valid_tampered_expired_and_rotation() {
        let body = br#"{"id":"evt_1"}"#;
        let now = 1_800_000_000;
        let h = sign(body, "whsec_test", now);
        assert!(verify_signature(&h, body, "whsec_test", now + 10).is_ok());
        assert!(
            verify_signature(&h, br#"{"id":"evt_2"}"#, "whsec_test", now).is_err(),
            "payload alterado"
        );
        assert!(verify_signature(&h, body, "otro", now).is_err());
        assert!(
            verify_signature(&h, body, "whsec_test", now + 301).is_err(),
            "repetición fuera de ventana"
        );
        let rotated = format!("{h},v1={}", "00".repeat(32));
        assert!(verify_signature(&rotated, body, "whsec_test", now).is_ok());
        assert!(verify_signature("basura", body, "whsec_test", now).is_err());
    }

    #[test]
    fn status_mapping() {
        assert_eq!(tenant_status_for("active"), "ACTIVE");
        assert_eq!(tenant_status_for("past_due"), "GRACE");
        assert_eq!(tenant_status_for("canceled"), "SUSPENDED");
    }
}
