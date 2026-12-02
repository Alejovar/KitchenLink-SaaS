//! Reportes de gerencia.
//!
//! - **Síncronos** (`reports_api.php`, multiplexado por `action`): solo rangos de hasta
//!   [`MAX_SYNC_DAYS`] días, para no cargar la ruta transaccional en hora pico.
//! - **Asíncronos** (exportes CSV): `POST /v1/reports/exports` crea un trabajo, lo encola (SQS en
//!   AWS) y el worker escribe el CSV en `s3://kl-{env}-data/{tenant}/reports/{job}.csv` (SSE-KMS).
//!   Cuenta contra el límite de exportes por mes del plan.

use async_trait::async_trait;
use chrono::NaiveDate;
use kl_authz::Permission;
use kl_core::plan::LimitedResource;
use kl_core::{AppError, EventType, Result};
use kl_db::{Db, ScopedQuery, TenantCtx, scoped};
use kl_http::{Reply, Req, Router, opts};
use serde_json::{Value, json};
use std::sync::Arc;

pub const MAX_SYNC_DAYS: i64 = 92;
pub const MAX_EXPORT_DAYS: i64 = 3 * 366;

/// Reportes disponibles (síncronos y exportables).
pub const KINDS: [&str; 5] = [
    "get_product_mix",
    "get_service_metrics",
    "get_reservation_metrics",
    "get_table_rotation",
    "get_cancellation_report",
];

/// Mensaje que viaja por la cola hacia el worker.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JobMsg {
    pub job_id: String,
    pub tenant_id: String,
    pub branch_id: i32,
}

/// Dónde se ejecutan los trabajos.
#[async_trait]
pub trait JobQueue: Send + Sync {
    async fn enqueue(&self, msg: &JobMsg) -> Result<()>;
}

/// Almacenamiento del resultado.
#[async_trait]
pub trait Store: Send + Sync {
    /// Guarda y devuelve la llave.
    async fn put(&self, key: &str, body: Vec<u8>) -> Result<String>;
    /// URL de descarga temporal.
    async fn url(&self, key: &str) -> Result<String>;
}

