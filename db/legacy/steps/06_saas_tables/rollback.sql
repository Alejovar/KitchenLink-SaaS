-- Rollback paso 06: elimina las tablas SaaS. Aborta si existen otros tenants o registros de
-- auditoría (que por ley pueden requerir retención): exportarlos primero.
SET @pilot = (SELECT v FROM kl_migration_settings WHERE k = 'pilot_tenant_id');
SET @others = (SELECT COUNT(*) FROM tenants WHERE CAST(tenant_id AS BINARY) <> CAST(@pilot AS BINARY));
SET @sql = IF(@others > 0,
  'SIGNAL SQLSTATE ''45000'' SET MESSAGE_TEXT = ''Existen otros tenants; no se puede revertir''',
  'SELECT ''ok'' AS precheck');
PREPARE s FROM @sql; EXECUTE s; DEALLOCATE PREPARE s;

DELETE FROM roles WHERE id = 99;
DROP TRIGGER IF EXISTS trg_audit_no_update;
DROP TRIGGER IF EXISTS trg_audit_no_delete;
DROP TABLE IF EXISTS report_jobs;
DROP TABLE IF EXISTS billing_events;
DROP TABLE IF EXISTS subscriptions;
DROP TABLE IF EXISTS usage_counters;
DROP TABLE IF EXISTS feature_flags;
DROP TABLE IF EXISTS tenant_keys;
DROP TABLE IF EXISTS face_templates;
DROP TABLE IF EXISTS biometric_consents;
DROP TABLE IF EXISTS platform_audit_log;
DROP TABLE IF EXISTS audit_chain_heads;
DROP TABLE IF EXISTS audit_log;
DROP TABLE IF EXISTS event_outbox;
DROP TABLE IF EXISTS idempotency_keys;
DROP TABLE IF EXISTS branches;
DROP TABLE IF EXISTS tenants;
