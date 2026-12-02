//! Observabilidad común.
//!
//! - Logs: JSON a stdout (CloudWatch Logs), con `tenant_id`, `user_id` y `request_id`
//!   como campos del span de la petición.
//! - Métricas: CloudWatch Embedded Metric Format (EMF) a stdout; no requiere llamadas a la
//!   API de CloudWatch. Namespace `KitchenLink`, dimensiones `Service` y `Service+TenantId`.
//! - Trazas: X-Ray activo en la función (Terraform).
//!
//! Regla: nunca registrar cuerpos completos, contraseñas, tokens ni descriptores biométricos.
//! Usa [`redact`] para valores sensibles.

use std::io::Write;
use std::sync::Once;

static INIT: Once = Once::new();

/// Inicializa el subscriber JSON. Idempotente.
pub fn init(service: &'static str) {
    INIT.call_once(|| {
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
        let json = std::env::var("KL_LOG_FORMAT")
            .map(|v| v != "pretty")
            .unwrap_or(true);
        if json {
            let _ = tracing_subscriber::fmt()
                .json()
                .with_env_filter(filter)
                .with_current_span(true)
                .with_span_list(false)
                .with_target(false)
                .without_time()
                .try_init();
        } else {
            let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
        }
        tracing::info!(service, "observabilidad inicializada");
    });
}

#[derive(Debug, Clone, Copy)]
pub enum Unit {
    Count,
    Milliseconds,
    Bytes,
}

impl Unit {
    fn as_str(self) -> &'static str {
        match self {
            Unit::Count => "Count",
            Unit::Milliseconds => "Milliseconds",
            Unit::Bytes => "Bytes",
        }
    }
}

/// Construye la línea EMF (separada para poder probarla).
pub fn emf_line(
    service: &str,
    tenant_id: Option<&str>,
    name: &str,
    value: f64,
    unit: Unit,
) -> String {
    let ts = chrono::Utc::now().timestamp_millis();
    let tenant = tenant_id.unwrap_or("none");
    let mut v = serde_json::json!({
        "_aws": {
            "Timestamp": ts,
            "CloudWatchMetrics": [{
                "Namespace": "KitchenLink",
                "Dimensions": [["Service"], ["Service", "TenantId"]],
                "Metrics": [{"Name": name, "Unit": unit.as_str()}]
            }]
        },
        "Service": service,
        "TenantId": tenant,
    });
    v[name] = serde_json::json!(value);
    v.to_string()
}

/// Emite una métrica con dimensión de tenant.
pub fn metric(service: &str, tenant_id: Option<&str>, name: &str, value: f64, unit: Unit) {
    let line = emf_line(service, tenant_id, name, value, unit);
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
}

/// Oculta un valor sensible dejando un prefijo corto para correlación.
pub fn redact(value: &str) -> String {
    if value.chars().count() <= 4 {
        "***".to_string()
    } else {
        format!("{}***", value.chars().take(4).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emf_has_tenant_dimension() {
        let l = emf_line("orders", Some("t-1"), "OrdersSent", 1.0, Unit::Count);
        let v: serde_json::Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["TenantId"], "t-1");
        assert_eq!(v["OrdersSent"], 1.0);
        assert_eq!(
            v["_aws"]["CloudWatchMetrics"][0]["Namespace"],
            "KitchenLink"
        );
    }

    #[test]
    fn redaction() {
        assert_eq!(redact("abc"), "***");
        assert_eq!(redact("eyJhbGciOi"), "eyJh***");
    }
}
