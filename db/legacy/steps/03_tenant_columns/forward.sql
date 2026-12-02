-- Paso 03: tenant_id + branch_id en todas las tablas de negocio, con DEFAULT = tenant piloto.
-- Las filas existentes quedan asignadas al piloto (relleno automático por el DEFAULT).
-- El PHP sigue funcionando: sus INSERT no mencionan estas columnas y toman el DEFAULT.
-- `roles` queda global (catálogo compartido).

CALL kl_add_tenant_cols('bar_production_history');
CALL kl_add_tenant_cols('cash_shifts');
CALL kl_add_tenant_cols('kitchen_production_history');
CALL kl_add_tenant_cols('login_attempts');
CALL kl_add_tenant_cols('menu_categories');
CALL kl_add_tenant_cols('modifiers');
CALL kl_add_tenant_cols('modifier_groups');
CALL kl_add_tenant_cols('orders');
CALL kl_add_tenant_cols('order_details');
CALL kl_add_tenant_cols('products');
CALL kl_add_tenant_cols('reservations');
CALL kl_add_tenant_cols('reservations_history');
CALL kl_add_tenant_cols('reservation_tables');
CALL kl_add_tenant_cols('restaurant_tables');
CALL kl_add_tenant_cols('sales_history');
CALL kl_add_tenant_cols('sales_history_details');
CALL kl_add_tenant_cols('tables');
CALL kl_add_tenant_cols('users');
CALL kl_add_tenant_cols('waiting_list');
CALL kl_add_tenant_cols('waiting_list_history');
CALL kl_add_tenant_cols('attendance_records');

-- Verificación: ninguna fila sin tenant.
SELECT 'order_details' t, COUNT(*) sin_tenant FROM order_details WHERE tenant_id IS NULL OR tenant_id = ''
UNION ALL SELECT 'users', COUNT(*) FROM users WHERE tenant_id IS NULL OR tenant_id = '';
