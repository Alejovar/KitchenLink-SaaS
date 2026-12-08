//! Servicio `tenants`: ciclo de vida del SaaS y superadministración.
//!
//! Alta (Step Functions en AWS; en local, los mismos pasos en línea):
//!   CreateTenantRecord → CreateCognitoAdmin → SeedCatalog → RegisterDirectory → MarkActive
//!   (con Catch → Compensate). Cada paso es idempotente: Step Functions puede reintentarlo.
//! Baja: Suspend → ExportToS3 → DeleteData → DeleteUsers → MarkDeleted.
//!
//! Todo el acceso a `tenants` (tabla global) pasa por `PlatformToken`; los datos del restaurante,
//! por `TenantCtx::system` con el tenant que se está operando.

pub mod data;
pub mod quotes;

use async_trait::async_trait;
use kl_authz::{Permission, Principal};
use kl_core::{AppError, BranchId, EventType, Plan, Result, TenantId};
use kl_db::{Db, PlatformQuery, PlatformToken, ScopedQuery, TenantCtx, scoped};
use kl_ddb::{Directory, TenantEntry};
use kl_http::{Reply, Req, Router, opts};
use kl_reports::Store;
use serde_json::{Value, json};
use std::sync::Arc;

pub const RESERVED_SLUGS: &[&str] = &[
    "www", "api", "admin", "platform", "ws", "app", "static", "docs", "status", "mail", "auth",
];

pub fn valid_slug(s: &str) -> bool {
    (3..=40).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !RESERVED_SLUGS.contains(&s)
}

/// Ejecuta los flujos largos.
#[async_trait]
pub trait Workflows: Send + Sync {
    async fn start_provisioning(&self, input: Value) -> Result<String>;
    async fn start_offboarding(&self, input: Value) -> Result<String>;
}

/// Gestión de identidades (Cognito en AWS; nada en local).
#[async_trait]
pub trait Identity: Send + Sync {
    async fn create_admin(
        &self,
        slug: &str,
        username: &str,
        tenant: TenantId,
        user_id: i64,
        name: &str,
        password: &str,
    ) -> Result<()>;
    async fn delete_tenant_users(&self, slug: &str) -> Result<u32>;
}

pub struct NoIdentity;

#[async_trait]
impl Identity for NoIdentity {
    async fn create_admin(
        &self,
        _: &str,
        _: &str,
        _: TenantId,
        _: i64,
        _: &str,
        _: &str,
    ) -> Result<()> {
        Ok(())
    }
    async fn delete_tenant_users(&self, _: &str) -> Result<u32> {
        Ok(0)
    }
}

/// Freno de formularios públicos de la landing (registro y cotizaciones): por IP y global.
#[async_trait]
pub trait SignupLimiter: Send + Sync {
    async fn allow(&self, ip: &str) -> Result<()>;
    /// Solicitudes de cotización de equipo. Sin límite por omisión (pruebas).
    async fn allow_quote(&self, _ip: &str) -> Result<()> {
        Ok(())
    }
}

/// Sin límite (pruebas y desarrollo local).
pub struct NoSignupLimit;

