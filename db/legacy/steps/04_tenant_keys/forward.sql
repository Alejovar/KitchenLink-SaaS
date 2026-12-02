-- Paso 04: llaves únicas por tenant e índices para las consultas calientes.
-- Primero se crean las nuevas (compuestas) y luego se eliminan las globales: en ningún momento
-- la tabla queda sin restricción de unicidad.

-- restaurant_tables: número de mesa único por tenant + sucursal (antes global).
CALL kl_add_index('restaurant_tables', 'uq_rt_tenant_table', '`tenant_id`, `branch_id`, `table_number`', 1);
CALL kl_drop_index('restaurant_tables', 'UK_TableNumber');

-- users: nombre de usuario único por tenant.
CALL kl_add_index('users', 'uq_users_tenant_user', '`tenant_id`, `user`', 1);
-- uq_user se usa como índice de la FK? No: la FK fk_users_roles usa rol_id. Se puede eliminar.
CALL kl_drop_index('users', 'uq_user');

-- menu_categories: nombre único por tenant.
CALL kl_add_index('menu_categories', 'uq_cat_tenant_name', '`tenant_id`, `category_name`', 1);
CALL kl_drop_index('menu_categories', 'UK_CategoryName');

-- Índices de rutas calientes (pantallas de cocina/barra, mesas, caja, reportes).
CALL kl_add_index('order_details', 'ix_od_station', '`tenant_id`, `branch_id`, `preparation_area`, `item_status`, `is_cancelled`', 0);
CALL kl_add_index('order_details', 'ix_od_order', '`tenant_id`, `order_id`', 0);
CALL kl_add_index('orders', 'ix_orders_table_status', '`tenant_id`, `table_id`, `status`', 0);
CALL kl_add_index('restaurant_tables', 'ix_rt_server', '`tenant_id`, `branch_id`, `assigned_server_id`', 0);
CALL kl_add_index('cash_shifts', 'ix_shift_status', '`tenant_id`, `branch_id`, `status`', 0);
CALL kl_add_index('products', 'ix_products_cat', '`tenant_id`, `category_id`', 0);
CALL kl_add_index('sales_history', 'ix_sales_time', '`tenant_id`, `branch_id`, `payment_time`', 0);
CALL kl_add_index('kitchen_production_history', 'ix_kph_tenant_time', '`tenant_id`, `branch_id`, `timestamp_completed`', 0);
CALL kl_add_index('bar_production_history', 'ix_bph_tenant_time', '`tenant_id`, `branch_id`, `timestamp_completed`', 0);
CALL kl_add_index('reservations', 'ix_res_tenant_date', '`tenant_id`, `branch_id`, `reservation_date`', 0);
CALL kl_add_index('attendance_records', 'ix_att_tenant_user', '`tenant_id`, `user_id`, `timestamp`', 0);
