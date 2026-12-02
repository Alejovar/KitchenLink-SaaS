-- Paso 07 (SOLO tras retirar el PHP, Fase 9). NO forma parte de `migrate.sh up` por defecto.
-- 1. Quita el DEFAULT del tenant piloto: a partir de aquí, un INSERT sin tenant_id falla.
-- 2. Elimina el descriptor facial en texto claro de `users` (ya migrado a face_templates cifrado
--    por `kl-attendance migrate-faces`) y el session_token legado.

DROP PROCEDURE IF EXISTS kl_drop_defaults;
DELIMITER $$
CREATE PROCEDURE kl_drop_defaults()
BEGIN
    DECLARE done INT DEFAULT 0;
    DECLARE t VARCHAR(64);
    DECLARE cur CURSOR FOR
        SELECT TABLE_NAME FROM information_schema.COLUMNS
        WHERE TABLE_SCHEMA = DATABASE() AND COLUMN_NAME = 'tenant_id' AND COLUMN_DEFAULT IS NOT NULL;
    DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1;
    OPEN cur;
    l: LOOP
        FETCH cur INTO t;
        IF done = 1 THEN LEAVE l; END IF;
        CALL kl_exec(CONCAT('ALTER TABLE `', t, '` ALTER COLUMN `tenant_id` DROP DEFAULT'));
    END LOOP;
    CLOSE cur;
END$$
DELIMITER ;
CALL kl_drop_defaults();
DROP PROCEDURE kl_drop_defaults;

-- Verificación previa obligatoria: todos los descriptores migrados.
SET @pending = (SELECT COUNT(*) FROM users u
    WHERE u.face_descriptor IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM face_templates f WHERE CAST(f.tenant_id AS BINARY) = CAST(u.tenant_id AS BINARY) AND f.user_id = u.id));
SET @sql = IF(@pending > 0,
  'SIGNAL SQLSTATE ''45000'' SET MESSAGE_TEXT = ''Hay descriptores faciales sin migrar a face_templates''',
  'SELECT ''ok'' AS precheck');
PREPARE s FROM @sql; EXECUTE s; DEALLOCATE PREPARE s;

CALL kl_drop_col('users', 'face_descriptor');
CALL kl_drop_col('users', 'session_token');