#[async_trait]
impl SignupLimiter for NoSignupLimit {
    async fn allow(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

/// Días de prueba gratis de un alta pública.
pub const TRIAL_DAYS: i64 = 14;

pub struct AppState {
    pub db: Db,
    pub directory: Arc<Directory>,
    pub workflows: Arc<dyn Workflows>,
    pub identity: Arc<dyn Identity>,
    pub store: Arc<dyn Store>,
    pub events: Arc<kl_events::Publisher>,
    pub signup_limiter: Arc<dyn SignupLimiter>,
    pub quotes: Arc<dyn quotes::QuoteStore>,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("tenants", state)
        .get("/v1/tenants", opts(), list)
        .post("/v1/tenants", opts(), create)
        .get("/v1/tenants/metrics", opts(), metrics)
        .get("/v1/tenants/{id}", opts(), get_one)
        .post("/v1/tenants/{id}/suspend", opts(), |s, r| {
            set_status(s, r, "SUSPENDED")
        })
        .post("/v1/tenants/{id}/reactivate", opts(), |s, r| {
            set_status(s, r, "ACTIVE")
        })
        .post("/v1/tenants/{id}/plan", opts(), change_plan)
        .delete("/v1/tenants/{id}", opts(), offboard)
        .post("/v1/tenants/{id}/export", opts(), export)
        .get("/v1/tenants/{id}/usage", opts(), usage)
        .get("/v1/tenants/{id}/flags", opts(), get_flags)
        .put("/v1/tenants/{id}/flags", opts(), put_flags)
        .get("/v1/tenants/{id}/audit", opts(), audit)
        // Registro público desde la landing (sin sesión): prueba gratis autoservicio.
        .get("/v1/tenants/signup/plans", opts().public(), signup_plans)
        .get("/v1/tenants/signup/check", opts().public(), signup_check)
        .get("/v1/tenants/signup/status", opts().public(), signup_status)
        .post("/v1/tenants/signup", opts().public(), signup)
        // Cotizador de equipo: catálogo y solicitud públicos; bandeja solo para superadmin.
        .get(
            "/v1/tenants/quotes/catalog",
            opts().public(),
            quotes::catalog,
        )
        .post(
            "/v1/tenants/quotes/requests",
            opts().public(),
            quotes::request,
        )
        .get("/v1/tenants/quotes/requests", opts(), quotes::list)
        .put(
            "/v1/tenants/quotes/requests/{qid}",
            opts(),
            quotes::set_status,
        )
        .get("/v1/tenants/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

pub(crate) fn admin(r: &Req) -> Result<(&Principal, PlatformToken)> {
    let p = r.principal()?;
    Ok((p, PlatformToken::from_principal(p)?))
}

fn tenant_param(r: &Req) -> Result<TenantId> {
    r.param("id")?.parse()
}

/// Tenant sobre el que se puede operar (suspender, cambiar plan, flags, baja). El tenant de
/// plataforma queda excluido: suspenderlo o borrarlo dejaría fuera a todos los superadmins.
fn managed_tenant(r: &Req) -> Result<TenantId> {
    let id = tenant_param(r)?;
    if id.is_platform() {
        return Err(AppError::forbidden(
            "El tenant de plataforma no se administra desde aquí.",
        ));
    }
    Ok(id)
}

async fn platform_audit(
    db: &Db,
    t: &PlatformToken,
    actor: &str,
    action: &str,
    target: Option<TenantId>,
    details: Value,
) -> Result<()> {
    PlatformQuery::new(t, "INSERT INTO platform_audit_log (actor, action, target_tenant_id, details) VALUES (?, ?, ?, ?)")
        .bind(actor)
        .bind(action)
        .bind(target.map(|x| x.to_string()))
        .bind(details)
        .execute(db.pool())
        .await?;
    Ok(())
}

async fn tenant_row(db: &Db, t: &PlatformToken, id: TenantId) -> Result<Value> {
    PlatformQuery::new(t, "SELECT tenant_id, slug, name, status, plan, cell, timezone, owner_email, created_at, suspended_at, deleted_at FROM tenants WHERE tenant_id = ?")
        .bind(id.to_string())
        .fetch_one_json(db.pool())
        .await?
        .ok_or_else(|| AppError::not_found("Tenant no encontrado."))
}

pub async fn list(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, t) = admin(&r)?;
    let rows = PlatformQuery::new(&t,
        "SELECT t.tenant_id, t.slug, t.name, t.status, t.plan, t.cell, t.owner_email, t.created_at, t.suspended_at, \
                (SELECT COUNT(*) FROM branches b WHERE b.tenant_id = t.tenant_id AND b.is_active = 1) AS branches, \
                s.status AS billing_status, s.current_period_end, s.grace_until, \
                (SELECT COUNT(*) FROM users u WHERE u.tenant_id = t.tenant_id AND u.status = 'ACTIVO') AS active_users \
         FROM tenants t LEFT JOIN subscriptions s ON s.tenant_id = t.tenant_id \
         WHERE t.tenant_id <> '00000000-0000-0000-0000-000000000000' \
         ORDER BY t.created_at DESC LIMIT 500")
        .fetch_json(s.db.pool())
        .await?;
    Ok(Reply::ok(json!({"tenants": rows})))
}

pub async fn get_one(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, t) = admin(&r)?;
    let id = tenant_param(&r)?;
    let tenant = tenant_row(&s.db, &t, id).await?;
    let subscription = PlatformQuery::new(&t,
        "SELECT status, plan, stripe_customer_id IS NOT NULL AS has_stripe_customer, current_period_end, grace_until, updated_at \
         FROM subscriptions WHERE tenant_id = ?")
        .bind(id.to_string())
        .fetch_one_json(s.db.pool())
        .await?;
    let actions = PlatformQuery::new(
        &t,
        "SELECT id, actor, action, details, created_at FROM platform_audit_log \
         WHERE target_tenant_id = ? ORDER BY id DESC LIMIT 50",
    )
    .bind(id.to_string())
    .fetch_json(s.db.pool())
    .await?;
    Ok(Reply::ok(
        json!({"tenant": tenant, "subscription": subscription, "platform_actions": actions}),
    ))
}

/// Datos de un alta (consola de superadmin o registro público).
struct NewTenant {
    name: String,
    slug: String,
    plan: Plan,
    admin_username: String,
    admin_name: String,
    admin_email: String,
    admin_password: String,
}

pub async fn create(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, t) = admin(&r)?;
    let nt = NewTenant {
        name: r.str("name").unwrap_or_default().trim().to_string(),
        slug: r
            .str("slug")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase(),
        plan: r.str("plan").unwrap_or_else(|| "trial".into()).parse()?,
        admin_username: r.str("admin_username").unwrap_or_else(|| "gerente".into()),
        admin_name: "Gerente".into(),
        admin_email: r.str("admin_email").unwrap_or_default(),
        admin_password: r.str("admin_password").unwrap_or_default(),
    };
    provision(&s, &t, &p.name, nt, json!({})).await
}

/// Valida y arranca el flujo de alta. Lo usan el superadmin y el registro público.
async fn provision(
    s: &AppState,
    t: &PlatformToken,
    actor: &str,
    nt: NewTenant,
    extra_audit: Value,
) -> Result<Reply> {
    let NewTenant {
        name,
        slug,
        plan,
        admin_username,
        admin_name,
        admin_email,
        admin_password,
    } = nt;
    if name.is_empty() || name.chars().count() > 150 {
        return Err(AppError::bad_request("Nombre inválido."));
    }
    if !valid_slug(&slug) {
        return Err(AppError::bad_request(
            "Subdominio inválido (3–40: minúsculas, números y guiones; no reservado).",
        ));
    }
    if admin_password.chars().count() < 8 {
        return Err(AppError::bad_request(
            "La contraseña inicial del gerente debe tener al menos 8 caracteres.",
        ));
    }
    if !admin_email.is_empty() && !valid_email(&admin_email) {
        return Err(AppError::bad_request("Correo inválido."));
    }
    if admin_name.trim().is_empty() || admin_name.chars().count() > 100 {
        return Err(AppError::bad_request("Nombre del responsable inválido."));
    }
    let exists = PlatformQuery::new(t, "SELECT tenant_id FROM tenants WHERE slug = ?")
        .bind(slug.as_str())
        .fetch_one_json(s.db.pool())
        .await?;
    if exists.is_some() {
        return Err(AppError::conflict(
            "SLUG_TAKEN",
            "Ese subdominio ya está en uso.",
        ));
    }
    let tenant_id = TenantId::generate();
    let pw_hash = tokio::task::spawn_blocking(move || bcrypt::hash(admin_password, 10))
        .await
        .map_err(|e| AppError::internal(e.to_string()))?
        .map_err(|e| AppError::internal(e.to_string()))?;
    // La contraseña viaja solo como hash dentro del flujo (nunca en claro en Step Functions).
    let input = json!({"tenant_id": tenant_id, "slug": slug, "name": name, "plan": plan.as_str(), "cell": "c1",
        "admin_username": admin_username, "admin_name": admin_name.trim(), "admin_email": admin_email,
        "admin_password_hash": pw_hash, "requested_by": actor});
    let mut details = json!({"slug": slug, "plan": plan.as_str()});
    if let (Some(d), Some(extra)) = (details.as_object_mut(), extra_audit.as_object()) {
        d.extend(extra.clone());
    }
    platform_audit(
        &s.db,
        t,
        actor,
        "tenant.create_requested",
        Some(tenant_id),
        details,
    )
    .await?;
    let execution = s.workflows.start_provisioning(input).await?;
    Ok(
        Reply::ok(
            json!({"tenant_id": tenant_id, "execution": execution, "status": "PROVISIONING"}),
        )
        .status(202),
    )
}

pub(crate) fn valid_email(e: &str) -> bool {
    let e = e.trim();
    match e.split_once('@') {
        Some((user, host)) => {
            !user.is_empty()
                && host.contains('.')
                && !host.starts_with('.')
                && !host.ends_with('.')
                && e.len() <= 254
                && !e.chars().any(|c| c.is_whitespace() || c == '<' || c == '>')
        }
        None => false,
    }
}

/// Catálogo público de planes (precios en MXN sin IVA, límites y días de prueba).
pub async fn signup_plans(_: Arc<AppState>, _: Req) -> Result<Reply> {
    let plans: Vec<Value> = Plan::ALL
        .iter()
        .map(|p| json!({"plan": p.as_str(), "price": p.price(), "limits": p.limits()}))
        .collect();
    Ok(Reply::ok(
        json!({"currency": "MXN", "tax_included": false, "trial_days": TRIAL_DAYS, "plans": plans}),
    )
    .header("cache-control", "public, max-age=300"))
}

/// ¿Está libre el subdominio? (no revela nada más que lo que ya es público por DNS).
pub async fn signup_check(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let slug = r
        .str("slug")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !valid_slug(&slug) {
        return Ok(Reply::ok(
            json!({"slug": slug, "available": false, "reason": "invalid"}),
        ));
    }
    let taken = s.directory.by_slug(&slug).await?.is_some();
    Ok(Reply::ok(
        json!({"slug": slug, "available": !taken, "reason": if taken { "taken" } else { "" }}),
    ))
}

/// Estado del alta para la pantalla de espera (PROVISIONING → ACTIVE).
pub async fn signup_status(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let slug = r
        .str("slug")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let status = match s.directory.by_slug(&slug).await? {
        Some(e) => e.status,
        None => "PENDING".into(),
    };
    Ok(Reply::ok(json!({"slug": slug, "status": status})))
}

/// IP del visitante: CloudFront la pasa en `cloudfront-viewer-address` (`ip:puerto`).
pub(crate) fn client_ip(r: &Req) -> String {
    r.headers
        .get("cloudfront-viewer-address")
        .and_then(|v| {
            v.rsplit_once(':')
                .map(|(ip, _)| ip.trim_matches(['[', ']']).to_string())
        })
        .or_else(|| r.source_ip.clone())
        .unwrap_or_else(|| "unknown".into())
}

/// Registro público: crea el restaurante en plan Prueba con su usuario gerente.
pub async fn signup(s: Arc<AppState>, r: Req) -> Result<Reply> {
    // Campo trampa: los humanos no lo ven; los bots suelen llenarlo.
    if !r.str("website").unwrap_or_default().is_empty() {
        return Err(AppError::bad_request("Solicitud inválida."));
    }
    if r.field("accept_terms").and_then(Value::as_bool) != Some(true) {
        return Err(AppError::bad_request(
            "Debes aceptar los términos y el aviso de privacidad.",
        ));
    }
    let email = r.str("email").unwrap_or_default().trim().to_string();
    if !valid_email(&email) {
        return Err(AppError::bad_request("Correo inválido."));
    }
    let interest = r.str("plan_interest").unwrap_or_else(|| "pro".into());
    let interest: Plan = interest.parse().unwrap_or(Plan::Pro);
    s.signup_limiter.allow(&client_ip(&r)).await?;
    let t = PlatformToken::system("registro público (prueba gratis)");
    let nt = NewTenant {
        name: r
            .str("restaurant_name")
            .unwrap_or_default()
            .trim()
            .to_string(),
        slug: r
            .str("slug")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase(),
        plan: Plan::Trial,
        admin_username: "gerente".into(),
        admin_name: r.str("owner_name").unwrap_or_default(),
        admin_email: email,
        admin_password: r.str("password").unwrap_or_default(),
    };
    let slug = nt.slug.clone();
    provision(
        &s,
        &t,
        "signup",
        nt,
        json!({"source": "landing", "plan_interest": interest.as_str()}),
    )
    .await?;
    Ok(Reply::ok(json!({
        "slug": slug, "status": "PROVISIONING", "username": "gerente", "trial_days": TRIAL_DAYS,
    }))
    .status(202))
}

pub async fn set_status(s: Arc<AppState>, r: Req, status: &'static str) -> Result<Reply> {
    let (p, t) = admin(&r)?;
    let id = managed_tenant(&r)?;
    let row = tenant_row(&s.db, &t, id).await?;
    let (n, _) = PlatformQuery::new(&t,
        "UPDATE tenants SET status = ?, suspended_at = IF(? = 'SUSPENDED', UTC_TIMESTAMP(), NULL) WHERE tenant_id = ? AND status IN ('ACTIVE', 'GRACE', 'SUSPENDED')")
        .bind(status).bind(status).bind(id.to_string()).execute(s.db.pool()).await?;
    if n == 0 {
        return Err(AppError::conflict(
            "INVALID_STATE",
            "El tenant no está en un estado que permita el cambio.",
        ));
    }
    s.directory.put(&entry_from(&row, status)?).await?;
    platform_audit(
        &s.db,
        &t,
        &p.name,
        if status == "SUSPENDED" {
            "tenant.suspended"
        } else {
            "tenant.reactivated"
        },
        Some(id),
        json!({"reason": r.str("reason")}),
    )
    .await?;
    // Evento en el bus para facturación/observabilidad.
    let ctx = TenantCtx::system(id, BranchId(1), "status change");
    let mut tx = s.db.begin().await?;
    let ev = kl_events::stage(
        &mut tx,
        &ctx,
        if status == "SUSPENDED" {
            EventType::TenantSuspended
        } else {
            EventType::TenantProvisioned
        },
        None,
        json!({"status": status}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::message(format!("Tenant {status}.")))
}

fn entry_from(row: &Value, status: &str) -> Result<TenantEntry> {
    Ok(TenantEntry {
        tenant_id: row["tenant_id"].as_str().unwrap_or_default().parse()?,
        slug: row["slug"].as_str().unwrap_or_default().to_string(),
        cell: row["cell"].as_str().unwrap_or("c1").to_string(),
        status: status.to_string(),
        plan: row["plan"].as_str().unwrap_or("trial").parse()?,
    })
}

pub async fn change_plan(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, t) = admin(&r)?;
    let id = managed_tenant(&r)?;
    let plan: Plan = r.str("plan").unwrap_or_default().parse()?;
    apply_plan(&s.db, &s.directory, &t, id, plan).await?;
    platform_audit(
        &s.db,
        &t,
        &p.name,
        "tenant.plan_changed",
        Some(id),
        json!({"plan": plan.as_str()}),
    )
    .await?;
    Ok(Reply::message("Plan actualizado."))
}

/// Cambia el plan en BD y directorio (lo usa también facturación).
pub async fn apply_plan(
    db: &Db,
    dir: &Directory,
    t: &PlatformToken,
    id: TenantId,
    plan: Plan,
) -> Result<()> {
    PlatformQuery::new(t, "UPDATE tenants SET plan = ? WHERE tenant_id = ?")
        .bind(plan.as_str())
        .bind(id.to_string())
        .execute(db.pool())
        .await?;
    let row = tenant_row(db, t, id).await?;
    dir.put(&entry_from(
        &row,
        row["status"].as_str().unwrap_or("ACTIVE"),
    )?)
    .await
}

pub async fn offboard(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, t) = admin(&r)?;
    let id = managed_tenant(&r)?;
    if r.str("confirm_slug").as_deref() != tenant_row(&s.db, &t, id).await?["slug"].as_str() {
        return Err(AppError::bad_request(
            "Confirma la baja enviando confirm_slug con el subdominio del tenant.",
        ));
    }
    platform_audit(
        &s.db,
        &t,
        &p.name,
        "tenant.delete_requested",
        Some(id),
        json!({}),
    )
    .await?;
    let execution = s
        .workflows
        .start_offboarding(json!({"tenant_id": id, "requested_by": p.name}))
        .await?;
    Ok(Reply::ok(json!({"execution": execution, "status": "DELETING"})).status(202))
}

