//! Servicio `orders`: operación del mesero.
//!
//! Rutas `/v1/orders/...` y alias legados `/src/api/orders/...php` (strangler).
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
        .get(
            "/v1/orders/tables",
            opts().alias("/src/api/orders/get_tables.php"),
            tables::list,
        )
        .post(
            "/v1/orders/tables",
            opts().alias("/src/api/orders/create_table.php"),
            tables::create,
        )
        .post(
            "/v1/orders/tables/{table_number}/lock",
            opts().alias("/src/api/orders/lock_table.php"),
            tables::lock,
        )
        .post(
            "/v1/orders/tables/{table_number}/renew-lock",
            opts().alias("/src/api/orders/renew_lock.php"),
            tables::renew,
        )
        .post(
            "/v1/orders/tables/{table_number}/unlock",
            opts().alias("/src/api/orders/unlock_table.php"),
            tables::unlock,
        )
        // ── Menú (TPV) ──
        .get("/v1/orders/menu/categories", opts(), menu::categories)
        .get(
            "/v1/orders/menu/categories/{category_id}/products",
            opts().alias("/src/api/orders/tpv/get_products_by_category.php"),
            menu::products_by_category,
        )
        .get(
            "/v1/orders/menu/modifier-groups/{group_id}",
            opts().alias("/src/api/orders/tpv/get_product_modifiers.php"),
            menu::modifiers,
        )
        .get(
            "/v1/orders/menu/search",
            opts().alias("/src/api/orders/tpv/search_products.php"),
            menu::search,
        )
        // ── Comanda ──
        .post("/v1/orders/holds", opts(), holds::sync)
        .post(
            "/v1/orders/send",
            opts()
                .alias("/src/api/orders/tpv/send_order.php")
                .legacy_errors_200(),
            send::send_order,
        )
        .get(
            "/v1/orders/{order_id}",
            opts().alias("/src/api/orders/tpv/get_current_order.php"),
            current::get_current_order,
        )
        .get(
            "/v1/orders/tables/{table_number}/active-order",
            opts().alias("/src/api/orders/get_active_order_id.php"),
            current::active_order_id,
        )
        // ── Órdenes pendientes del mesero ──
        .get(
            "/v1/orders/pending",
            opts().alias("/src/api/orders/pending_orders/get_pending_orders.php"),
            pending::list,
        )
        .get(
            "/v1/orders/pending/{order_id}/batches/{batch_id}",
            opts().alias("/src/api/orders/pending_orders/get_order_details.php"),
            pending::details,
        )
        .post(
            "/v1/orders/pending/complete",
            opts().alias("/src/api/orders/pending_orders/mark_as_completed.php"),
            pending::mark_completed,
        )
        // ── Perfil del mesero ──
        .get(
            "/v1/orders/profile",
            opts().alias("/src/api/orders/get_server_profile.php"),
            profile::server_profile,
        )
        // ── Opciones avanzadas ──
        .post(
            "/v1/orders/manager-verify",
            opts().alias("/src/api/orders/auth/verify_manager.php"),
            advanced::verify_manager,
        )
        .get(
            "/v1/orders/servers",
            opts().alias("/src/api/orders/advanced_options/get_server_list.php"),
            advanced::server_list,
        )
        .post(
            "/v1/orders/tables/guest-count",
            opts().alias("/src/api/orders/advanced_options/change_guest_count.php"),
            advanced::change_guest_count,
        )
        .post(
            "/v1/orders/tables/change-server",
            opts().alias("/src/api/orders/advanced_options/change_server.php"),
            advanced::change_server,
        )
        .post(
            "/v1/orders/tables/change-number",
            opts().alias("/src/api/orders/advanced_options/change_table.php"),
            advanced::change_table,
        )
        .get(
            "/v1/orders/cancel-data",
            opts().alias("/src/api/orders/advanced_options/get_cancel_data.php"),
            advanced::cancel_data,
        )
        .post(
            "/v1/orders/cancel-items",
            opts().alias("/src/api/orders/advanced_options/execute_cancel.php"),
            advanced::execute_cancel,
        )
        .get(
            "/v1/orders/move-data",
            opts().alias("/src/api/orders/advanced_options/get_move_data.php"),
            advanced::move_data,
        )
        .post(
            "/v1/orders/move-items",
            opts().alias("/src/api/orders/advanced_options/execute_move.php"),
            advanced::execute_move,
        )
        .get(
            "/v1/orders/notifications",
            opts().alias("/src/php/ajax_check_notifications.php"),
            notifications::check,
        )
        .get("/v1/orders/health", opts().public(), |_, _| async {
            Ok(kl_http::Reply::message("ok"))
        })
}
