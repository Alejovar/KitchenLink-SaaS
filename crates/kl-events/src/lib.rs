//! Publicación de eventos de dominio con outbox transaccional (ADR-0007).
//!
//! 1. Dentro de la transacción de negocio: [`stage`] inserta el evento en `event_outbox`.
//! 2. Tras el commit: [`Publisher::flush`] publica esos eventos en EventBridge y los marca.
//! 3. Un barrido programado ([`Publisher::sweep`]) publica lo que quedó pendiente (por ejemplo,
//!    si la Lambda murió entre el commit y la publicación).
//!
//! Garantía: al menos una vez. Los consumidores (realtime) deduplican por `event_id`, y los
//! clientes de todas formas reconsultan por REST (la BD es la fuente de verdad).

use async_trait::async_trait;
use kl_core::{AppError, DomainEvent, EventType, Result};
use kl_db::{Db, MySqlConnection, PlatformQuery, PlatformToken, TenantCtx, scoped};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// Inserta el evento en el outbox dentro de la transacción. Devuelve su `event_id`.
pub async fn stage(
    tx: &mut MySqlConnection,
    ctx: &TenantCtx,
    event_type: EventType,
    actor: Option<kl_core::UserId>,
    data: serde_json::Value,
) -> Result<String> {
    let ev = DomainEvent::new(event_type, ctx.tenant_id(), ctx.branch_id(), actor, data);
    let id = ev.event_id.to_string();
    scoped(
        ctx,
        "INSERT INTO event_outbox (tenant_id, branch_id, event_id, event_type, source, detail, created_at) \
         VALUES (:tenant, :branch, ?, ?, ?, ?, UTC_TIMESTAMP(3))",
    )?
    .bind(id.as_str())
    .bind(event_type.as_str())
    .bind(event_type.source())
    .bind(serde_json::to_value(&ev).map_err(|e| AppError::internal(e.to_string()))?)
    .execute(&mut *tx)
    .await?;
    Ok(id)
}

/// Evento listo para enviar.
#[derive(Debug, Clone, PartialEq)]
pub struct OutgoingEvent {
    pub event_id: String,
    pub detail_type: String,
    pub source: String,
    pub detail: String,
}

/// Destino de publicación (EventBridge en AWS, memoria en pruebas/local).
#[async_trait]
pub trait Sink: Send + Sync {
    /// Devuelve los `event_id` publicados con éxito.
    async fn put(&self, events: &[OutgoingEvent]) -> Result<Vec<String>>;
}

/// EventBridge `PutEvents` (lotes de 10).
pub struct EventBridgeSink {
    client: aws_sdk_eventbridge::Client,
    bus: String,
}

impl EventBridgeSink {
    pub async fn from_env() -> Result<Self> {
        let bus =
            std::env::var("KL_EVENT_BUS").map_err(|_| AppError::internal("falta KL_EVENT_BUS"))?;
        let conf = aws_config::load_from_env().await;
        Ok(Self {
            client: aws_sdk_eventbridge::Client::new(&conf),
            bus,
        })
    }
}

#[async_trait]
impl Sink for EventBridgeSink {
    async fn put(&self, events: &[OutgoingEvent]) -> Result<Vec<String>> {
        use aws_sdk_eventbridge::types::PutEventsRequestEntry;
        let mut ok = Vec::new();
        for chunk in events.chunks(10) {
            let entries: Vec<_> = chunk
                .iter()
                .map(|e| {
                    PutEventsRequestEntry::builder()
                        .event_bus_name(&self.bus)
                        .source(&e.source)
                        .detail_type(&e.detail_type)
                        .detail(&e.detail)
                        .build()
                })
                .collect();
            let out = self
                .client
                .put_events()
                .set_entries(Some(entries))
                .send()
                .await
                .map_err(|e| AppError::internal(format!("eventbridge: {e}")))?;
            // Las entradas devuelven error individual; solo marcamos las exitosas.
            for (res, ev) in out.entries().iter().zip(chunk) {
                if res.error_code().is_none() {
                    ok.push(ev.event_id.clone());
                } else {
                    tracing::warn!(event_id = %ev.event_id, code = ?res.error_code(), "evento no publicado");
                }
            }
        }
        Ok(ok)
    }
}

/// Sink en memoria (pruebas y desarrollo local).
#[derive(Default, Clone)]
pub struct MemorySink {
    pub events: Arc<Mutex<Vec<OutgoingEvent>>>,
}

#[async_trait]
impl Sink for MemorySink {
    async fn put(&self, events: &[OutgoingEvent]) -> Result<Vec<String>> {
        let mut v = self.events.lock().unwrap();
        v.extend(events.iter().cloned());
        Ok(events.iter().map(|e| e.event_id.clone()).collect())
    }
}

/// Publica eventos del outbox.
pub struct Publisher {
    sink: Arc<dyn Sink>,
}

impl Publisher {
    pub fn new(sink: Arc<dyn Sink>) -> Self {
        Self { sink }
    }

    /// EventBridge si `KL_EVENT_BUS` existe; si no, memoria (local).
    pub async fn from_env() -> Self {
        match EventBridgeSink::from_env().await {
            Ok(s) => Self::new(Arc::new(s)),
            Err(_) => {
                tracing::warn!("KL_EVENT_BUS no definido: eventos en memoria (solo local)");
                Self::new(Arc::new(MemorySink::default()))
            }
        }
    }

    /// Publica los eventos indicados (tras el commit). Los errores no se propagan al cliente:
    /// la operación ya se confirmó y el barrido reintentará.
    pub async fn flush(&self, db: &Db, ctx: &TenantCtx, event_ids: &[String]) {
        if event_ids.is_empty() {
            return;
        }
        if let Err(e) = self.flush_inner(db, ctx, event_ids).await {
            tracing::warn!(error = %e, "flush de eventos falló; quedará para el barrido");
        }
    }

