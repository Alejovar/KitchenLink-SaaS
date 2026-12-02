-- Rollback paso 02: restaura motor, colación de tabla y definición exacta de columnas de texto.
-- Nota: los caracteres fuera de latin1 escritos después de la migración se perderían en las
-- tablas que vuelvan a latin1; se listan antes de revertir.

SELECT b.table_name, b.engine, b.collation_name
FROM kl_engine_backup b WHERE b.collation_name LIKE 'latin1%';

DROP PROCEDURE IF EXISTS kl_restore_all;
DROP PROCEDURE IF EXISTS kl_restore_columns;
DELIMITER $$
CREATE PROCEDURE kl_restore_all()
BEGIN
    DECLARE done INT DEFAULT 0;
    DECLARE t VARCHAR(64);
    DECLARE e VARCHAR(32);
    DECLARE c VARCHAR(64);
    DECLARE cur CURSOR FOR SELECT table_name, engine, collation_name FROM kl_engine_backup;
    DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1;
    OPEN cur;
    l: LOOP
        FETCH cur INTO t, e, c;
        IF done = 1 THEN LEAVE l; END IF;
        IF EXISTS (SELECT 1 FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = t) THEN
            CALL kl_exec(CONCAT('ALTER TABLE `', t, '` CONVERT TO CHARACTER SET ', SUBSTRING_INDEX(c, '_', 1), ' COLLATE ', c));
            -- MyISAM no admite llaves foráneas: solo se revierte el motor si la tabla no participa en FKs.
            IF e = 'MyISAM' AND NOT EXISTS (
                SELECT 1 FROM information_schema.KEY_COLUMN_USAGE
                WHERE TABLE_SCHEMA = DATABASE() AND REFERENCED_TABLE_NAME IS NOT NULL
                  AND (TABLE_NAME = t OR REFERENCED_TABLE_NAME = t)) THEN
                CALL kl_exec(CONCAT('ALTER TABLE `', t, '` ENGINE=MyISAM'));
            END IF;
        END IF;
    END LOOP;
    CLOSE cur;
END$$

CREATE PROCEDURE kl_restore_columns()
BEGIN
    DECLARE done INT DEFAULT 0;
    DECLARE t, c, coll, tcoll VARCHAR(64);
    DECLARE ty, def, cmt TEXT;
    DECLARE nul VARCHAR(3);
    DECLARE cur CURSOR FOR
        SELECT b.table_name, b.column_name, b.column_type, b.is_nullable, b.column_default, b.collation_name,
               b.column_comment, e.collation_name
        FROM kl_column_backup b
        JOIN kl_engine_backup e ON e.table_name = b.table_name
        JOIN information_schema.COLUMNS i
          ON i.TABLE_SCHEMA = DATABASE() AND i.TABLE_NAME = b.table_name AND i.COLUMN_NAME = b.column_name
        WHERE i.COLUMN_TYPE <> b.column_type OR i.COLLATION_NAME <> b.collation_name;
    DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1;
    OPEN cur;
    l: LOOP
        FETCH cur INTO t, c, ty, nul, def, coll, cmt, tcoll;
        IF done = 1 THEN LEAVE l; END IF;
        -- Solo se declara charset/colación si difería de la de la tabla (como en el original).
        CALL kl_exec(CONCAT('ALTER TABLE `', t, '` MODIFY `', c, '` ', ty,
            IF(coll = tcoll, '', CONCAT(' CHARACTER SET ', SUBSTRING_INDEX(coll, '_', 1), ' COLLATE ', coll)),
            IF(nul = 'YES', ' NULL', ' NOT NULL'),
            IF(def IS NULL, IF(nul = 'YES', ' DEFAULT NULL', ''), CONCAT(' DEFAULT ''', REPLACE(def, '''', ''''''), '''')),
            ' COMMENT ''', REPLACE(cmt, '''', ''''''), ''''));
    END LOOP;
    CLOSE cur;
END$$
DELIMITER ;

CALL kl_restore_all();
CALL kl_restore_columns();
DROP PROCEDURE kl_restore_all;
DROP PROCEDURE kl_restore_columns;

-- La colación por defecto de la BD (kl_migration_settings.original_db_collation) la restaura
-- migrate.sh: ALTER DATABASE no se admite en sentencias preparadas.

DROP TABLE kl_engine_backup;
DROP TABLE kl_column_backup;