pub struct AppState {
    pub db: Db,
    pub queue: Arc<dyn JobQueue>,
    pub store: Arc<dyn Store>,
    pub events: Arc<kl_events::Publisher>,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("reports", state)
        .post(
            "/v1/reports",
            opts()
                .alias("/src/api/manager/reports/reports_api.php")
                .legacy_errors_200(),
            sync_report,
        )
        .post("/v1/reports/exports", opts(), create_export)
        .get("/v1/reports/exports/{job_id}", opts(), export_status)
        .get("/v1/reports/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

fn range(r: &Req, max_days: i64) -> Result<(NaiveDate, NaiveDate)> {
    let p = |k: &str| {
        r.str(k)
            .and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
    };
    let (Some(a), Some(b)) = (p("start_date"), p("end_date")) else {
        return Err(AppError::bad_request("Se requieren fecha de inicio y fin."));
    };
    if b < a {
        return Err(AppError::bad_request(
            "La fecha final es anterior a la inicial.",
        ));
    }
    if (b - a).num_days() > max_days {
        return Err(AppError::bad_request(if max_days == MAX_SYNC_DAYS {
            format!(
                "El rango máximo en pantalla es de {max_days} días; usa la exportación para periodos más largos."
            )
        } else {
            format!("El rango máximo de una exportación es de {max_days} días.")
        }));
    }
    Ok((a, b.succ_opt().unwrap_or(b)))
}

/// Ejecuta un reporte (lo usan la ruta síncrona y el worker).
pub async fn run_report(
    db: &Db,
    ctx: &TenantCtx,
    kind: &str,
    a: NaiveDate,
    end: NaiveDate,
    server_id: Option<i64>,
) -> Result<Value> {
    let pool = db.pool();
    Ok(match kind {
        "get_product_mix" => json!(scoped(ctx,
            "SELECT shd.product_name, SUM(shd.quantity) AS total_quantity, SUM(shd.quantity * shd.price_at_order) AS total_bruto \
             FROM sales_history_details shd JOIN sales_history sh ON shd.sale_id = sh.sale_id AND sh.tenant_id = :tenant \
             WHERE shd.tenant_id = :tenant AND sh.branch_id = :branch AND shd.was_cancelled = 0 \
               AND sh.payment_time >= ? AND sh.payment_time < ? \
             GROUP BY shd.product_name ORDER BY total_quantity DESC")?.bind(a).bind(end).fetch_json(pool).await?),
        "get_service_metrics" => {
            let rows = match server_id {
                Some(sid) => scoped(ctx,
                    "SELECT sh.server_name, COALESCE(SUM(sh.client_count), 0) AS served_people FROM sales_history sh \
                     JOIN users u ON sh.server_name = u.name AND u.tenant_id = :tenant \
                     WHERE sh.tenant_id = :tenant AND sh.branch_id = :branch AND sh.payment_time >= ? AND sh.payment_time < ? AND u.id = ? \
                     GROUP BY sh.server_name ORDER BY served_people DESC")?.bind(a).bind(end).bind(sid).fetch_json(pool).await?,
                None => scoped(ctx,
                    "SELECT sh.server_name, COALESCE(SUM(sh.client_count), 0) AS served_people FROM sales_history sh \
                     WHERE sh.tenant_id = :tenant AND sh.branch_id = :branch AND sh.payment_time >= ? AND sh.payment_time < ? \
                     GROUP BY sh.server_name ORDER BY served_people DESC")?.bind(a).bind(end).fetch_json(pool).await?,
            };
            let total: f64 = rows.iter().map(|r| r["served_people"].as_str().and_then(|v| v.parse().ok()).or(r["served_people"].as_f64()).unwrap_or(0.0)).sum();
            json!({"metrics": rows, "total_served": total as i64})
        }
        "get_reservation_metrics" => {
            let m = scoped(ctx,
                "SELECT COUNT(sh.sale_id) AS total_closed_tables, COALESCE(SUM(sh.client_count), 0) AS total_people FROM sales_history sh \
                 WHERE sh.tenant_id = :tenant AND sh.branch_id = :branch AND sh.payment_time >= ? AND sh.payment_time < ?")?
                .bind(a).bind(end).fetch_one_json(pool).await?.unwrap_or(Value::Null);
            let tables = m["total_closed_tables"].as_i64().unwrap_or(0);
            let people = m["total_people"].as_str().and_then(|v| v.parse::<f64>().ok()).or(m["total_people"].as_f64()).unwrap_or(0.0) as i64;
            let avg = if tables > 0 { ((people as f64 / tables as f64) * 10.0).round() / 10.0 } else { 0.0 };
            json!({"total_closed_tables": tables, "total_people": people, "average_per_table": avg})
        }
        "get_table_rotation" => {
            let m = scoped(ctx,
                "SELECT AVG(TIMESTAMPDIFF(MINUTE, time_occupied, payment_time)) AS avg_minutes_occupied, COUNT(sale_id) AS total_tables_closed \
                 FROM sales_history WHERE tenant_id = :tenant AND branch_id = :branch AND payment_time >= ? AND payment_time < ?")?
                .bind(a).bind(end).fetch_one_json(pool).await?.unwrap_or(Value::Null);
            let avg = m["avg_minutes_occupied"].as_str().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0).round() as i64;
            json!({"avg_minutes_occupied": avg, "total_tables_closed": m["total_tables_closed"].as_i64().unwrap_or(0)})
        }
        "get_cancellation_report" => json!(scoped(ctx,
            "SELECT shd.product_name, 'No especificado' AS cancellation_reason, COUNT(shd.sale_detail_id) AS total_canceled_qty, \
                    SUM(shd.price_at_order * shd.quantity) AS lost_revenue \
             FROM sales_history_details shd JOIN sales_history sh ON shd.sale_id = sh.sale_id AND sh.tenant_id = :tenant \
             WHERE shd.tenant_id = :tenant AND sh.branch_id = :branch AND shd.was_cancelled = 1 AND sh.payment_time >= ? AND sh.payment_time < ? \
             GROUP BY shd.product_name ORDER BY total_canceled_qty DESC")?.bind(a).bind(end).fetch_json(pool).await?),
        other => return Err(AppError::bad_request(format!("Acción '{other}' no reconocida."))),
    })
}

pub async fn sync_report(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ReportsView)
        .map_err(|_| AppError::forbidden("Acceso denegado. Solo gerentes."))?;
    let ctx = TenantCtx::from_principal(p);
    let action = r.str("action").unwrap_or_default();
    if action == "get_servers" {
        let rows = scoped(&ctx,
            "SELECT id AS user_id, name AS user_name FROM users WHERE tenant_id = :tenant AND rol_id = 2 AND status = 'ACTIVO' ORDER BY name")?
            .fetch_json(s.db.pool()).await?;
        return Ok(Reply::ok(json!({"data": rows})));
    }
    if !KINDS.contains(&action.as_str()) {
        return Err(AppError::bad_request(format!(
            "Acción '{action}' no reconocida."
        )));
    }
    let (a, end) = range(&r, MAX_SYNC_DAYS)?;
    let data = run_report(
        &s.db,
        &ctx,
        &action,
        a,
        end,
        r.int("server_id").filter(|v| *v > 0),
    )
    .await?;
    Ok(Reply::ok(json!({"data": data})))
}

