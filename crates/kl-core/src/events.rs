//! Eventos de dominio (ver docs/CONVENTIONS.md §6) y su enrutamiento a estaciones de tiempo real.

use crate::ids::{BranchId, TenantId, UserId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use uuid::Uuid;

/// Estación de suscripción en el WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Station {
    /// Mesero concreto (RLS: solo recibe eventos de sus mesas).
    Waiter(i64),
    Kitchen,
    Bar,
    Cashier,
    Manager,
    Hostess,
}

impl Station {
    /// Nombre usado en el topic (`waiter:12`, `kitchen`, ...).
    pub fn topic_name(&self) -> String {
        match self {
            Station::Waiter(id) => format!("waiter:{id}"),
            Station::Kitchen => "kitchen".into(),
            Station::Bar => "bar".into(),
            Station::Cashier => "cashier".into(),
            Station::Manager => "manager".into(),
            Station::Hostess => "hostess".into(),
        }
    }

    /// Topic interno: `t#{tenant}#b#{branch}#s#{station}`.
    pub fn topic(&self, tenant: TenantId, branch: BranchId) -> String {
        format!("t#{}#b#{}#s#{}", tenant, branch.0, self.topic_name())
    }

    /// Parseo desde la solicitud del cliente; `waiter` se resuelve al usuario autenticado.
    pub fn from_client(name: &str, user: UserId) -> Option<Station> {
        Some(match name {
            "waiter" => Station::Waiter(user.0),
            "kitchen" => Station::Kitchen,
            "bar" => Station::Bar,
            "cashier" => Station::Cashier,
            "manager" => Station::Manager,
            "hostess" => Station::Hostess,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventType {
    #[serde(rename = "table.opened")]
    TableOpened,
    #[serde(rename = "table.updated")]
    TableUpdated,
    #[serde(rename = "table.closed")]
    TableClosed,
    #[serde(rename = "table.locked")]
    TableLocked,
    #[serde(rename = "table.unlocked")]
    TableUnlocked,
    #[serde(rename = "order.sent")]
    OrderSent,
    #[serde(rename = "item.status_changed")]
    ItemStatusChanged,
    #[serde(rename = "item.cancelled")]
    ItemCancelled,
    #[serde(rename = "item.moved")]
    ItemMoved,
    #[serde(rename = "prebill.requested")]
    PrebillRequested,
    #[serde(rename = "prebill.cancelled")]
    PrebillCancelled,
    #[serde(rename = "payment.completed")]
    PaymentCompleted,
    #[serde(rename = "shift.opened")]
    ShiftOpened,
    #[serde(rename = "shift.closed")]
    ShiftClosed,
    #[serde(rename = "menu.stock_changed")]
    MenuStockChanged,
    #[serde(rename = "reservation.changed")]
    ReservationChanged,
    #[serde(rename = "waitlist.changed")]
    WaitlistChanged,
    #[serde(rename = "tenant.provisioned")]
    TenantProvisioned,
    #[serde(rename = "tenant.suspended")]
    TenantSuspended,
    #[serde(rename = "tenant.deleted")]
    TenantDeleted,
    #[serde(rename = "report.ready")]
    ReportReady,
}

impl EventType {
    pub const ALL: [EventType; 21] = [
        EventType::TableOpened,
        EventType::TableUpdated,
        EventType::TableClosed,
        EventType::TableLocked,
        EventType::TableUnlocked,
        EventType::OrderSent,
        EventType::ItemStatusChanged,
        EventType::ItemCancelled,
        EventType::ItemMoved,
        EventType::PrebillRequested,
        EventType::PrebillCancelled,
        EventType::PaymentCompleted,
        EventType::ShiftOpened,
        EventType::ShiftClosed,
        EventType::MenuStockChanged,
        EventType::ReservationChanged,
        EventType::WaitlistChanged,
        EventType::TenantProvisioned,
        EventType::TenantSuspended,
        EventType::TenantDeleted,
        EventType::ReportReady,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            EventType::TableOpened => "table.opened",
            EventType::TableUpdated => "table.updated",
            EventType::TableClosed => "table.closed",
            EventType::TableLocked => "table.locked",
            EventType::TableUnlocked => "table.unlocked",
            EventType::OrderSent => "order.sent",
            EventType::ItemStatusChanged => "item.status_changed",
            EventType::ItemCancelled => "item.cancelled",
            EventType::ItemMoved => "item.moved",
            EventType::PrebillRequested => "prebill.requested",
            EventType::PrebillCancelled => "prebill.cancelled",
            EventType::PaymentCompleted => "payment.completed",
            EventType::ShiftOpened => "shift.opened",
            EventType::ShiftClosed => "shift.closed",
            EventType::MenuStockChanged => "menu.stock_changed",
            EventType::ReservationChanged => "reservation.changed",
            EventType::WaitlistChanged => "waitlist.changed",
            EventType::TenantProvisioned => "tenant.provisioned",
            EventType::TenantSuspended => "tenant.suspended",
            EventType::TenantDeleted => "tenant.deleted",
            EventType::ReportReady => "report.ready",
        }
    }

    /// `source` de EventBridge.
    pub fn source(self) -> &'static str {
        use EventType::*;
        match self {
            TableOpened | TableUpdated | TableLocked | TableUnlocked | OrderSent
            | ItemCancelled | ItemMoved => "kitchenlink.orders",
            ItemStatusChanged => "kitchenlink.kitchen",
            TableClosed | PrebillRequested | PrebillCancelled | PaymentCompleted | ShiftOpened
            | ShiftClosed => "kitchenlink.cashier",
            MenuStockChanged => "kitchenlink.inventory",
            ReservationChanged | WaitlistChanged => "kitchenlink.reservations",
            TenantProvisioned | TenantSuspended | TenantDeleted => "kitchenlink.tenants",
            ReportReady => "kitchenlink.reports",
        }
    }
}

impl FromStr for EventType {
    type Err = crate::AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        EventType::ALL
            .iter()
            .copied()
            .find(|e| e.as_str() == s)
            .ok_or_else(|| crate::AppError::bad_request(format!("evento desconocido: {s}")))
    }
}

/// Evento publicado en EventBridge (`detail`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DomainEvent {
    #[serde(skip)]
    pub event_type: Option<EventType>,
    pub tenant_id: TenantId,
    pub branch_id: BranchId,
    pub event_id: Uuid,
    pub occurred_at: DateTime<Utc>,
    pub actor_user_id: Option<i64>,
    /// Datos del evento. Campos conocidos que usa el enrutador:
    /// `server_id` (mesero dueño), `areas` (["COCINA","BARRA"]), `requested_by`.
    pub data: serde_json::Value,
}