/// Exportación completa (portabilidad) a JSON por tabla. Devuelve la llave en el almacén.
pub async fn export_tenant(db: &Db, store: &dyn Store, id: TenantId) -> Result<String> {
    let ctx = TenantCtx::system(id, BranchId(1), "tenant export");
    let mut doc = serde_json::Map::new();
    for (table, sel, _) in data::TENANT_TABLES {
        if sel.is_empty() {
            continue;
        }
        let rows = ScopedQuery::new(&ctx, sel)?.fetch_json(db.pool()).await?;
        doc.insert(table.to_string(), Value::Array(rows));
    }
    let key = format!(
        "{id}/exports/export-{}.json",
        chrono::Utc::now().format("%Y%m%dT%H%M%SZ")
    );
    store
        .put(
            &key,
            serde_json::to_vec(&Value::Object(doc))
                .map_err(|e| AppError::internal(e.to_string()))?,
        )
        .await?;
    Ok(key)
}

pub async fn export(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, t) = admin(&r)?;
    let id = tenant_param(&r)?;
    tenant_row(&s.db, &t, id).await?;
    let key = export_tenant(&s.db, s.store.as_ref(), id).await?;
    platform_audit(
        &s.db,
        &t,
        &p.name,
        "data.exported",
        Some(id),
        json!({"key": key}),
    )
    .await?;
    Ok(Reply::ok(
        json!({"key": key, "download_url": s.store.url(&key).await?}),
    ))
}