/// Periodo de facturación del uso (`YYYY-MM`).
pub fn period(now: chrono::DateTime<chrono::Utc>) -> String {
    now.format("%Y-%m").to_string()
}

pub async fn create_export(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ReportsView)?;
    let ctx = TenantCtx::from_principal(p);
    let kind = r.str("kind").unwrap_or_default();
    if !KINDS.contains(&kind.as_str()) {
        return Err(AppError::bad_request("Tipo de reporte inválido."));
    }
    let (a, b) = range(&r, MAX_EXPORT_DAYS)?;
    let job_id = uuid::Uuid::new_v4().to_string();
    let per = period(chrono::Utc::now());
    let mut tx = s.db.begin().await?;
    // Límite de exportes por mes del plan (medición en usage_counters, atómica).
    let used = scoped(&ctx, "SELECT value FROM usage_counters WHERE tenant_id = :tenant AND period = ? AND metric = 'exports' FOR UPDATE")?
        .bind(per.as_str()).fetch_one_json(&mut *tx).await?.and_then(|r| r["value"].as_i64()).unwrap_or(0);
    p.plan
        .limits()
        .check(LimitedResource::ExportsPerMonth, used as u32)?;
    scoped(&ctx,
        "INSERT INTO usage_counters (tenant_id, branch_id, period, metric, value) VALUES (:tenant, 0, ?, 'exports', 1) \
         ON DUPLICATE KEY UPDATE value = value + 1")?.bind(per.as_str()).execute(&mut *tx).await?;
    scoped(&ctx,
        "INSERT INTO report_jobs (job_id, tenant_id, branch_id, requested_by, kind, params, status, created_at) \
         VALUES (?, :tenant, :branch, ?, ?, ?, 'QUEUED', UTC_TIMESTAMP())")?
        .bind(job_id.as_str()).bind(p.user_id.0).bind(kind.as_str())
        .bind(json!({"start": a.to_string(), "end_exclusive": b.to_string(), "server_id": r.int("server_id")}))
        .execute(&mut *tx).await?;
    kl_db::commit(tx).await?;
    s.queue
        .enqueue(&JobMsg {
            job_id: job_id.clone(),
            tenant_id: p.tenant_id.to_string(),
            branch_id: p.branch_id.0,
        })
        .await?;
    Ok(Reply::ok(json!({"job_id": job_id, "status": "QUEUED"})).status(202))
}

pub async fn export_status(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::ReportsView)?;
    let ctx = TenantCtx::from_principal(p);
    let id = r.param("job_id")?.to_string();
    let job = scoped(&ctx, "SELECT job_id, kind, status, s3_key, error, created_at, finished_at FROM report_jobs WHERE tenant_id = :tenant AND job_id = ?")?
        .bind(id.as_str()).fetch_one_json(s.db.pool()).await?.ok_or_else(|| AppError::not_found("Trabajo no encontrado."))?;
    let url = match (job["status"].as_str(), job["s3_key"].as_str()) {
        (Some("DONE"), Some(k)) => Some(s.store.url(k).await?),
        _ => None,
    };
    Ok(Reply::ok(json!({"job": job, "download_url": url})))
}

