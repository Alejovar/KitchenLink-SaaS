//! Tiempo real (CONVENTIONS §7). Lógica pura compartida por las Lambdas de AWS y por el
//! servidor de desarrollo local.
//!
//! Principio: la base de datos es la fuente de verdad. Un evento solo avisa "algo cambió";
//! el cliente reconsulta por REST. Por eso perder un evento no corrompe nada (al reconectar,
//! el cliente reconsulta todo).

use kl_authz::Principal;
use kl_core::events::ALL_WAITERS;
use kl_core::{DomainEvent, EventType, Role, Station, UserId};
use serde::Deserialize;
use serde_json::{Value, json};

/// Mensajes del cliente.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum ClientMsg {
    Subscribe { stations: Vec<String> },
    Ping,
}

pub fn parse_client(body: &str) -> Option<ClientMsg> {
    serde_json::from_str(body).ok()
}

/// Estaciones que puede escuchar cada rol (RLS de tiempo real).
pub fn allowed_stations(role: Role) -> &'static [&'static str] {
    match role {
        Role::Waiter => &["waiter"],
        Role::Kitchen => &["kitchen"],
        Role::Bar => &["bar"],
        Role::Cashier => &["cashier"],
        Role::Hostess => &["hostess"],
        Role::Manager => &["manager", "kitchen", "bar", "cashier", "hostess"],
        Role::SuperAdmin => &[],
    }
}

/// Topics a los que se suscribe una conexión. `waiter` se convierte en `waiter:{id}` y además
/// en el comodín `waiter:*` (avisos para todos los meseros: turno, 86).
pub fn subscription_topics(p: &Principal, requested: &[String]) -> Result<Vec<String>, String> {
    let allowed = allowed_stations(p.role);
    let mut topics = Vec::new();
    for name in requested {
        if !allowed.contains(&name.as_str()) {
            return Err(format!(
                "estación no permitida para el rol {}: {name}",
                p.role
            ));
        }
        let st = Station::from_client(name, p.user_id)
            .ok_or_else(|| format!("estación desconocida: {name}"))?;
        topics.push(st.topic(p.tenant_id, p.branch_id));
        if matches!(st, Station::Waiter(_)) {
            topics.push(Station::Waiter(ALL_WAITERS).topic(p.tenant_id, p.branch_id));
        }
    }
    topics.sort();
    topics.dedup();
    Ok(topics)
}

/// Topics destino de un evento.
pub fn event_topics(ev: &DomainEvent, et: EventType) -> Vec<(Station, String)> {
    ev.target_stations(et)
        .into_iter()
        .map(|s| {
            let t = s.topic(ev.tenant_id, ev.branch_id);
            (s, t)
        })
        .collect()
}

/// Mensaje que recibe el cliente.
pub fn server_message(ev: &DomainEvent, et: EventType, station: &Station) -> String {
    let topic = match station {
        Station::Waiter(_) => "waiter".to_string(),
        other => other.topic_name(),
    };
    json!({
        "type": "event",
        "event": et.as_str(),
        "topic": topic,
        "data": ev.data,
        "event_id": ev.event_id,
        "ts": ev.occurred_at.timestamp_millis(),
    })
    .to_string()
}

pub fn pong() -> String {
    json!({"type": "pong", "ts": chrono::Utc::now().timestamp_millis()}).to_string()
}

pub fn subscribed(stations: &[String]) -> String {
    json!({"type": "subscribed", "stations": stations}).to_string()
}

pub fn error_msg(msg: &str) -> String {
    json!({"type": "error", "message": msg}).to_string()
}

/// Extrae el principal del contexto del authorizer de un evento WebSocket de API Gateway.
pub fn ws_principal(event: &Value) -> Option<Principal> {
    let ctx = event.pointer("/requestContext/authorizer")?.as_object()?;
    let map: std::collections::HashMap<String, Value> =
        ctx.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    Principal::from_authorizer_context(&map).ok()
}

/// Para pruebas: principal mínimo.
pub fn principal_for(tenant: kl_core::TenantId, user: i64, role: Role) -> Principal {
    Principal {
        tenant_id: tenant,
        branch_id: kl_core::BranchId(1),
        user_id: UserId(user),
        role,
        session_version: 1,
        plan: kl_core::Plan::Pro,
        cell: "c1".into(),
        name: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kl_core::{BranchId, TenantId};

    fn t() -> TenantId {
        "aaaaaaaa-0000-4000-8000-000000000001".parse().unwrap()
    }

    #[test]
    fn client_messages() {
        assert_eq!(parse_client(r#"{"action":"ping"}"#), Some(ClientMsg::Ping));
        assert_eq!(
            parse_client(r#"{"action":"subscribe","stations":["kitchen"]}"#),
            Some(ClientMsg::Subscribe {
                stations: vec!["kitchen".into()]
            })
        );
        assert_eq!(parse_client("basura"), None);
    }

    #[test]
    fn waiter_subscribes_to_own_and_broadcast_topic_only() {
        let p = principal_for(t(), 7, Role::Waiter);
        let topics = subscription_topics(&p, &["waiter".into()]).unwrap();
        assert_eq!(topics.len(), 2);
        assert!(topics.iter().any(|x| x.ends_with("#s#waiter:7")));
        assert!(topics.iter().any(|x| x.ends_with("#s#waiter:-1")));
        // Un mesero no puede escuchar la cocina ni la caja.
        assert!(subscription_topics(&p, &["cashier".into()]).is_err());
    }

    #[test]
    fn kitchen_cannot_listen_bar() {
        let p = principal_for(t(), 4, Role::Kitchen);
        assert!(subscription_topics(&p, &["kitchen".into()]).is_ok());
        assert!(subscription_topics(&p, &["bar".into()]).is_err());
    }

    #[test]
    fn order_sent_reaches_kitchen_and_owner_not_other_waiter() {
        let ev = DomainEvent::new(
            EventType::OrderSent,
            t(),
            BranchId(1),
            Some(UserId(2)),
            json!({"server_id": 2, "areas": ["COCINA"], "table_number": 10}),
        );
        let topics: Vec<String> = event_topics(&ev, EventType::OrderSent)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        assert!(topics.iter().any(|x| x.ends_with("#s#kitchen")));
        assert!(topics.iter().any(|x| x.ends_with("#s#waiter:2")));
        assert!(!topics.iter().any(|x| x.ends_with("#s#bar")));
        assert!(!topics.iter().any(|x| x.ends_with("#s#waiter:3")));
        // Topics incluyen el tenant: otro restaurante nunca coincide.
        assert!(
            topics
                .iter()
                .all(|x| x.starts_with("t#aaaaaaaa-0000-4000-8000-000000000001#b#1#"))
        );
        let msg: Value = serde_json::from_str(&server_message(
            &ev,
            EventType::OrderSent,
            &Station::Kitchen,
        ))
        .unwrap();
        assert_eq!(msg["event"], "order.sent");
        assert_eq!(msg["topic"], "kitchen");
        assert_eq!(msg["data"]["table_number"], 10);
    }

    #[test]
    fn ws_principal_from_authorizer_context() {
        let p = principal_for(t(), 4, Role::Kitchen);
        let ev = json!({"requestContext": {"authorizer": p.to_authorizer_context()}});
        assert_eq!(ws_principal(&ev).unwrap().user_id, UserId(4));
        assert!(ws_principal(&json!({})).is_none());
    }
}
