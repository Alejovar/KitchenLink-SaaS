-- Rollback paso 04: restaura las llaves únicas globales. Falla (por duplicados) si hay varios
-- tenants con el mismo número de mesa/usuario/categoría; el paso 03 rollback ya lo impide.
CALL kl_add_index('restaurant_tables', 'UK_TableNumber', '`table_number`', 1);
CALL kl_drop_index('restaurant_tables', 'uq_rt_tenant_table');
CALL kl_add_index('users', 'uq_user', '`user`', 1);
CALL kl_drop_index('users', 'uq_users_tenant_user');
CALL kl_add_index('menu_categories', 'UK_CategoryName', '`category_name`', 1);
CALL kl_drop_index('menu_categories', 'uq_cat_tenant_name');

CALL kl_drop_index('order_details', 'ix_od_station');
CALL kl_drop_index('order_details', 'ix_od_order');
CALL kl_drop_index('orders', 'ix_orders_table_status');
CALL kl_drop_index('restaurant_tables', 'ix_rt_server');
CALL kl_drop_index('cash_shifts', 'ix_shift_status');
CALL kl_drop_index('products', 'ix_products_cat');
CALL kl_drop_index('sales_history', 'ix_sales_time');
CALL kl_drop_index('kitchen_production_history', 'ix_kph_tenant_time');
CALL kl_drop_index('bar_production_history', 'ix_bph_tenant_time');
CALL kl_drop_index('reservations', 'ix_res_tenant_date');
CALL kl_drop_index('attendance_records', 'ix_att_tenant_user');
