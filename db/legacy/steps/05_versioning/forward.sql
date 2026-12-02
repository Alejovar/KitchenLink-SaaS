-- Paso 05: columnas para bloqueo optimista e identidad.
-- version: se incrementa en cada cambio de la mesa/orden; las actualizaciones condicionales
-- `WHERE version = ?` sustituyen la lectura-luego-escritura del PHP (lock_table.php).
CALL kl_add_col('restaurant_tables', 'version', 'INT NOT NULL DEFAULT 0');
CALL kl_add_col('orders', 'version', 'INT NOT NULL DEFAULT 0');
CALL kl_add_col('cash_shifts', 'version', 'INT NOT NULL DEFAULT 0');

-- Identidad en Cognito (sub) y PIN para segundo factor / autorización de gerente.
CALL kl_add_col('users', 'cognito_sub', 'VARCHAR(64) NULL DEFAULT NULL');
CALL kl_add_col('users', 'pin_hash', 'VARCHAR(255) NULL DEFAULT NULL');
CALL kl_add_index('users', 'uq_users_cognito_sub', '`cognito_sub`', 1);
