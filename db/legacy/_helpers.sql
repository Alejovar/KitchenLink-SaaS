-- Procedimientos auxiliares idempotentes para la migración legada → multi-tenant.
-- Se cargan antes de cada paso (migrate.sh) y se eliminan al final de cada paso.
-- Compatibles con MySQL 8.0 / Aurora MySQL 3 (no existe ADD COLUMN IF NOT EXISTS).

DROP PROCEDURE IF EXISTS kl_exec;
DROP PROCEDURE IF EXISTS kl_add_col;
DROP PROCEDURE IF EXISTS kl_drop_col;
DROP PROCEDURE IF EXISTS kl_add_index;
DROP PROCEDURE IF EXISTS kl_drop_index;
DROP PROCEDURE IF EXISTS kl_add_tenant_cols;
DROP PROCEDURE IF EXISTS kl_drop_tenant_cols;

DELIMITER $$

CREATE PROCEDURE kl_exec(IN p_sql TEXT)
BEGIN
    SET @kl_sql = p_sql;
    PREPARE kl_stmt FROM @kl_sql;
    EXECUTE kl_stmt;
    DEALLOCATE PREPARE kl_stmt;
END$$

CREATE PROCEDURE kl_add_col(IN p_table VARCHAR(64), IN p_col VARCHAR(64), IN p_def TEXT)
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.TABLES
               WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = p_table)
       AND NOT EXISTS (SELECT 1 FROM information_schema.COLUMNS
               WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = p_table AND COLUMN_NAME = p_col) THEN
        CALL kl_exec(CONCAT('ALTER TABLE `', p_table, '` ADD COLUMN `', p_col, '` ', p_def));
    END IF;
END$$

CREATE PROCEDURE kl_drop_col(IN p_table VARCHAR(64), IN p_col VARCHAR(64))
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.COLUMNS
               WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = p_table AND COLUMN_NAME = p_col) THEN
        CALL kl_exec(CONCAT('ALTER TABLE `', p_table, '` DROP COLUMN `', p_col, '`'));
    END IF;
END$$

CREATE PROCEDURE kl_add_index(IN p_table VARCHAR(64), IN p_index VARCHAR(64), IN p_cols TEXT, IN p_unique TINYINT)
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.TABLES
               WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = p_table)
       AND NOT EXISTS (SELECT 1 FROM information_schema.STATISTICS
               WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = p_table AND INDEX_NAME = p_index) THEN
        CALL kl_exec(CONCAT('CREATE ', IF(p_unique = 1, 'UNIQUE ', ''), 'INDEX `', p_index, '` ON `', p_table, '` (', p_cols, ')'));
    END IF;
END$$

CREATE PROCEDURE kl_drop_index(IN p_table VARCHAR(64), IN p_index VARCHAR(64))
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.STATISTICS
               WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = p_table AND INDEX_NAME = p_index) THEN
        CALL kl_exec(CONCAT('DROP INDEX `', p_index, '` ON `', p_table, '`'));
    END IF;
END$$

-- Agrega tenant_id (DEFAULT = tenant piloto, para que el PHP siga insertando sin cambios)
-- y branch_id (DEFAULT 1), más índice (tenant_id, branch_id).
CREATE PROCEDURE kl_add_tenant_cols(IN p_table VARCHAR(64))
BEGIN
    DECLARE v_pilot CHAR(36);
    SELECT v INTO v_pilot FROM kl_migration_settings WHERE k = 'pilot_tenant_id';
    CALL kl_add_col(p_table, 'tenant_id', CONCAT('CHAR(36) NOT NULL DEFAULT ''', v_pilot, ''' FIRST'));
    CALL kl_add_col(p_table, 'branch_id', 'INT NOT NULL DEFAULT 1 AFTER `tenant_id`');
    CALL kl_add_index(p_table, CONCAT('ix_', p_table, '_tenant'), '`tenant_id`, `branch_id`', 0);
END$$

CREATE PROCEDURE kl_drop_tenant_cols(IN p_table VARCHAR(64))
BEGIN
    CALL kl_drop_index(p_table, CONCAT('ix_', p_table, '_tenant'));
    CALL kl_drop_col(p_table, 'branch_id');
    CALL kl_drop_col(p_table, 'tenant_id');
END$$

DELIMITER ;