impl DomainEvent {
    pub fn new(
        event_type: EventType,
        tenant_id: TenantId,
        branch_id: BranchId,
        actor: Option<UserId>,
        data: serde_json::Value,
    ) -> Self {
        Self {
            event_type: Some(event_type),
            tenant_id,
            branch_id,
            event_id: Uuid::new_v4(),
            occurred_at: Utc::now(),
            actor_user_id: actor.map(|u| u.0),
            data,
        }
    }

    fn server_id(&self) -> Option<i64> {
        self.data.get("server_id").and_then(|v| v.as_i64())
    }

    fn areas(&self) -> Vec<String> {
        self.data
            .get("areas")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Estaciones que deben recibir el evento (CONVENTIONS §6).
    pub fn target_stations(&self, event_type: EventType) -> Vec<Station> {
        use EventType::*;
        let mut out: Vec<Station> = Vec::new();
        let waiter = self.server_id().map(Station::Waiter);
        let areas = self.areas();
        let push_areas = |out: &mut Vec<Station>| {
            if areas.is_empty() {
                out.push(Station::Kitchen);
                out.push(Station::Bar);
            } else {
                if areas.iter().any(|a| a == "COCINA") {
                    out.push(Station::Kitchen);
                }
                if areas.iter().any(|a| a == "BARRA") {
                    out.push(Station::Bar);
                }
            }
        };
        match event_type {
            TableOpened | TableUpdated | TableClosed => {
                out.extend(waiter);
                out.extend([Station::Manager, Station::Cashier, Station::Hostess]);
            }
            TableLocked | TableUnlocked => {
                out.extend(waiter);
                out.push(Station::Manager);
            }
            OrderSent => {
                push_areas(&mut out);
                out.extend(waiter);
            }
            ItemStatusChanged => {
                push_areas(&mut out);
                out.extend(waiter);
                out.push(Station::Manager);
            }
            ItemCancelled | ItemMoved => {
                push_areas(&mut out);
                out.extend(waiter);
            }
            PrebillRequested | PrebillCancelled => {
                out.push(Station::Cashier);
                out.extend(waiter);
            }
            PaymentCompleted => {
                out.push(Station::Cashier);
                out.extend(waiter);
                out.push(Station::Manager);
            }
            ShiftOpened | ShiftClosed => {
                out.extend([
                    Station::Manager,
                    Station::Cashier,
                    Station::Kitchen,
                    Station::Bar,
                    Station::Hostess,
                ]);
                // Todos los meseros: se usa el comodín de estación `waiter:*` en realtime.
                out.push(Station::Waiter(-1));
            }
            MenuStockChanged => {
                out.push(Station::Manager);
                out.push(Station::Waiter(-1));
            }
            ReservationChanged | WaitlistChanged => {
                out.extend([Station::Hostess, Station::Manager]);
            }
            ReportReady => {
                if let Some(req) = self.data.get("requested_by").and_then(|v| v.as_i64()) {
                    out.push(Station::Waiter(req));
                }
                out.push(Station::Manager);
            }
            TenantProvisioned | TenantSuspended | TenantDeleted => {}
        }
        out.dedup();
        out
    }
}

/// `Station::Waiter(-1)` significa "todos los meseros de la sucursal".
pub const ALL_WAITERS: i64 = -1;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(data: serde_json::Value) -> DomainEvent {
        DomainEvent::new(
            EventType::OrderSent,
            TenantId::generate(),
            BranchId(1),
            Some(UserId(5)),
            data,
        )
    }

