-- Rollback paso 01. Solo procede si no quedan pasos posteriores aplicados.
SET @pending = (SELECT COUNT(*) FROM kl_legacy_migrations WHERE step <> '01_settings');
SET @sql = IF(@pending > 0,
  'SIGNAL SQLSTATE ''45000'' SET MESSAGE_TEXT = ''Revierte primero los pasos posteriores''',
  'DROP TABLE IF EXISTS kl_migration_settings');
PREPARE s FROM @sql; EXECUTE s; DEALLOCATE PREPARE s;
-- kl_legacy_migrations la elimina migrate.sh al final.
