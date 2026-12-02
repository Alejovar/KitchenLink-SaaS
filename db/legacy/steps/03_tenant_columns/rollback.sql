-- Rollback paso 03. ATENCIÓN: si ya existen filas de otros tenants (no piloto), se aborta para
-- no mezclar datos de restaurantes distintos en un esquema sin tenant.
SET @pilot = (SELECT v FROM kl_migration_settings WHERE k = 'pilot_tenant_id');
SET @others = (SELECT
    (SELECT COUNT(*) FROM users WHERE CAST(tenant_id AS BINARY) <> CAST(@pilot AS BINARY)) +
    (SELECT COUNT(*) FROM orders WHERE CAST(tenant_id AS BINARY) <> CAST(@pilot AS BINARY)) +
    (SELECT COUNT(*) FROM products WHERE CAST(tenant_id AS BINARY) <> CAST(@pilot AS BINARY)) +
    (SELECT COUNT(*) FROM sales_history WHERE CAST(tenant_id AS BINARY) <> CAST(@pilot AS BINARY)));
SET @sql = IF(@others > 0,
  'SIGNAL SQLSTATE ''45000'' SET MESSAGE_TEXT = ''Existen datos de otros tenants: exporta y elimina esos tenants antes de revertir''',
  'SELECT ''ok'' AS precheck');
PREPARE s FROM @sql; EXECUTE s; DEALLOCATE PREPARE s;

CALL kl_drop_tenant_cols('bar_production_history');
CALL kl_drop_tenant_cols('cash_shifts');
CALL kl_drop_tenant_cols('kitchen_production_history');
CALL kl_drop_tenant_cols('login_attempts');
CALL kl_drop_tenant_cols('menu_categories');
CALL kl_drop_tenant_cols('modifiers');
CALL kl_drop_tenant_cols('modifier_groups');
CALL kl_drop_tenant_cols('orders');
CALL kl_drop_tenant_cols('order_details');
CALL kl_drop_tenant_cols('products');
CALL kl_drop_tenant_cols('reservations');
CALL kl_drop_tenant_cols('reservations_history');
CALL kl_drop_tenant_cols('reservation_tables');
CALL kl_drop_tenant_cols('restaurant_tables');
CALL kl_drop_tenant_cols('sales_history');
CALL kl_drop_tenant_cols('sales_history_details');
CALL kl_drop_tenant_cols('tables');
CALL kl_drop_tenant_cols('users');
CALL kl_drop_tenant_cols('waiting_list');
CALL kl_drop_tenant_cols('waiting_list_history');
CALL kl_drop_tenant_cols('attendance_records');
