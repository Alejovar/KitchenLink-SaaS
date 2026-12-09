//! Servicio `orders`: operación del mesero.
//!
//! Rutas `/v1/orders/...`.
//! Reglas preservadas del PHP + correcciones documentadas en docs/architecture/cambios-de-contrato.md.

pub mod advanced;
pub mod current;
pub mod holds;
pub mod menu;
pub mod notifications;
pub mod pending;
pub mod profile;
pub mod send;
pub mod tables;

use kl_authz::Principal;
use kl_db::{Db, TenantCtx};
use kl_events::Publisher;
use kl_http::{Router, opts};
use std::sync::Arc;

/// Estado compartido de la Lambda.
pub struct AppState {
    pub db: Db,
    pub events: Arc<Publisher>,
    /// Autorizaciones de gerente (DynamoDB). `None` en pruebas: solo el gerente opera avanzadas.
    pub sessions: Option<Arc<kl_ddb::Sessions>>,
    /// Apartados de stock 85 (DynamoDB). `None` en pruebas que no los usan: se descuenta al enviar.
    pub holds: Option<Arc<kl_ddb::Holds>>,
}

impl AppState {
    pub fn ctx(p: &Principal) -> TenantCtx {
        TenantCtx::from_principal(p)
    }

    /// Publica eventos del outbox tras el commit (no falla la petición).
    pub async fn flush(&self, ctx: &TenantCtx, ids: &[String]) {
        self.events.flush(&self.db, ctx, ids).await;
    }
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("orders", state)
        // ── Mesas ──
        .get("/v1/orders/tables", opts(), tables::list)
        .post("/v1/orders/tables", opts(), tables::create)
        .post(
            "/v1/orders/tables/{table_number}/lock",
            opts(),
            tables::lock,
        )
        .post(
            "/v1/orders/tables/{table_number}/renew-lock",
            opts(),
            tables::renew,
        )
        .post(
            "/v1/orders/tables/{table_number}/unlock",
            opts(),
            tables::unlock,
        )
        // ── Menú (TPV) ──
        .get("/v1/orders/menu/categories", opts(), menu::categories)
        .get(
            "/v1/orders/menu/categories/{category_id}/products",
            opts(),
            menu::products_by_category,
        )
        .get(
            "/v1/orders/menu/modifier-groups/{group_id}",
            opts(),
            menu::modifiers,
        )
        .get("/v1/orders/menu/search", opts(), menu::search)
        // ── Comanda ──
        .post("/v1/orders/holds", opts(), holds::sync)
        .post("/v1/orders/send", opts(), send::send_order)
        .get("/v1/orders/{order_id}", opts(), current::get_current_order)
        .get(
            "/v1/orders/tables/{table_number}/active-order",
            opts(),
            current::active_order_id,
        )
        // ── Órdenes pendientes del mesero ──
        .get("/v1/orders/pending", opts(), pending::list)
        .get(
            "/v1/orders/pending/{order_id}/batches/{batch_id}",
            opts(),
            pending::details,
        )
        .post(
            "/v1/orders/pending/complete",
            opts(),
            pending::mark_completed,
        )
        // ── Perfil del mesero ──
        .get("/v1/orders/profile", opts(), profile::server_profile)
        // ── Opciones avanzadas ──
        .post(
            "/v1/orders/manager-verify",
            opts(),
            advanced::verify_manager,
        )
        .get("/v1/orders/servers", opts(), advanced::server_list)
        .post(
            "/v1/orders/tables/guest-count",
            opts(),
            advanced::change_guest_count,
        )
        .post(
            "/v1/orders/tables/change-server",
            opts(),
            advanced::change_server,
        )
        .post(
            "/v1/orders/tables/change-number",
            opts(),
            advanced::change_table,
        )
        .get("/v1/orders/cancel-data", opts(), advanced::cancel_data)
        .post("/v1/orders/cancel-items", opts(), advanced::execute_cancel)
        .get("/v1/orders/move-data", opts(), advanced::move_data)
        .post("/v1/orders/move-items", opts(), advanced::execute_move)
        .get("/v1/orders/notifications", opts(), notifications::check)
        .get("/v1/orders/health", opts().public(), |_, _| async {
            Ok(kl_http::Reply::message("ok"))
        })
}