pub async fn usage(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, t) = admin(&r)?;
    let id = tenant_param(&r)?;
    let row = tenant_row(&s.db, &t, id).await?;
    let ctx = TenantCtx::system(id, BranchId(1), "usage");
    let n = |sql: &'static str| {
        let (db, ctx) = (s.db.clone(), ctx);
        async move {
            Ok::<i64, AppError>(
                ScopedQuery::new(&ctx, sql)?
                    .fetch_one_json(db.pool())
                    .await?
                    .and_then(|r| r["n"].as_i64())
                    .unwrap_or(0),
            )
        }
    };
    let users =
        n("SELECT COUNT(*) AS n FROM users WHERE tenant_id = :tenant AND status = 'ACTIVO'")
            .await?;
    let tables = n("SELECT COUNT(*) AS n FROM restaurant_tables WHERE tenant_id = :tenant").await?;
    let sales = n("SELECT COUNT(*) AS n FROM sales_history WHERE tenant_id = :tenant AND payment_time >= UTC_TIMESTAMP() - INTERVAL 30 DAY").await?;
    let counters = scoped(&ctx, "SELECT period, metric, value FROM usage_counters WHERE tenant_id = :tenant ORDER BY period DESC LIMIT 24")?
        .fetch_json(s.db.pool()).await?;
    let plan: Plan = row["plan"].as_str().unwrap_or("trial").parse()?;
    Ok(Reply::ok(
        json!({"plan": plan.as_str(), "limits": plan.limits(), "active_users": users, "active_tables": tables,
                        "sales_last_30d": sales, "counters": counters}),
    ))
}

