//! Tablas con datos de un tenant: exportación (portabilidad) y borrado (baja).
//!
//! El orden respeta las llaves foráneas (hijas antes que padres). `audit_log` NO se borra: es
//! inmutable (triggers + permisos) y se conserva el plazo legal; su purga final la hace un DBA con
//! el procedimiento del runbook de baja de tenant.

/// (tabla, SELECT para exportar, DELETE para borrar)
pub const TENANT_TABLES: &[(&str, &str, &str)] = &[
    (
        "order_details",
        "SELECT * FROM order_details WHERE tenant_id = :tenant",
        "DELETE FROM order_details WHERE tenant_id = :tenant",
    ),
    (
        "orders",
        "SELECT * FROM orders WHERE tenant_id = :tenant",
        "DELETE FROM orders WHERE tenant_id = :tenant",
    ),
    (
        "restaurant_tables",
        "SELECT * FROM restaurant_tables WHERE tenant_id = :tenant",
        "DELETE FROM restaurant_tables WHERE tenant_id = :tenant",
    ),
    (
        "kitchen_production_history",
        "SELECT * FROM kitchen_production_history WHERE tenant_id = :tenant",
        "DELETE FROM kitchen_production_history WHERE tenant_id = :tenant",
    ),
    (
        "bar_production_history",
        "SELECT * FROM bar_production_history WHERE tenant_id = :tenant",
        "DELETE FROM bar_production_history WHERE tenant_id = :tenant",
    ),
    (
        "sales_history_details",
        "SELECT * FROM sales_history_details WHERE tenant_id = :tenant",
        "DELETE FROM sales_history_details WHERE tenant_id = :tenant",
    ),
    (
        "sales_history",
        "SELECT * FROM sales_history WHERE tenant_id = :tenant",
        "DELETE FROM sales_history WHERE tenant_id = :tenant",
    ),
    (
        "reservation_tables",
        "SELECT * FROM reservation_tables WHERE tenant_id = :tenant",
        "DELETE FROM reservation_tables WHERE tenant_id = :tenant",
    ),
    (
        "reservations",
        "SELECT * FROM reservations WHERE tenant_id = :tenant",
        "DELETE FROM reservations WHERE tenant_id = :tenant",
    ),
    (
        "reservations_history",
        "SELECT * FROM reservations_history WHERE tenant_id = :tenant",
        "DELETE FROM reservations_history WHERE tenant_id = :tenant",
    ),
    (
        "waiting_list",
        "SELECT * FROM waiting_list WHERE tenant_id = :tenant",
        "DELETE FROM waiting_list WHERE tenant_id = :tenant",
    ),
    (
        "waiting_list_history",
        "SELECT * FROM waiting_list_history WHERE tenant_id = :tenant",
        "DELETE FROM waiting_list_history WHERE tenant_id = :tenant",
    ),
    (
        "tables",
        "SELECT * FROM tables WHERE tenant_id = :tenant",
        "DELETE FROM tables WHERE tenant_id = :tenant",
    ),
    (
        "attendance_records",
        "SELECT * FROM attendance_records WHERE tenant_id = :tenant",
        "DELETE FROM attendance_records WHERE tenant_id = :tenant",
    ),
    // Biometría: se borra sin exportar (no se entrega en la exportación; ver privacidad).
    (
        "face_templates",
        "",
        "DELETE FROM face_templates WHERE tenant_id = :tenant",
    ),
    (
        "biometric_consents",
        "SELECT * FROM biometric_consents WHERE tenant_id = :tenant",
        "DELETE FROM biometric_consents WHERE tenant_id = :tenant",
    ),
    (
        "tenant_keys",
        "",
        "DELETE FROM tenant_keys WHERE tenant_id = :tenant",
    ),
    (
        "cash_shifts",
        "SELECT * FROM cash_shifts WHERE tenant_id = :tenant",
        "DELETE FROM cash_shifts WHERE tenant_id = :tenant",
    ),
    (
        "products",
        "SELECT * FROM products WHERE tenant_id = :tenant",
        "DELETE FROM products WHERE tenant_id = :tenant",
    ),
    (
        "modifiers",
        "SELECT * FROM modifiers WHERE tenant_id = :tenant",
        "DELETE FROM modifiers WHERE tenant_id = :tenant",
    ),
    (
        "modifier_groups",
        "SELECT * FROM modifier_groups WHERE tenant_id = :tenant",
        "DELETE FROM modifier_groups WHERE tenant_id = :tenant",
    ),
    (
        "menu_categories",
        "SELECT * FROM menu_categories WHERE tenant_id = :tenant",
        "DELETE FROM menu_categories WHERE tenant_id = :tenant",
    ),
    (
        "login_attempts",
        "",
        "DELETE FROM login_attempts WHERE tenant_id = :tenant",
    ),
    (
        "idempotency_keys",
        "",
        "DELETE FROM idempotency_keys WHERE tenant_id = :tenant",
    ),
    (
        "event_outbox",
        "",
        "DELETE FROM event_outbox WHERE tenant_id = :tenant",
    ),
    (
        "report_jobs",
        "SELECT * FROM report_jobs WHERE tenant_id = :tenant",
        "DELETE FROM report_jobs WHERE tenant_id = :tenant",
    ),
    (
        "usage_counters",
        "SELECT * FROM usage_counters WHERE tenant_id = :tenant",
        "DELETE FROM usage_counters WHERE tenant_id = :tenant",
    ),
    (
        "feature_flags",
        "SELECT * FROM feature_flags WHERE tenant_id = :tenant",
        "DELETE FROM feature_flags WHERE tenant_id = :tenant",
    ),
    // Usuarios: se exportan sin hash de contraseña/PIN (columnas filtradas al exportar).
    (
        "users",
        "SELECT id, branch_id, user, name, rol_id, status FROM users WHERE tenant_id = :tenant",
        "DELETE FROM users WHERE tenant_id = :tenant",
    ),
    (
        "subscriptions",
        "SELECT * FROM subscriptions WHERE tenant_id = :tenant",
        "DELETE FROM subscriptions WHERE tenant_id = :tenant",
    ),
    (
        "branches",
        "SELECT * FROM branches WHERE tenant_id = :tenant",
        "DELETE FROM branches WHERE tenant_id = :tenant",
    ),
    (
        "audit_log",
        "SELECT * FROM audit_log WHERE tenant_id = :tenant",
        "",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_statement_is_tenant_scoped() {
        for (t, sel, del) in TENANT_TABLES {
            for sql in [sel, del] {
                if !sql.is_empty() {
                    kl_db::scoped::check_tenant_sql(sql).unwrap_or_else(|e| panic!("{t}: {e}"));
                }
            }
        }
    }

    #[test]
    fn covers_all_business_tables_in_schema() {
        // Toda tabla con tenant_id del esquema consolidado debe estar aquí (o la baja dejaría datos).
        let schema = include_str!("../../../db/migrations/0001_schema.sql");
        let mut missing = vec![];
        let mut current = None;
        for line in schema.lines() {
            if let Some(rest) = line.strip_prefix("CREATE TABLE `") {
                current = rest.split('`').next().map(str::to_string);
            }
            if line.trim_start().starts_with("`tenant_id`")
                && let Some(t) = current.take()
            {
                let skip = ["tenants", "audit_chain_heads"];
                if !skip.contains(&t.as_str()) && !TENANT_TABLES.iter().any(|(n, _, _)| *n == t) {
                    missing.push(t);
                }
            }
        }
        assert!(
            missing.is_empty(),
            "tablas con tenant_id sin cubrir en baja/exportación: {missing:?}"
        );
    }
}
