-- Paso 01: tablas de control de la migración y tenant piloto.
-- El tenant piloto es el restaurante actual (despliegue PHP). Su UUID se genera una sola vez
-- y se reutiliza en todos los pasos. Para fijarlo de antemano:
--   INSERT INTO kl_migration_settings VALUES ('pilot_tenant_id', '<uuid>') antes de este paso.

CREATE TABLE IF NOT EXISTS kl_migration_settings (
    k VARCHAR(64) NOT NULL PRIMARY KEY,
    v VARCHAR(255) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

INSERT IGNORE INTO kl_migration_settings (k, v) VALUES ('pilot_tenant_id', UUID());
INSERT IGNORE INTO kl_migration_settings (k, v) VALUES ('pilot_slug', 'piloto');

CREATE TABLE IF NOT EXISTS kl_legacy_migrations (
    step VARCHAR(64) NOT NULL PRIMARY KEY,
    applied_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