pub const KNOWN_FLAGS: &[&str] = &[
    "facial_login",
    "offline_agent",
    "realtime_ws",
    "cfdi_invoicing",
    "reports_async_only",
];

pub async fn get_flags(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, _t) = admin(&r)?;
    let ctx = TenantCtx::system(tenant_param(&r)?, BranchId(1), "flags");
    let rows = scoped(&ctx, "SELECT flag, enabled, updated_at FROM feature_flags WHERE tenant_id = :tenant ORDER BY flag")?.fetch_json(s.db.pool()).await?;
    Ok(Reply::ok(json!({"flags": rows, "known": KNOWN_FLAGS})))
}

pub async fn put_flags(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, t) = admin(&r)?;
    let id = managed_tenant(&r)?;
    let ctx = TenantCtx::system(id, BranchId(1), "flags");
    let flags = r
        .field("flags")
        .and_then(|f| f.as_object())
        .cloned()
        .ok_or_else(|| AppError::bad_request("flags requerido"))?;
    for (k, v) in &flags {
        if !KNOWN_FLAGS.contains(&k.as_str()) {
            return Err(AppError::bad_request(format!("Flag desconocido: {k}")));
        }
        scoped(&ctx, "INSERT INTO feature_flags (tenant_id, branch_id, flag, enabled) VALUES (:tenant, 0, ?, ?) ON DUPLICATE KEY UPDATE enabled = VALUES(enabled)")?
            .bind(k.as_str()).bind(v.as_bool().unwrap_or(false)).execute(s.db.pool()).await?;
    }
    platform_audit(
        &s.db,
        &t,
        &p.name,
        "tenant.flags_changed",
        Some(id),
        Value::Object(flags),
    )
    .await?;
    Ok(Reply::message("Flags actualizados."))
}

pub async fn audit(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::AuditView)?;
    let id = tenant_param(&r)?;
    // Un gerente solo puede ver la auditoría de su propio tenant.
    if !p.tenant_id.is_platform() && p.tenant_id != id {
        return Err(AppError::forbidden("Acceso denegado."));
    }
    let ctx = TenantCtx::system(id, BranchId(1), "audit view");
    let rows = scoped(&ctx,
        "SELECT id, actor_user_id, action, entity, entity_id, details, created_at AS created_at_raw, prev_hash, hash \
         FROM audit_log WHERE tenant_id = :tenant ORDER BY id ASC")?.fetch_json(s.db.pool()).await?;
    let integrity = kl_db::audit::verify_chain(&rows, &id.as_db());
    let last: Vec<&Value> = rows.iter().rev().take(200).collect();
    Ok(Reply::ok(json!({"entries": last, "total": rows.len(),
        "chain_ok": integrity.is_ok(), "first_broken_index": integrity.err()})))
}

pub async fn metrics(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, t) = admin(&r)?;
    let by_status = PlatformQuery::new(
        &t,
        "SELECT status, plan, COUNT(*) AS n FROM tenants \
         WHERE tenant_id <> '00000000-0000-0000-0000-000000000000' GROUP BY status, plan",
    )
    .fetch_json(s.db.pool())
    .await?;
    let sales = PlatformQuery::new(&t,
        "SELECT t.slug, COUNT(sh.sale_id) AS sales_24h, COALESCE(SUM(sh.grand_total), 0) AS revenue_24h \
         FROM tenants t LEFT JOIN sales_history sh ON sh.tenant_id = t.tenant_id AND sh.payment_time >= UTC_TIMESTAMP() - INTERVAL 1 DAY \
         WHERE t.tenant_id <> '00000000-0000-0000-0000-000000000000' \
         GROUP BY t.slug ORDER BY sales_24h DESC LIMIT 100")
        .fetch_json(s.db.pool()).await?;
    let signups = PlatformQuery::new(&t,
        "SELECT DATE(created_at) AS day, COUNT(*) AS n FROM tenants \
         WHERE created_at >= UTC_TIMESTAMP() - INTERVAL 30 DAY AND tenant_id <> '00000000-0000-0000-0000-000000000000' \
         GROUP BY DATE(created_at) ORDER BY day")
        .fetch_json(s.db.pool())
        .await?;
    let recent = PlatformQuery::new(
        &t,
        "SELECT a.id, a.actor, a.action, a.created_at, t.slug, t.name \
         FROM platform_audit_log a LEFT JOIN tenants t ON t.tenant_id = a.target_tenant_id \
         ORDER BY a.id DESC LIMIT 25",
    )
    .fetch_json(s.db.pool())
    .await?;
    // Ingreso recurrente de lista (MXN sin IVA): clientes que facturan (activos y en gracia),
    // por plan y sucursales activas. Cadena se cuenta a su precio "desde" (estimado).
    let billable = PlatformQuery::new(&t,
        "SELECT t.plan, (SELECT COUNT(*) FROM branches b WHERE b.tenant_id = t.tenant_id AND b.is_active = 1) AS branches \
         FROM tenants t WHERE t.status IN ('ACTIVE', 'GRACE') AND t.tenant_id <> '00000000-0000-0000-0000-000000000000'")
        .fetch_json(s.db.pool())
        .await?;
    let mut by_plan = serde_json::Map::new();
    let (mut mrr, mut paying, mut estimated) = (0u64, 0u64, false);
    for row in &billable {
        let plan: Plan = row["plan"].as_str().unwrap_or("trial").parse()?;
        let branches = row["branches"].as_u64().unwrap_or(1) as u32;
        let amount = u64::from(plan.monthly_mxn(branches));
        if amount > 0 {
            paying += 1;
            estimated |= plan.price().negotiable;
        }
        mrr += amount;
        let e = by_plan.entry(plan.as_str()).or_insert(json!(0));
        *e = json!(e.as_u64().unwrap_or(0) + amount);
    }
    let catalog: Vec<Value> = Plan::ALL
        .iter()
        .map(|p| json!({"plan": p.as_str(), "price": p.price(), "limits": p.limits()}))
        .collect();
    Ok(Reply::ok(json!({
        "tenants": by_status, "activity": sales, "signups": signups, "recent_actions": recent,
        "revenue": {"currency": "MXN", "tax_included": false, "mrr": mrr, "arr": mrr * 12,
                    "paying_tenants": paying, "estimated": estimated, "by_plan": by_plan},
        "catalog": catalog,
    })))
}

