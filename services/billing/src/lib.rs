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
    /// `"{plan}_{periodo}"` → price id de Stripe (p. ej. `pro_monthly`, `pro_annual`).
    /// Los precios son por sucursal (`quantity` = sucursales activas).
    pub prices: HashMap<String, String>,
    pub public_base_url: String,
    /// Implementación (pago único con el primer cobro): `starter`, `pro` y `branch`
    /// (cada sucursal adicional de Pro) → price id. Cadena se cotiza aparte.
    pub setup_prices: HashMap<String, String>,
    /// Cupón de Stripe (50 %, una vez, limitado a la implementación) para el plan anual.
    pub setup_coupon: Option<String>,
    /// Los restaurantes creados antes de esta fecha (`AAAA-MM-DD`) no pagan implementación.
    pub setup_since: Option<String>,
    /// Producción: `kl-stripe-egress` (fuera de la VPC) hace la llamada a Stripe. Sin esto
    /// (desarrollo local) se llama a la API directamente con `api_key`.
    pub egress: Option<(aws_sdk_lambda::Client, String)>,
}

impl StripeConfig {
    pub fn configured(&self) -> bool {
        self.egress.is_some() || !self.api_key.is_empty()
    }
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

pub const INTERVALS: [&str; 2] = ["monthly", "annual"];

fn plan_for_price(cfg: &StripeConfig, price: &str) -> Option<Plan> {
    cfg.prices
        .iter()
        .find(|(_, p)| p.as_str() == price)
        .and_then(|(k, _)| k.split('_').next()?.parse().ok())
}

/// Cargos únicos de implementación para un plan con `quantity` sucursales.
pub fn setup_items(cfg: &StripeConfig, plan: Plan, quantity: u32) -> Vec<(String, u32)> {
    let price = |k: &str| cfg.setup_prices.get(k).cloned();
    let mut items = Vec::new();
    match plan {
        Plan::Starter => items.extend(price("starter").map(|p| (p, 1))),
        Plan::Pro => {
            items.extend(price("pro").map(|p| (p, 1)));
            if quantity > 1 {
                items.extend(price("branch").map(|p| (p, quantity - 1)));
            }
        }
        _ => {}
    }
    items
}

/// Restaurante al que pertenece un objeto de Stripe. Suscripciones y sesiones de Checkout lo
/// traen en su metadata; las facturas, en los detalles de la suscripción que las generó
/// (`parent.subscription_details` desde la API 2025-03-31, `subscription_details` antes).
pub fn tenant_of(obj: &Value) -> Option<TenantId> {
    [
        "/metadata/tenant_id",
        "/client_reference_id",
        "/parent/subscription_details/metadata/tenant_id",
        "/subscription_details/metadata/tenant_id",
    ]
    .iter()
    .find_map(|p| obj.pointer(p)?.as_str()?.parse().ok())
}

/// Plan de una suscripción: por su precio de catálogo o, si es un precio negociado (plan
/// personalizado creado a mano en Stripe), por `metadata.kl_plan` de la suscripción o del precio.
/// La prueba gratuita nunca se asigna por Stripe.
pub fn plan_for_subscription(cfg: &StripeConfig, obj: &Value) -> Option<Plan> {
    let price = obj
        .pointer("/items/data/0/price/id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    plan_for_price(cfg, price)
        .or_else(|| {
            [
                obj.pointer("/metadata/kl_plan"),
                obj.pointer("/items/data/0/price/metadata/kl_plan"),
            ]
            .into_iter()
            .flatten()
            .find_map(|v| v.as_str()?.trim().to_lowercase().parse().ok())
        })
        .filter(|p| *p != Plan::Trial)
}

/// Sucursales a cobrar según el plan: Esencial 1, Pro 1–3, Cadena 4 o más (mínimo 4).
pub fn billable_quantity(plan: Plan, active_branches: u32) -> Result<u32> {
    let branches = active_branches.max(1);
    match plan {
        Plan::Trial => Err(AppError::bad_request("La prueba gratuita no se contrata.")),
        Plan::Enterprise => Ok(branches.max(4)),
        p => match p.limits().max_branches {
            Some(max) if branches > max => Err(AppError::bad_request(format!(
                "Tu restaurante tiene {branches} sucursales; este plan admite hasta {max}."
            ))),
            _ => Ok(branches),
        },
    }
}

/// URL a la que Stripe regresa al gerente: el subdominio desde el que pagó, solo si pertenece
/// al dominio configurado (evita redirecciones abiertas); si no, la URL base.
pub fn return_base(origin: Option<&str>, base: &str) -> String {
    let host = |u: &str| {
        u.strip_prefix("https://")
            .map(|h| h.trim_end_matches('/').to_string())
    };
    if let (Some(o), Some(b)) = (origin.and_then(host), host(base)) {
        let ok = o == b
            || o.strip_suffix(&b).is_some_and(|sub| {
                sub.ends_with('.') && !sub[..sub.len() - 1].contains(['/', '@', ':'])
            });
        if ok {
            return format!("https://{o}");
        }
    }
    base.trim_end_matches('/').to_string()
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
    let tenant = tenant_of(obj);
    let hash = hex::encode(<Sha256 as sha2::Digest>::digest(&raw));

    // Idempotencia: el primero que inserta el id procesa; los reintentos devuelven 200.
    let (inserted, _) = PlatformQuery::new(&t,
        "INSERT IGNORE INTO billing_events (stripe_event_id, type, target_tenant_id, received_at, payload_hash) VALUES (?, ?, ?, UTC_TIMESTAMP(), ?)")
        .bind(id).bind(kind).bind(tenant.map(|x| x.to_string())).bind(hash).execute(s.db.pool()).await?;
    if inserted == 0 {
        // Ya registrado: solo es duplicado si se terminó de procesar. Si un intento anterior
        // falló (p. ej. error de base de datos), el reintento de Stripe lo vuelve a procesar;
        // los manejadores son idempotentes (upserts y cambios de estado).
        let done = PlatformQuery::new(
            &t,
            "SELECT processed_at IS NOT NULL AS done FROM billing_events WHERE stripe_event_id = ?",
        )
        .bind(id)
        .fetch_one_json(s.db.pool())
        .await?
        .and_then(|r| r["done"].as_i64())
        .unwrap_or(1);
        if done != 0 {
            return Ok(Reply::ok(json!({"duplicate": true})));
        }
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
            let plan = plan_for_subscription(&s.stripe, obj);
            // Desde la API 2025-03-31 el periodo vive en cada item de la suscripción.
            let period_end = obj["current_period_end"]
                .as_i64()
                .or_else(|| obj.pointer("/items/data/0/current_period_end")?.as_i64())
                .and_then(|e| chrono::DateTime::from_timestamp(e, 0))
                .map(|d| d.naive_utc());
            // `checkout.session.completed` no trae precio: sin plan conocido se usa el actual del
            // restaurante (la columna no admite NULL y un INSERT con NULL falla aunque sea upsert).
            const UPSERT_WITH_PLAN: &str = "INSERT INTO subscriptions (tenant_id, stripe_customer_id, stripe_subscription_id, status, plan, current_period_end) \
                 VALUES (:tenant, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE stripe_customer_id = COALESCE(VALUES(stripe_customer_id), stripe_customer_id), \
                 stripe_subscription_id = COALESCE(VALUES(stripe_subscription_id), stripe_subscription_id), status = VALUES(status), \
                 plan = VALUES(plan), current_period_end = COALESCE(VALUES(current_period_end), current_period_end)";
            let customer = obj["customer"].as_str().map(str::to_string);
            let sub_id = obj["subscription"]
                .as_str()
                .or(obj["id"]
                    .as_str()
                    .filter(|_| kind.starts_with("customer.subscription")))
                .map(str::to_string);
            let plan_value = match plan {
                Some(p) => p.as_str().to_string(),
                None => PlatformQuery::new(&t, "SELECT plan FROM tenants WHERE tenant_id = ?")
                    .bind(tenant.to_string())
                    .fetch_one_json(s.db.pool())
                    .await?
                    .and_then(|r| r["plan"].as_str().map(str::to_string))
                    .unwrap_or_else(|| Plan::Trial.as_str().to_string()),
            };
            scoped(&ctx, UPSERT_WITH_PLAN)?
                .bind(customer)
                .bind(sub_id)
                .bind(sub_status)
                .bind(plan_value)
                .bind(period_end)
                .execute(s.db.pool())
                .await?;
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
    let sub = scoped(&ctx, "SELECT status, plan, current_period_end, grace_until, stripe_customer_id IS NOT NULL AS has_payment, stripe_subscription_id IS NOT NULL AS has_stripe_subscription FROM subscriptions WHERE tenant_id = :tenant")?
        .fetch_one_json(s.db.pool()).await?;
    let sales = scoped(
        &ctx,
        "SELECT COUNT(*) AS tickets, COALESCE(SUM(grand_total), 0) AS revenue FROM sales_history \
         WHERE tenant_id = :tenant AND payment_time >= DATE_FORMAT(UTC_TIMESTAMP(), '%Y-%m-01')",
    )?
    .fetch_one_json(s.db.pool())
    .await?;
    let branches = scoped(
        &ctx,
        "SELECT COUNT(*) AS n FROM branches WHERE tenant_id = :tenant AND is_active = 1",
    )?
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["n"].as_u64())
    .unwrap_or(1);
    let mut available: Vec<&String> = s.stripe.prices.keys().collect();
    available.sort();
    let setup = setup_applies(&s, &p.tenant_id.to_string(), sub.as_ref()).await?;
    Ok(Reply::ok(json!({
        "subscription": sub, "plan": p.plan.as_str(), "limits": p.plan.limits(),
        "usage_this_month": sales, "branches": branches, "available": available,
        "setup_applies": setup, "setup_annual_discount": s.stripe.setup_coupon.is_some(),
        "configured": s.stripe.configured()
    })))
}

async fn stripe_post(
    s: &AppState,
    op: kl_stripe_egress::Op,
    form: &[(&str, String)],
) -> Result<Value> {
    let not_configured = || {
        AppError::new(
            kl_core::ErrorKind::Internal,
            "NOT_CONFIGURED",
            "Stripe no configurado.",
        )
    };
    let req = kl_stripe_egress::Request {
        op,
        form: form
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    };
    let res = if let Some((lambda, function)) = &s.stripe.egress {
        let out = lambda
            .invoke()
            .function_name(function)
            .payload(aws_sdk_lambda::primitives::Blob::new(serde_json::to_vec(
                &req,
            )?))
            .send()
            .await
            .map_err(|e| AppError::internal(format!("stripe-egress: {e}")))?;
        if let Some(err) = out.function_error() {
            return Err(AppError::internal(format!("stripe-egress: {err}")));
        }
        serde_json::from_slice::<kl_stripe_egress::Response>(
            out.payload().map(|p| p.as_ref()).unwrap_or(b"{}"),
        )
        .map_err(|e| AppError::internal(format!("stripe-egress json: {e}")))?
    } else if !s.stripe.api_key.is_empty() {
        kl_stripe_egress::call(&s.http, &s.stripe.api_key, &req).await
    } else {
        return Err(not_configured());
    };
    match res.status {
        200..=299 => Ok(res.body),
        503 => Err(not_configured()),
        504 => Err(AppError::new(
            kl_core::ErrorKind::Internal,
            "STRIPE_UNAVAILABLE",
            "Stripe no respondió. Intenta de nuevo en un momento.",
        )),
        st => {
            tracing::warn!(status = st, error = %res.body["error"]["message"], "Stripe rechazó la solicitud");
            Err(AppError::internal(format!(
                "stripe {st}: {}",
                res.body["error"]["message"]
            )))
        }
    }
}

pub async fn checkout(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::BillingManage)?;
    let plan_name = r.str("plan").unwrap_or_default();
    let interval = r.str("interval").unwrap_or_else(|| "monthly".into());
    if !INTERVALS.contains(&interval.as_str()) {
        return Err(AppError::bad_request("Periodo no válido."));
    }
    let plan: Plan = plan_name.parse()?;
    let price = s
        .stripe
        .prices
        .get(&format!("{}_{interval}", plan.as_str()))
        .ok_or_else(|| AppError::bad_request("Plan no disponible."))?;
    let ctx = TenantCtx::from_principal(p);
    let current = scoped(&ctx, "SELECT status, stripe_customer_id, stripe_subscription_id FROM subscriptions WHERE tenant_id = :tenant")?
        .fetch_one_json(s.db.pool())
        .await?;
    if let Some(c) = &current
        && c["stripe_subscription_id"].is_string()
        && matches!(
            c["status"].as_str(),
            Some("active" | "trialing" | "past_due")
        )
    {
        return Err(AppError::conflict(
            "ACTIVE_SUBSCRIPTION",
            "Ya tienes una suscripción. Usa «Administrar pago» para cambiarla.",
        ));
    }
    let branches = scoped(
        &ctx,
        "SELECT COUNT(*) AS n FROM branches WHERE tenant_id = :tenant AND is_active = 1",
    )?
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["n"].as_u64())
    .unwrap_or(1) as u32;
    let quantity = billable_quantity(plan, branches)?;
    let tenant = p.tenant_id.to_string();
    let setup = if setup_applies(&s, &tenant, current.as_ref()).await? {
        setup_items(&s.stripe, plan, quantity)
    } else {
        Vec::new()
    };
    let base = return_base(
        r.headers.get("origin").map(String::as_str),
        &s.stripe.public_base_url,
    );
    let mut form: Vec<(&str, String)> = vec![
        ("mode", "subscription".into()),
        ("line_items[0][price]", price.clone()),
        ("line_items[0][quantity]", quantity.to_string()),
        ("client_reference_id", tenant.clone()),
        ("subscription_data[metadata][tenant_id]", tenant.clone()),
        ("metadata[tenant_id]", tenant),
        ("locale", "es-419".into()),
        (
            "success_url",
            format!("{base}/app/manager_billing?billing=ok"),
        ),
        (
            "cancel_url",
            format!("{base}/app/manager_billing?billing=cancel"),
        ),
    ];
    if let Some(customer) = current
        .as_ref()
        .and_then(|c| c["stripe_customer_id"].as_str())
    {
        form.push(("customer", customer.to_string()));
    }
    const ITEM_KEYS: [(&str, &str); 2] = [
        ("line_items[1][price]", "line_items[1][quantity]"),
        ("line_items[2][price]", "line_items[2][quantity]"),
    ];
    for ((price, qty), (kp, kq)) in setup.iter().zip(ITEM_KEYS) {
        form.push((kp, price.clone()));
        form.push((kq, qty.to_string()));
    }
    if !setup.is_empty()
        && interval == "annual"
        && let Some(coupon) = &s.stripe.setup_coupon
    {
        form.push(("discounts[0][coupon]", coupon.clone()));
    }
    let v = stripe_post(&s, kl_stripe_egress::Op::CheckoutSession, &form).await?;
    Ok(Reply::ok(
        json!({"url": v["url"], "quantity": quantity, "setup": !setup.is_empty()}),
    ))
}