/// CSV simple con escape RFC 4180.
pub fn to_csv(rows: &[Value]) -> String {
    let Some(first) = rows.first().and_then(|r| r.as_object()) else {
        return String::new();
    };
    let cols: Vec<&String> = first.keys().collect();
    let esc = |v: &Value| {
        let s = match v {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        // Neutraliza inyección de fórmulas en hojas de cálculo.
        let s = if s.starts_with(['=', '+', '-', '@']) {
            format!("'{s}")
        } else {
            s
        };
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s
        }
    };
    let mut out = cols
        .iter()
        .map(|c| esc(&Value::String((*c).clone())))
        .collect::<Vec<_>>()
        .join(",");
    out.push('\n');
    for r in rows {
        out.push_str(
            &cols
                .iter()
                .map(|c| esc(&r[c.as_str()]))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out
}

/// Ejecución del trabajo (worker). El tenant viene del mensaje de una cola interna (IAM) y se
/// contrasta con la fila del trabajo antes de leer datos.
pub async fn process_job(
    db: &Db,
    store: &dyn Store,
    events: &kl_events::Publisher,
    msg: &JobMsg,
) -> Result<()> {
    let ctx = TenantCtx::system(
        msg.tenant_id.parse()?,
        kl_core::BranchId(msg.branch_id),
        "reports worker",
    );
    let job = scoped(&ctx, "SELECT kind, params, requested_by, status FROM report_jobs WHERE tenant_id = :tenant AND job_id = ?")?
        .bind(msg.job_id.as_str()).fetch_one_json(db.pool()).await?
        .ok_or_else(|| AppError::not_found("trabajo inexistente para ese tenant"))?;
    if job["status"].as_str() == Some("DONE") {
        return Ok(()); // entrega repetida de SQS (al menos una vez)
    }
    scoped(
        &ctx,
        "UPDATE report_jobs SET status = 'RUNNING' WHERE tenant_id = :tenant AND job_id = ?",
    )?
    .bind(msg.job_id.as_str())
    .execute(db.pool())
    .await?;
    let params: Value = match &job["params"] {
        Value::String(s) => serde_json::from_str(s).unwrap_or_default(),
        v => v.clone(),
    };
    let a = NaiveDate::parse_from_str(params["start"].as_str().unwrap_or_default(), "%Y-%m-%d")
        .map_err(|_| AppError::internal("params"))?;
    let b = NaiveDate::parse_from_str(
        params["end_exclusive"].as_str().unwrap_or_default(),
        "%Y-%m-%d",
    )
    .map_err(|_| AppError::internal("params"))?;
    let kind = job["kind"].as_str().unwrap_or_default();
    let result = run_report(db, &ctx, kind, a, b, params["server_id"].as_i64()).await;
    match result {
        Ok(v) => {
            let rows = match &v {
                Value::Array(a) => a.clone(),
                Value::Object(o) if o.contains_key("metrics") => {
                    o["metrics"].as_array().cloned().unwrap_or_default()
                }
                other => vec![other.clone()],
            };
            let key = format!("{}/reports/{}.csv", msg.tenant_id, msg.job_id);
            store.put(&key, to_csv(&rows).into_bytes()).await?;
            let mut tx = db.begin().await?;
            scoped(&ctx, "UPDATE report_jobs SET status = 'DONE', s3_key = ?, finished_at = UTC_TIMESTAMP() WHERE tenant_id = :tenant AND job_id = ?")?
                .bind(key.as_str()).bind(msg.job_id.as_str()).execute(&mut *tx).await?;
            let ev = kl_events::stage(
                &mut tx,
                &ctx,
                EventType::ReportReady,
                None,
                json!({"job_id": msg.job_id, "requested_by": job["requested_by"]}),
            )
            .await?;
            kl_db::commit(tx).await?;
            events.flush(db, &ctx, &[ev]).await;
            Ok(())
        }
        Err(e) => {
            scoped(&ctx, "UPDATE report_jobs SET status = 'FAILED', error = ?, finished_at = UTC_TIMESTAMP() WHERE tenant_id = :tenant AND job_id = ?")?
                .bind(e.message.chars().take(500).collect::<String>()).bind(msg.job_id.as_str()).execute(db.pool()).await?;
            Err(e)
        }
    }
}

// ───────────────────────── Implementaciones ─────────────────────────

pub struct SqsQueue {
    pub client: aws_sdk_sqs::Client,
    pub url: String,
}

#[async_trait]
impl JobQueue for SqsQueue {
    async fn enqueue(&self, msg: &JobMsg) -> Result<()> {
        self.client
            .send_message()
            .queue_url(&self.url)
            .message_body(
                serde_json::to_string(msg).map_err(|e| AppError::internal(e.to_string()))?,
            )
            .send()
            .await
            .map_err(|e| AppError::internal(format!("sqs: {e}")))?;
        Ok(())
    }
}

pub struct S3Store {
    pub client: aws_sdk_s3::Client,
    pub bucket: String,
}

#[async_trait]
impl Store for S3Store {
    async fn put(&self, key: &str, body: Vec<u8>) -> Result<String> {
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .body(body.into())
            .content_type("text/csv; charset=utf-8")
            .server_side_encryption(aws_sdk_s3::types::ServerSideEncryption::AwsKms)
            // Requerido por buckets con Object Lock (auditoría); inocuo en los demás.
            .checksum_algorithm(aws_sdk_s3::types::ChecksumAlgorithm::Sha256)
            .send()
            .await
            .map_err(|e| AppError::internal(format!("s3: {e}")))?;
        Ok(key.to_string())
    }

    async fn url(&self, key: &str) -> Result<String> {
        let cfg = aws_sdk_s3::presigning::PresigningConfig::expires_in(
            std::time::Duration::from_secs(600),
        )
        .map_err(|e| AppError::internal(e.to_string()))?;
        let req = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .presigned(cfg)
            .await
            .map_err(|e| AppError::internal(format!("s3 presign: {e}")))?;
        Ok(req.uri().to_string())
    }
}

/// Local: ejecuta el trabajo en línea y guarda en un directorio.
pub struct LocalStore {
    pub dir: std::path::PathBuf,
}

#[async_trait]
impl Store for LocalStore {
    async fn put(&self, key: &str, body: Vec<u8>) -> Result<String> {
        let path = self.dir.join(key);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| AppError::internal(e.to_string()))?;
        }
        tokio::fs::write(&path, body)
            .await
            .map_err(|e| AppError::internal(e.to_string()))?;
        Ok(key.to_string())
    }
    async fn url(&self, key: &str) -> Result<String> {
        Ok(format!("file://{}", self.dir.join(key).display()))
    }
}

