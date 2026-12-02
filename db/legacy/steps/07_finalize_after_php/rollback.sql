-- Rollback paso 07: restaura columnas (vacías) y el DEFAULT del piloto.
-- Los descriptores en claro NO se restauran (decisión de privacidad): el PHP volvería a operar
-- sin login facial hasta re-enrolar.
CALL kl_add_col('users', 'session_token', 'VARCHAR(255) NULL DEFAULT NULL');
CALL kl_add_col('users', 'face_descriptor', 'TEXT NULL DEFAULT NULL');

DROP PROCEDURE IF EXISTS kl_restore_defaults;
DELIMITER $$
CREATE PROCEDURE kl_restore_defaults()
BEGIN
    DECLARE done INT DEFAULT 0;
    DECLARE t VARCHAR(64);
    DECLARE v_pilot CHAR(36);
    DECLARE cur CURSOR FOR
        SELECT TABLE_NAME FROM information_schema.COLUMNS
        WHERE TABLE_SCHEMA = DATABASE() AND COLUMN_NAME = 'tenant_id' AND COLUMN_DEFAULT IS NULL
          AND TABLE_NAME NOT IN ('tenants','idempotency_keys','event_outbox','audit_log','biometric_consents',
                                 'face_templates','tenant_keys','feature_flags','usage_counters','subscriptions',
                                 'report_jobs','branches');
    DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1;
    SELECT v INTO v_pilot FROM kl_migration_settings WHERE k = 'pilot_tenant_id';
    OPEN cur;
    l: LOOP
        FETCH cur INTO t;
        IF done = 1 THEN LEAVE l; END IF;
        CALL kl_exec(CONCAT('ALTER TABLE `', t, '` ALTER COLUMN `tenant_id` SET DEFAULT ''', v_pilot, ''''));
    END LOOP;
    CLOSE cur;
END$$
DELIMITER ;
CALL kl_restore_defaults();
DROP PROCEDURE kl_restore_defaults;