    async fn flush_inner(&self, db: &Db, ctx: &TenantCtx, event_ids: &[String]) -> Result<()> {
        let q = kl_db::ScopedQuery::new_with_in_list(
            ctx,
            "SELECT event_id, event_type, source, detail FROM event_outbox \
             WHERE tenant_id = :tenant AND published_at IS NULL AND event_id IN ({in})",
            event_ids.len(),
        )?;
        let q = event_ids.iter().fold(q, |q, id| q.bind(id.as_str()));
        let rows = q.fetch_json(db.pool()).await?;
        let evs: Vec<OutgoingEvent> = rows.iter().map(row_to_outgoing).collect();
        let published = self.sink.put(&evs).await?;
        if published.is_empty() {
            return Ok(());
        }
        let q = kl_db::ScopedQuery::new_with_in_list(
            ctx,
            "UPDATE event_outbox SET published_at = UTC_TIMESTAMP(3) WHERE tenant_id = :tenant AND event_id IN ({in})",
            published.len(),
        )?;
        published
            .iter()
            .fold(q, |q, id| q.bind(id.as_str()))
            .execute(db.pool())
            .await?;
        kl_obs_metric(published.len());
        Ok(())
    }

    /// Barrido global (todas las células/tenants del pool): publica pendientes con más de
    /// `older_than_secs` segundos. Lo invoca una regla programada de EventBridge.
    pub async fn sweep(&self, db: &Db, older_than_secs: i64, limit: i64) -> Result<usize> {
        let t = PlatformToken::system("outbox sweep");
        let rows = PlatformQuery::new(
            &t,
            "SELECT id, event_id, event_type, source, detail FROM event_outbox \
             WHERE published_at IS NULL AND created_at < UTC_TIMESTAMP(3) - INTERVAL ? SECOND \
             ORDER BY id LIMIT ?",
        )
        .bind(older_than_secs)
        .bind(limit)
        .fetch_json(db.pool())
        .await?;
        if rows.is_empty() {
            return Ok(0);
        }
        let evs: Vec<OutgoingEvent> = rows.iter().map(row_to_outgoing).collect();
        let published = self.sink.put(&evs).await?;
        for id in &published {
            PlatformQuery::new(
                &t,
                "UPDATE event_outbox SET published_at = UTC_TIMESTAMP(3) WHERE event_id = ?",
            )
            .bind(id.as_str())
            .execute(db.pool())
            .await?;
        }
        // Purga de publicados antiguos (retención 7 días).
        PlatformQuery::new(
            &t,
            "DELETE FROM event_outbox WHERE published_at IS NOT NULL AND published_at < UTC_TIMESTAMP() - INTERVAL 7 DAY LIMIT 5000",
        )
        .execute(db.pool())
        .await?;
        Ok(published.len())
    }
}

fn row_to_outgoing(r: &serde_json::Value) -> OutgoingEvent {
    let detail = match &r["detail"] {
        serde_json::Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    OutgoingEvent {
        event_id: r["event_id"].as_str().unwrap_or_default().to_string(),
        detail_type: r["event_type"].as_str().unwrap_or_default().to_string(),
        source: r["source"].as_str().unwrap_or_default().to_string(),
        detail,
    }
}

fn kl_obs_metric(n: usize) {
    tracing::debug!(published = n, "eventos publicados");
}

/// Formato del evento tal como lo entrega EventBridge a un consumidor (SQS → realtime).
pub fn parse_eventbridge_envelope(v: &serde_json::Value) -> Result<(EventType, DomainEvent)> {
    let dt = v["detail-type"]
        .as_str()
        .ok_or_else(|| AppError::bad_request("sin detail-type"))?;
    let et: EventType = dt.parse()?;
    let mut ev: DomainEvent = serde_json::from_value(v["detail"].clone())?;
    ev.event_type = Some(et);
    Ok((et, ev))
}

/// Ejemplo de sobre EventBridge (útil para pruebas).
pub fn envelope_for(ev: &DomainEvent, et: EventType) -> serde_json::Value {
    json!({
        "version": "0",
        "id": ev.event_id.to_string(),
        "detail-type": et.as_str(),
        "source": et.source(),
        "detail": ev,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kl_core::{BranchId, TenantId, UserId};

    #[test]
    fn envelope_roundtrip() {
        let ev = DomainEvent::new(
            EventType::OrderSent,
            TenantId::generate(),
            BranchId(1),
            Some(UserId(4)),
            json!({"server_id": 4, "areas": ["COCINA"]}),
        );
        let env = envelope_for(&ev, EventType::OrderSent);
        let (et, back) = parse_eventbridge_envelope(&env).unwrap();
        assert_eq!(et, EventType::OrderSent);
        assert_eq!(back.event_id, ev.event_id);
        assert_eq!(back.data, ev.data);
    }

    #[tokio::test]
    async fn memory_sink_collects() {
        let s = MemorySink::default();
        let e = OutgoingEvent {
            event_id: "1".into(),
            detail_type: "order.sent".into(),
            source: "kitchenlink.orders".into(),
            detail: "{}".into(),
        };
        let ok = s.put(std::slice::from_ref(&e)).await.unwrap();
        assert_eq!(ok, vec!["1".to_string()]);
        assert_eq!(s.events.lock().unwrap().len(), 1);
    }

    #[test]
    fn outbox_sql_is_tenant_scoped() {
        assert!(kl_db::scoped::check_tenant_sql(
            "INSERT INTO event_outbox (tenant_id, branch_id, event_id) VALUES (:tenant, :branch, ?)"
        )
        .is_ok());
    }
}