    #[test]
    fn event_names_roundtrip() {
        for e in EventType::ALL {
            assert_eq!(e.as_str().parse::<EventType>().unwrap(), e);
            let s = serde_json::to_string(&e).unwrap();
            assert_eq!(s, format!("\"{}\"", e.as_str()));
        }
    }

    #[test]
    fn order_sent_routes_to_area_and_owner() {
        let e = ev(json!({"server_id": 7, "areas": ["BARRA"]}));
        let st = e.target_stations(EventType::OrderSent);
        assert_eq!(st, vec![Station::Bar, Station::Waiter(7)]);
    }

    #[test]
    fn order_sent_without_areas_goes_to_both() {
        let e = ev(json!({"server_id": 7}));
        let st = e.target_stations(EventType::OrderSent);
        assert!(st.contains(&Station::Kitchen) && st.contains(&Station::Bar));
    }

    #[test]
    fn waiter_never_gets_other_waiters_table_events() {
        let e = ev(json!({"server_id": 7}));
        let st = e.target_stations(EventType::TableUpdated);
        assert!(st.contains(&Station::Waiter(7)));
        assert!(!st.contains(&Station::Waiter(8)));
    }

    #[test]
    fn topic_format() {
        let t: TenantId = "6f1c2b9e-1111-4222-8333-944455556666".parse().unwrap();
        assert_eq!(
            Station::Waiter(3).topic(t, BranchId(2)),
            "t#6f1c2b9e-1111-4222-8333-944455556666#b#2#s#waiter:3"
        );
        assert_eq!(
            Station::from_client("waiter", UserId(9)),
            Some(Station::Waiter(9))
        );
        assert_eq!(Station::from_client("root", UserId(9)), None);
    }
}