// ───────────────────────── Pasos de los flujos (Step Functions) ─────────────────────────

pub struct StepDeps {
    pub db: Db,
    pub directory: Arc<Directory>,
    pub identity: Arc<dyn Identity>,
    pub store: Arc<dyn Store>,
}

fn sv(input: &Value, k: &str) -> Result<String> {
    input[k]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| AppError::bad_request(format!("falta {k}")))
}

/// Ejecuta un paso. Devuelve la entrada enriquecida (Step Functions la pasa al siguiente).
/// Tarea programada diaria (`{"task": "export_audit", "day": "YYYY-MM-DD"}`; por omisión, ayer
/// UTC): copia la auditoría de cada tenant a un bucket S3 con Object Lock. Por tenant y día deja
/// `audit/{tenant}/{día}.ndjson` y un manifiesto con conteo, rango de ids, `first_prev_hash`,
/// `last_hash`, SHA-256 del archivo y si la cadena verificó. La continuidad entre días se
/// comprueba encadenando manifiestos (el `first_prev_hash` de un día = `last_hash` del anterior).
/// Si la cadena no verifica se exporta igual (es evidencia) y se registra un error.
pub async fn export_audit(db: &Db, store: &dyn Store, day: Option<&str>) -> Result<Value> {
    let day = match day {
        Some(d) => chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
            .map_err(|_| AppError::bad_request("day debe ser YYYY-MM-DD"))?,
        None => (chrono::Utc::now() - chrono::Duration::days(1)).date_naive(),
    }
    .format("%Y-%m-%d")
    .to_string();
    let t = PlatformToken::system("exportación de auditoría");
    let tenants = PlatformQuery::new(&t, "SELECT tenant_id FROM tenants ORDER BY tenant_id")
        .fetch_json(db.pool())
        .await?;
    let mut summary = vec![];
    for row in tenants {
        let Some(tid) = row["tenant_id"].as_str() else {
            continue;
        };
        let Ok(id) = tid.parse::<TenantId>() else {
            continue;
        };
        let ctx = TenantCtx::system(id, BranchId(1), "audit export");
        let rows = scoped(&ctx,
            "SELECT id, branch_id, actor_user_id, action, entity, entity_id, details, created_at AS created_at_raw, prev_hash, hash \
             FROM audit_log WHERE tenant_id = :tenant AND created_at >= ? AND created_at < ? ORDER BY id ASC")?
            .bind(format!("{day} 00:00:00"))
            .bind(format!("{day} 99"))
            .fetch_json(db.pool())
            .await?;
        if rows.is_empty() {
            continue;
        }
        let first_prev = rows[0]["prev_hash"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let verified = kl_db::audit::verify_segment(&rows, &id.as_db(), &first_prev);
        if let Err(i) = &verified {
            tracing::error!(tenant = tid, day, index = i, "cadena de auditoría rota");
        }
        let mut body = Vec::new();
        for r in &rows {
            body.extend_from_slice(serde_json::to_string(r).unwrap_or_default().as_bytes());
            body.push(b'\n');
        }
        let digest = {
            use sha2::Digest;
            hex::encode(sha2::Sha256::digest(&body))
        };
        let manifest = json!({
            "tenant_id": tid, "day": day, "count": rows.len(),
            "first_id": rows[0]["id"], "last_id": rows[rows.len() - 1]["id"],
            "first_prev_hash": first_prev,
            "last_hash": rows[rows.len() - 1]["hash"],
            "chain_ok": verified.is_ok(), "first_broken_index": verified.err(),
            "ndjson_sha256": digest, "hash_format": "kl_db::audit::entry_hash v1",
        });
        store
            .put(&format!("audit/{tid}/{day}.ndjson"), body)
            .await?;
        store
            .put(
                &format!("audit/{tid}/{day}.manifest.json"),
                serde_json::to_vec_pretty(&manifest).unwrap_or_default(),
            )
            .await?;
        summary.push(manifest);
    }
    Ok(json!({"day": day, "tenants": summary}))
}

/// Tarea programada diaria (`{"task": "purge_expired_biometrics"}`): borra las plantillas
/// faciales cuya retención venció (baja del empleado + N días; ver privacidad biométrica).
/// Es cross-tenant por diseño y deja constancia en `platform_audit_log`.
pub async fn purge_expired_biometrics(db: &Db) -> Result<u64> {
    let t = PlatformToken::system("purga de biometría vencida");
    let (n, _) = PlatformQuery::new(
        &t,
        "DELETE FROM face_templates WHERE expires_at IS NOT NULL AND expires_at <= UTC_TIMESTAMP()",
    )
    .execute(db.pool())
    .await?;
    if n > 0 {
        PlatformQuery::new(
            &t,
            "INSERT INTO platform_audit_log (actor, action, target_tenant_id, details, created_at) \
             VALUES ('system', 'biometric.purge', NULL, JSON_OBJECT('deleted', ?), UTC_TIMESTAMP())",
        )
        .bind(n as i64)
        .execute(db.pool())
        .await?;
    }
    tracing::info!(deleted = n, "purga de plantillas faciales vencidas");
    Ok(n)
}

pub async fn run_step(d: &StepDeps, step: &str, mut input: Value) -> Result<Value> {
    let t = PlatformToken::system("tenant workflow");
    let tenant: TenantId = sv(&input, "tenant_id")?.parse()?;
    let ctx = TenantCtx::system(tenant, BranchId(1), "tenant workflow");
    tracing::info!(step, %tenant, "paso de flujo de tenant");
    match step {
        "CreateTenantRecord" => {
            PlatformQuery::new(&t, "INSERT IGNORE INTO tenants (tenant_id, slug, name, status, plan, cell, owner_email) VALUES (?, ?, ?, 'PROVISIONING', ?, ?, ?)")
                .bind(tenant.to_string()).bind(sv(&input, "slug")?).bind(sv(&input, "name")?).bind(sv(&input, "plan")?)
                .bind(sv(&input, "cell")?).bind(input["admin_email"].as_str().map(str::to_string)).execute(d.db.pool()).await?;
            scoped(&ctx, "INSERT IGNORE INTO branches (tenant_id, branch_id, name) VALUES (:tenant, 1, 'Matriz')")?.execute(d.db.pool()).await?;
            // La prueba gratis vence a los TRIAL_DAYS días (informativo para facturación).
            scoped(&ctx, "INSERT IGNORE INTO subscriptions (tenant_id, status, plan, current_period_end) VALUES (:tenant, 'trialing', ?, IF(? = 'trial', UTC_TIMESTAMP() + INTERVAL ? DAY, NULL))")?
                .bind(sv(&input, "plan")?).bind(sv(&input, "plan")?).bind(TRIAL_DAYS).execute(d.db.pool()).await?;
        }
        "CreateCognitoAdmin" => {
            let username = sv(&input, "admin_username")?;
            let existing = scoped(
                &ctx,
                "SELECT id FROM users WHERE tenant_id = :tenant AND user = ?",
            )?
            .bind(username.as_str())
            .fetch_one_json(d.db.pool())
            .await?;
            let id = match existing {
                Some(u) => u["id"].as_i64().unwrap_or(0),
                None => scoped(&ctx, "INSERT INTO users (tenant_id, branch_id, user, password, name, rol_id, status) VALUES (:tenant, 1, ?, ?, ?, 1, 'ACTIVO')")?
                    .bind(username.as_str()).bind(sv(&input, "admin_password_hash")?)
                    .bind(input["admin_name"].as_str().unwrap_or("Gerente").to_string())
                    .execute(d.db.pool()).await?.1 as i64,
            };
            // En Cognito el primer login usa el trigger de migración (valida contra el hash de la BD),
            // así no hace falta mover la contraseña en claro por el flujo.
            d.identity
                .create_admin(
                    &sv(&input, "slug")?,
                    &username,
                    tenant,
                    id,
                    input["admin_name"].as_str().unwrap_or("Gerente"),
                    "",
                )
                .await?;
            input["admin_user_id"] = json!(id);
        }
        "SeedCatalog" => {
            for (name, area, order) in [("Platillos", "COCINA", 10), ("Bebidas", "BARRA", 20)] {
                scoped(&ctx, "INSERT IGNORE INTO menu_categories (tenant_id, branch_id, category_name, display_order, preparation_area) VALUES (:tenant, 1, ?, ?, ?)")?
                    .bind(name).bind(order).bind(area).execute(d.db.pool()).await?;
            }
            let count = scoped(
                &ctx,
                "SELECT COUNT(*) AS n FROM tables WHERE tenant_id = :tenant",
            )?
            .fetch_one_json(d.db.pool())
            .await?
            .and_then(|r| r["n"].as_i64())
            .unwrap_or(0);
            if count == 0 {
                for i in 1..=10 {
                    scoped(&ctx, "INSERT INTO tables (tenant_id, branch_id, table_name) VALUES (:tenant, 1, ?)")?
                        .bind(format!("Mesa {i}")).execute(d.db.pool()).await?;
                }
            }
        }
        "RegisterDirectory" => {
            d.directory
                .put(&TenantEntry {
                    tenant_id: tenant,
                    slug: sv(&input, "slug")?,
                    cell: sv(&input, "cell")?,
                    status: "PROVISIONING".into(),
                    plan: sv(&input, "plan")?.parse()?,
                })
                .await?;
        }
        "MarkActive" => {
            PlatformQuery::new(
                &t,
                "UPDATE tenants SET status = 'ACTIVE' WHERE tenant_id = ?",
            )
            .bind(tenant.to_string())
            .execute(d.db.pool())
            .await?;
            let row = tenant_row(&d.db, &t, tenant).await?;
            d.directory.put(&entry_from(&row, "ACTIVE")?).await?;
            platform_audit(
                &d.db,
                &t,
                "workflow",
                "tenant.provisioned",
                Some(tenant),
                json!({}),
            )
            .await?;
        }
        "Compensate" => {
            // Deshace un alta fallida (idempotente).
            for (_, _, del) in data::TENANT_TABLES {
                if !del.is_empty() {
                    ScopedQuery::new(&ctx, del)?.execute(d.db.pool()).await?;
                }
            }
            if let Ok(slug) = sv(&input, "slug") {
                let _ = d.identity.delete_tenant_users(&slug).await;
                let _ = d
                    .directory
                    .delete(&TenantEntry {
                        tenant_id: tenant,
                        slug,
                        cell: "c1".into(),
                        status: String::new(),
                        plan: Plan::Trial,
                    })
                    .await;
            }
            PlatformQuery::new(
                &t,
                "DELETE FROM tenants WHERE tenant_id = ? AND status = 'PROVISIONING'",
            )
            .bind(tenant.to_string())
            .execute(d.db.pool())
            .await?;
            platform_audit(
                &d.db,
                &t,
                "workflow",
                "tenant.provisioning_compensated",
                Some(tenant),
                input["error"].clone(),
            )
            .await?;
        }
        "Suspend" => {
            PlatformQuery::new(
                &t,
                "UPDATE tenants SET status = 'DELETING' WHERE tenant_id = ?",
            )
            .bind(tenant.to_string())
            .execute(d.db.pool())
            .await?;
            let row = tenant_row(&d.db, &t, tenant).await?;
            input["slug"] = row["slug"].clone();
            d.directory.put(&entry_from(&row, "DELETING")?).await?;
        }
        "ExportToS3" => {
            input["export_key"] = json!(export_tenant(&d.db, d.store.as_ref(), tenant).await?);
        }
        "DeleteData" => {
            let mut deleted = 0u64;
            for (_, _, del) in data::TENANT_TABLES {
                if !del.is_empty() {
                    deleted += ScopedQuery::new(&ctx, del)?.execute(d.db.pool()).await?.0;
                }
            }
            input["rows_deleted"] = json!(deleted);
        }
        "DeleteUsers" => {
            input["identities_deleted"] =
                json!(d.identity.delete_tenant_users(&sv(&input, "slug")?).await?);
        }
        "MarkDeleted" => {
            PlatformQuery::new(&t, "UPDATE tenants SET status = 'DELETED', deleted_at = UTC_TIMESTAMP() WHERE tenant_id = ?")
                .bind(tenant.to_string()).execute(d.db.pool()).await?;
            let row = tenant_row(&d.db, &t, tenant).await?;
            d.directory.delete(&entry_from(&row, "DELETED")?).await?;
            platform_audit(
                &d.db,
                &t,
                "workflow",
                "tenant.deleted",
                Some(tenant),
                json!({"export_key": input["export_key"]}),
            )
            .await?;
        }
        other => return Err(AppError::bad_request(format!("paso desconocido: {other}"))),
    }
    Ok(input)
}

pub const PROVISION_STEPS: [&str; 5] = [
    "CreateTenantRecord",
    "CreateCognitoAdmin",
    "SeedCatalog",
    "RegisterDirectory",
    "MarkActive",
];
pub const OFFBOARD_STEPS: [&str; 5] = [
    "Suspend",
    "ExportToS3",
    "DeleteData",
    "DeleteUsers",
    "MarkDeleted",
];

/// Local: ejecuta los pasos en línea (mismo código que en Step Functions).
pub struct InlineWorkflows {
    pub deps: Arc<StepDeps>,
}

#[async_trait]
impl Workflows for InlineWorkflows {
    async fn start_provisioning(&self, input: Value) -> Result<String> {
        let mut cur = input;
        for step in PROVISION_STEPS {
            match run_step(&self.deps, step, cur.clone()).await {
                Ok(next) => cur = next,
                Err(e) => {
                    cur["error"] = json!(e.to_string());
                    run_step(&self.deps, "Compensate", cur).await?;
                    return Err(e);
                }
            }
        }
        Ok("inline".into())
    }
    async fn start_offboarding(&self, input: Value) -> Result<String> {
        let mut cur = input;
        for step in OFFBOARD_STEPS {
            cur = run_step(&self.deps, step, cur).await?;
        }
        Ok("inline".into())
    }
}

/// AWS: inicia la ejecución de la máquina de estados.
pub struct SfnWorkflows {
    pub client: aws_sdk_sfn::Client,
    pub provision_arn: String,
    pub offboard_arn: String,
}

#[async_trait]
impl Workflows for SfnWorkflows {
    async fn start_provisioning(&self, input: Value) -> Result<String> {
        let name = format!("prov-{}", input["tenant_id"].as_str().unwrap_or_default());
        self.client
            .start_execution()
            .state_machine_arn(&self.provision_arn)
            .name(name)
            .input(input.to_string())
            .send()
            .await
            .map(|o| o.execution_arn().to_string())
            .map_err(|e| AppError::internal(format!("sfn: {e}")))
    }
    async fn start_offboarding(&self, input: Value) -> Result<String> {
        let name = format!(
            "off-{}-{}",
            input["tenant_id"].as_str().unwrap_or_default(),
            chrono::Utc::now().timestamp()
        );
        self.client
            .start_execution()
            .state_machine_arn(&self.offboard_arn)
            .name(name)
            .input(input.to_string())
            .send()
            .await
            .map(|o| o.execution_arn().to_string())
            .map_err(|e| AppError::internal(format!("sfn: {e}")))
    }
}

/// Cognito (AWS).
pub struct CognitoIdentity {
    pub client: aws_sdk_cognitoidentityprovider::Client,
    pub pool: String,
}

#[async_trait]
impl Identity for CognitoIdentity {
    /// No crea nada en Cognito. Un usuario creado aquí quedaría en FORCE_CHANGE_PASSWORD y sin
    /// contraseña, y como ya existe, Cognito nunca invocaría el trigger de migración: el gerente
    /// no podría entrar. El primer login lo hace `UserMigration_Authentication`, que valida contra
    /// el hash bcrypt de la BD y fija los atributos (tenant, sucursal, rol). Ver ADR-0004.
    async fn create_admin(
        &self,
        _slug: &str,
        _username: &str,
        _tenant: TenantId,
        _user_id: i64,
        _name: &str,
        _password: &str,
    ) -> Result<()> {
        Ok(())
    }

    async fn delete_tenant_users(&self, slug: &str) -> Result<u32> {
        let mut n = 0;
        let mut token = None;
        loop {
            // Los usernames son `slug#usuario`; se listan por prefijo con el filtro de Cognito.
            let out = self
                .client
                .list_users()
                .user_pool_id(&self.pool)
                .filter(format!("username ^= \"{slug}#\""))
                .set_pagination_token(token.take())
                .send()
                .await
                .map_err(|e| AppError::internal(format!("cognito: {e}")))?;
            for u in out.users() {
                if let Some(name) = u.username() {
                    self.client
                        .admin_delete_user()
                        .user_pool_id(&self.pool)
                        .username(name)
                        .send()
                        .await
                        .map_err(|e| AppError::internal(format!("cognito: {e}")))?;
                    n += 1;
                }
            }
            match out.pagination_token() {
                Some(t) => token = Some(t.to_string()),
                None => break,
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::valid_slug;

    #[test]
    fn slugs() {
        assert!(valid_slug("la-mare-mestiza"));
        assert!(!valid_slug("ab"));
        assert!(!valid_slug("Mayus"));
        assert!(!valid_slug("-x-y"));
        assert!(!valid_slug("admin"));
        assert!(!valid_slug("a_b_c"));
    }
}