pub struct InlineQueue {
    pub db: Db,
    pub store: Arc<dyn Store>,
    pub events: Arc<kl_events::Publisher>,
}

#[async_trait]
impl JobQueue for InlineQueue {
    async fn enqueue(&self, msg: &JobMsg) -> Result<()> {
        let (db, store, events, msg) = (
            self.db.clone(),
            self.store.clone(),
            self.events.clone(),
            msg.clone(),
        );
        tokio::spawn(async move {
            if let Err(e) = process_job(&db, store.as_ref(), &events, &msg).await {
                tracing::error!(error = %e, "trabajo local falló");
            }
        });
        Ok(())
    }
}

/// Wrapper para pruebas: ScopedQuery no usada aquí pero reexportada por conveniencia.
pub type _Q = ScopedQuery;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_escaping_and_formula_injection() {
        let rows = vec![json!({"a": "x,y", "b": "=HYPERLINK(\"evil\")", "c": 3})];
        let csv = to_csv(&rows);
        assert!(csv.starts_with("a,b,c\n"));
        assert!(csv.contains("\"x,y\""));
        assert!(csv.contains("'=HYPERLINK"), "{csv}");
        assert_eq!(to_csv(&[]), "");
    }

    #[test]
    fn period_format() {
        use chrono::TimeZone;
        assert_eq!(
            period(chrono::Utc.with_ymd_and_hms(2026, 3, 9, 0, 0, 0).unwrap()),
            "2026-03"
        );
    }
}