/// La implementación se cobra una sola vez: solo si el restaurante nunca ha pagado (no tiene
/// cliente en Stripe) y se dio de alta después de `setup_since`.
async fn setup_applies(s: &AppState, tenant: &str, current: Option<&Value>) -> Result<bool> {
    if s.stripe.setup_prices.is_empty()
        || current.is_some_and(|c| c["stripe_customer_id"].is_string() || truthy(&c["has_payment"]))
    {
        return Ok(false);
    }
    let Some(since) = &s.stripe.setup_since else {
        return Ok(true);
    };
    let t = PlatformToken::system("setup fee");
    Ok(PlatformQuery::new(
        &t,
        "SELECT created_at >= ? AS nuevo FROM tenants WHERE tenant_id = ?",
    )
    .bind(since.clone())
    .bind(tenant.to_string())
    .fetch_one_json(s.db.pool())
    .await?
    .is_some_and(|r| truthy(&r["nuevo"])))
}

fn truthy(v: &Value) -> bool {
    v.as_bool().unwrap_or(false) || v.as_i64().is_some_and(|n| n != 0)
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
        kl_stripe_egress::Op::PortalSession,
        &[
            ("customer", customer),
            (
                "return_url",
                format!(
                    "{}/app/manager_billing",
                    return_base(
                        r.headers.get("origin").map(String::as_str),
                        &s.stripe.public_base_url
                    )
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
    fn quantity_por_plan() {
        assert_eq!(billable_quantity(Plan::Starter, 1).unwrap(), 1);
        assert!(billable_quantity(Plan::Starter, 2).is_err());
        assert_eq!(billable_quantity(Plan::Pro, 0).unwrap(), 1);
        assert_eq!(billable_quantity(Plan::Pro, 3).unwrap(), 3);
        assert!(billable_quantity(Plan::Pro, 4).is_err());
        assert_eq!(billable_quantity(Plan::Enterprise, 2).unwrap(), 4);
        assert_eq!(billable_quantity(Plan::Enterprise, 9).unwrap(), 9);
        assert!(billable_quantity(Plan::Trial, 1).is_err());
    }

    #[test]
    fn implementacion_por_plan() {
        let cfg = StripeConfig {
            setup_prices: [("starter", "imp_e"), ("pro", "imp_p"), ("branch", "imp_s")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        };
        let items = |plan, q| setup_items(&cfg, plan, q);
        assert_eq!(items(Plan::Starter, 1), vec![("imp_e".into(), 1)]);
        assert_eq!(items(Plan::Pro, 1), vec![("imp_p".into(), 1)]);
        assert_eq!(
            items(Plan::Pro, 3),
            vec![("imp_p".into(), 1), ("imp_s".into(), 2)]
        );
        assert!(items(Plan::Enterprise, 5).is_empty(), "Cadena se cotiza");
        assert!(setup_items(&StripeConfig::default(), Plan::Pro, 2).is_empty());
    }

    #[test]
    fn precio_a_plan_con_periodo() {
        let cfg = StripeConfig {
            prices: [
                ("pro_monthly", "price_a"),
                ("pro_annual", "price_b"),
                ("enterprise_annual", "price_c"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
            ..Default::default()
        };
        assert_eq!(plan_for_price(&cfg, "price_a"), Some(Plan::Pro));
        assert_eq!(plan_for_price(&cfg, "price_b"), Some(Plan::Pro));
        assert_eq!(plan_for_price(&cfg, "price_c"), Some(Plan::Enterprise));
        assert_eq!(plan_for_price(&cfg, "price_x"), None);
    }

    #[test]
    fn tenant_en_suscripcion_sesion_y_factura() {
        let t = "bbbbbbbb-0000-4000-8000-000000000002";
        assert!(tenant_of(&json!({"metadata": {"tenant_id": t}})).is_some());
        assert!(tenant_of(&json!({"client_reference_id": t, "metadata": {}})).is_some());
        assert!(tenant_of(&json!({"metadata": {}, "parent": {"subscription_details": {"metadata": {"tenant_id": t}}}})).is_some());
        assert!(
            tenant_of(
                &json!({"metadata": {}, "subscription_details": {"metadata": {"tenant_id": t}}})
            )
            .is_some()
        );
        assert!(tenant_of(&json!({"metadata": {"tenant_id": "no-es-uuid"}})).is_none());
        assert!(tenant_of(&json!({"metadata": {}})).is_none());
    }

    #[test]
    fn plan_personalizado_por_metadata() {
        let cfg = StripeConfig {
            prices: [("pro_monthly", "price_a")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        };
        let sub = |price: &str, meta: Value, price_meta: Value| json!({"metadata": meta, "items": {"data": [{"price": {"id": price, "metadata": price_meta}}]}});
        // Catálogo gana sobre la metadata.
        assert_eq!(
            plan_for_subscription(
                &cfg,
                &sub("price_a", json!({"kl_plan": "enterprise"}), json!({}))
            ),
            Some(Plan::Pro)
        );
        // Precio negociado: metadata de la suscripción o del precio.
        assert_eq!(
            plan_for_subscription(
                &cfg,
                &sub("price_neg", json!({"kl_plan": " Enterprise "}), json!({}))
            ),
            Some(Plan::Enterprise)
        );
        assert_eq!(
            plan_for_subscription(
                &cfg,
                &sub("price_neg", json!({}), json!({"kl_plan": "pro"}))
            ),
            Some(Plan::Pro)
        );
        // Sin metadata, valor inválido o prueba gratuita: no cambia el plan.
        assert_eq!(
            plan_for_subscription(&cfg, &sub("price_neg", json!({}), json!({}))),
            None
        );
        assert_eq!(
            plan_for_subscription(
                &cfg,
                &sub("price_neg", json!({"kl_plan": "gratis"}), json!({}))
            ),
            None
        );
        assert_eq!(
            plan_for_subscription(
                &cfg,
                &sub("price_neg", json!({"kl_plan": "trial"}), json!({}))
            ),
            None
        );
    }

    #[test]
    fn regreso_solo_a_subdominios_propios() {
        let b = "https://kitchenlink.site";
        assert_eq!(
            return_base(Some("https://jacaranda.kitchenlink.site"), b),
            "https://jacaranda.kitchenlink.site"
        );
        assert_eq!(return_base(Some("https://kitchenlink.site"), b), b);
        assert_eq!(return_base(Some("https://evilkitchenlink.site"), b), b);
        assert_eq!(return_base(Some("https://kitchenlink.site.evil.com"), b), b);
        assert_eq!(return_base(Some("http://jacaranda.kitchenlink.site"), b), b);
        assert_eq!(return_base(None, b), b);
    }

    #[test]
    fn status_mapping() {
        assert_eq!(tenant_status_for("active"), "ACTIVE");
        assert_eq!(tenant_status_for("past_due"), "GRACE");
        assert_eq!(tenant_status_for("canceled"), "SUSPENDED");
    }
}
