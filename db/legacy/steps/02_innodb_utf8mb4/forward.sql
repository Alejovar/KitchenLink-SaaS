-- Paso 02: todas las tablas a InnoDB + utf8mb4 (colación única utf8mb4_unicode_ci).
-- Motivo: las tablas MyISAM (order_details, products, modifiers, restaurant_tables, ...) no
-- tienen transacciones ni FOR UPDATE efectivo; hoy send_order/process_payment no son atómicos.
-- Una sola colación en todo el esquema: mezclar utf8mb4_general_ci y unicode_ci rompe las
-- comparaciones entre tablas (error 1267).
-- Se respaldan motor, colación de tabla y definición de cada columna de texto para que el
-- rollback deje el esquema idéntico (CONVERT TO amplía TEXT→MEDIUMTEXT y pisa colaciones
-- explícitas como utf8mb4_bin).
-- Duración: cada ALTER copia la tabla y la bloquea. Ejecutar en ventana de mantenimiento.

CREATE TABLE IF NOT EXISTS kl_engine_backup (
    table_name VARCHAR(64) NOT NULL PRIMARY KEY,
    engine VARCHAR(32) NOT NULL,
    collation_name VARCHAR(64) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE IF NOT EXISTS kl_column_backup (
    table_name VARCHAR(64) NOT NULL,
    column_name VARCHAR(64) NOT NULL,
    column_type TEXT NOT NULL,
    is_nullable VARCHAR(3) NOT NULL,
    column_default TEXT NULL,
    collation_name VARCHAR(64) NOT NULL,
    column_comment TEXT NOT NULL,
    PRIMARY KEY (table_name, column_name)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

INSERT IGNORE INTO kl_migration_settings (k, v)
SELECT 'original_db_collation', DEFAULT_COLLATION_NAME
FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = DATABASE();

INSERT IGNORE INTO kl_engine_backup (table_name, engine, collation_name)
SELECT TABLE_NAME, ENGINE, TABLE_COLLATION
FROM information_schema.TABLES
WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE'
  AND TABLE_NAME NOT LIKE 'kl\_%';

INSERT IGNORE INTO kl_column_backup
SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, COLLATION_NAME, COLUMN_COMMENT
FROM information_schema.COLUMNS
WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME NOT LIKE 'kl\_%' AND COLLATION_NAME IS NOT NULL;

ALTER DATABASE CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;

DROP PROCEDURE IF EXISTS kl_convert_all;
DELIMITER $$
CREATE PROCEDURE kl_convert_all()
BEGIN
    DECLARE done INT DEFAULT 0;
    DECLARE t VARCHAR(64);
    DECLARE cur CURSOR FOR
        SELECT TABLE_NAME FROM information_schema.TABLES
        WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE'
          AND TABLE_NAME NOT LIKE 'kl\_%'
          AND (ENGINE <> 'InnoDB' OR TABLE_COLLATION <> 'utf8mb4_unicode_ci');
    DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1;
    OPEN cur;
    l: LOOP
        FETCH cur INTO t;
        IF done = 1 THEN LEAVE l; END IF;
        CALL kl_exec(CONCAT('ALTER TABLE `', t, '` ENGINE=InnoDB'));
        CALL kl_exec(CONCAT('ALTER TABLE `', t, '` CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci'));
    END LOOP;
    CLOSE cur;
END$$

-- Conserva las colaciones binarias explícitas (p. ej. sales_history.payment_methods utf8mb4_bin).
CREATE PROCEDURE kl_keep_bin_collations()
BEGIN
    DECLARE done INT DEFAULT 0;
    DECLARE t, c VARCHAR(64);
    DECLARE ty, def, cmt TEXT;
    DECLARE nul VARCHAR(3);
    DECLARE cur CURSOR FOR
        SELECT b.table_name, b.column_name, i.COLUMN_TYPE, b.is_nullable, b.column_default, b.column_comment
        FROM kl_column_backup b
        JOIN information_schema.COLUMNS i
          ON i.TABLE_SCHEMA = DATABASE() AND i.TABLE_NAME = b.table_name AND i.COLUMN_NAME = b.column_name
        WHERE b.collation_name LIKE '%\_bin' AND i.COLLATION_NAME <> 'utf8mb4_bin';
    DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1;
    OPEN cur;
    l: LOOP
        FETCH cur INTO t, c, ty, nul, def, cmt;
        IF done = 1 THEN LEAVE l; END IF;
        CALL kl_exec(CONCAT('ALTER TABLE `', t, '` MODIFY `', c, '` ', ty,
            ' CHARACTER SET utf8mb4 COLLATE utf8mb4_bin',
            IF(nul = 'YES', ' NULL', ' NOT NULL'),
            IF(def IS NULL, IF(nul = 'YES', ' DEFAULT NULL', ''), CONCAT(' DEFAULT ''', REPLACE(def, '''', ''''''), '''')),
            ' COMMENT ''', REPLACE(cmt, '''', ''''''), ''''));
    END LOOP;
    CLOSE cur;
END$$
DELIMITER ;

CALL kl_convert_all();
CALL kl_keep_bin_collations();
DROP PROCEDURE kl_convert_all;
DROP PROCEDURE kl_keep_bin_collations;

-- Verificación: no debe quedar ninguna tabla no-InnoDB.
SELECT TABLE_NAME, ENGINE, TABLE_COLLATION FROM information_schema.TABLES
WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' AND ENGINE <> 'InnoDB';
