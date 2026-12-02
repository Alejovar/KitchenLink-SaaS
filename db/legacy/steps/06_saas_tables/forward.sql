-- Paso 06: tablas nuevas de la plataforma SaaS (aditivas; el PHP no las usa).

-- ── Tenants (tabla GLOBAL de plataforma) ─────────────────────────────────────
CREATE TABLE IF NOT EXISTS tenants (
    tenant_id CHAR(36) NOT NULL PRIMARY KEY,
    slug VARCHAR(63) NOT NULL,
    name VARCHAR(150) NOT NULL,
    status ENUM('PROVISIONING','ACTIVE','GRACE','SUSPENDED','DELETING','DELETED') NOT NULL DEFAULT 'PROVISIONING',
    plan VARCHAR(20) NOT NULL DEFAULT 'trial',
    cell VARCHAR(16) NOT NULL DEFAULT 'c1',
    timezone VARCHAR(64) NOT NULL DEFAULT 'America/Mexico_City',
    owner_email VARCHAR(255) NULL,
    stripe_customer_id VARCHAR(64) NULL,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    suspended_at DATETIME NULL,
    deleted_at DATETIME NULL,
    UNIQUE KEY uq_tenants_slug (slug)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE IF NOT EXISTS branches (
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL,
    name VARCHAR(150) NOT NULL,
    timezone VARCHAR(64) NOT NULL DEFAULT 'America/Mexico_City',
    is_active TINYINT(1) NOT NULL DEFAULT 1,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (tenant_id, branch_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- ── Idempotencia (dentro de la transacción de negocio) ──────────────────────
CREATE TABLE IF NOT EXISTS idempotency_keys (
    tenant_id CHAR(36) NOT NULL,
    idem_key VARCHAR(64) NOT NULL,
    endpoint VARCHAR(64) NOT NULL,
    request_hash CHAR(64) NOT NULL,
    status ENUM('IN_PROGRESS','DONE') NOT NULL,
    response_status INT NULL,
    response_body JSON NULL,
    created_at DATETIME NOT NULL,
    PRIMARY KEY (tenant_id, idem_key),
    KEY ix_idem_created (created_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- ── Outbox de eventos ────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS event_outbox (
    id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL,
    event_id CHAR(36) NOT NULL,
    event_type VARCHAR(64) NOT NULL,
    source VARCHAR(64) NOT NULL,
    detail JSON NOT NULL,
    created_at DATETIME(3) NOT NULL,
    published_at DATETIME(3) NULL,
    UNIQUE KEY uq_outbox_event (event_id),
    KEY ix_outbox_pending (published_at, created_at),
    KEY ix_outbox_tenant (tenant_id, event_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- ── Auditoría inmutable ──────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS audit_log (
    id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL,
    actor_user_id BIGINT NULL,
    action VARCHAR(64) NOT NULL,
    entity VARCHAR(64) NOT NULL,
    entity_id VARCHAR(64) NOT NULL,
    details JSON NOT NULL,
    created_at VARCHAR(32) NOT NULL COMMENT 'UTC con microsegundos; forma parte del hash',
    prev_hash CHAR(64) NOT NULL,
    hash CHAR(64) NOT NULL,
    KEY ix_audit_tenant (tenant_id, id),
    KEY ix_audit_action (tenant_id, action, id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Cabeza de la cadena por tenant: se bloquea (FOR UPDATE) para serializar inserciones sin
-- dar a la aplicación privilegio UPDATE sobre audit_log. La integridad se verifica con
-- audit_log.prev_hash/hash; esta tabla es solo un cursor.
CREATE TABLE IF NOT EXISTS audit_chain_heads (
    tenant_id CHAR(36) NOT NULL PRIMARY KEY,
    branch_id INT NOT NULL DEFAULT 0,
    last_hash CHAR(64) NOT NULL,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

DROP TRIGGER IF EXISTS trg_audit_no_update;
DROP TRIGGER IF EXISTS trg_audit_no_delete;
CREATE TRIGGER trg_audit_no_update BEFORE UPDATE ON audit_log FOR EACH ROW
    SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'audit_log es inmutable';
CREATE TRIGGER trg_audit_no_delete BEFORE DELETE ON audit_log FOR EACH ROW
    SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'audit_log es inmutable';

-- Auditoría de plataforma (acciones de superadmin; GLOBAL).
CREATE TABLE IF NOT EXISTS platform_audit_log (
    id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    actor VARCHAR(128) NOT NULL,
    action VARCHAR(64) NOT NULL,
    target_tenant_id CHAR(36) NULL,
    details JSON NOT NULL,
    created_at DATETIME(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    KEY ix_paudit_tenant (target_tenant_id, id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- ── Biometría: consentimiento y plantillas cifradas ─────────────────────────
CREATE TABLE IF NOT EXISTS biometric_consents (
    id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL,
    user_id INT NOT NULL,
    notice_version VARCHAR(32) NOT NULL,
    accepted TINYINT(1) NOT NULL,
    recorded_by INT NULL,
    recorded_at DATETIME NOT NULL,
    revoked_at DATETIME NULL,
    evidence_hash CHAR(64) NULL COMMENT 'hash del documento firmado, si existe',
    KEY ix_consent_user (tenant_id, user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE IF NOT EXISTS face_templates (
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL,
    user_id INT NOT NULL,
    ciphertext VARBINARY(4096) NOT NULL COMMENT 'AES-256-GCM del descriptor (128 f32)',
    nonce VARBINARY(12) NOT NULL,
    key_version INT NOT NULL,
    created_at DATETIME NOT NULL,
    expires_at DATETIME NULL COMMENT 'retención: baja del empleado + N días',
    PRIMARY KEY (tenant_id, user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Llave de datos por tenant cifrada con KMS (envelope encryption).
CREATE TABLE IF NOT EXISTS tenant_keys (
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL DEFAULT 0,
    purpose VARCHAR(32) NOT NULL,
    key_version INT NOT NULL,
    encrypted_data_key VARBINARY(1024) NOT NULL,
    kms_key_id VARCHAR(255) NOT NULL,
    created_at DATETIME NOT NULL,
    PRIMARY KEY (tenant_id, purpose, key_version)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- ── Feature flags, uso y facturación ────────────────────────────────────────
CREATE TABLE IF NOT EXISTS feature_flags (
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL DEFAULT 0,
    flag VARCHAR(64) NOT NULL,
    enabled TINYINT(1) NOT NULL,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    PRIMARY KEY (tenant_id, flag)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE IF NOT EXISTS usage_counters (
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL DEFAULT 0,
    period CHAR(7) NOT NULL COMMENT 'YYYY-MM',
    metric VARCHAR(32) NOT NULL,
    value BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (tenant_id, period, metric)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE IF NOT EXISTS subscriptions (
    tenant_id CHAR(36) NOT NULL PRIMARY KEY,
    branch_id INT NOT NULL DEFAULT 0,
    stripe_customer_id VARCHAR(64) NULL,
    stripe_subscription_id VARCHAR(64) NULL,
    status VARCHAR(32) NOT NULL DEFAULT 'trialing',
    plan VARCHAR(20) NOT NULL DEFAULT 'trial',
    current_period_end DATETIME NULL,
    grace_until DATETIME NULL,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    KEY ix_sub_stripe (stripe_subscription_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Webhooks de Stripe procesados (GLOBAL; idempotencia por event id).
CREATE TABLE IF NOT EXISTS billing_events (
    stripe_event_id VARCHAR(255) NOT NULL PRIMARY KEY,
    type VARCHAR(128) NOT NULL,
    target_tenant_id CHAR(36) NULL,
    received_at DATETIME NOT NULL,
    processed_at DATETIME NULL,
    payload_hash CHAR(64) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- ── Trabajos asíncronos (reportes, exportes) ────────────────────────────────
CREATE TABLE IF NOT EXISTS report_jobs (
    job_id CHAR(36) NOT NULL PRIMARY KEY,
    tenant_id CHAR(36) NOT NULL,
    branch_id INT NOT NULL,
    requested_by INT NOT NULL,
    kind VARCHAR(32) NOT NULL,
    params JSON NOT NULL,
    status ENUM('QUEUED','RUNNING','DONE','FAILED') NOT NULL DEFAULT 'QUEUED',
    s3_key VARCHAR(512) NULL,
    error VARCHAR(500) NULL,
    created_at DATETIME NOT NULL,
    finished_at DATETIME NULL,
    KEY ix_jobs_tenant (tenant_id, created_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Rol de plataforma (superadministración del SaaS; nunca se asigna a usuarios de un restaurante).
INSERT IGNORE INTO roles (id, rol_name) VALUES (99, 'superadmin');

-- ── Tenant piloto ────────────────────────────────────────────────────────────
INSERT IGNORE INTO tenants (tenant_id, slug, name, status, plan, cell)
SELECT (SELECT v FROM kl_migration_settings WHERE k = 'pilot_tenant_id'),
       (SELECT v FROM kl_migration_settings WHERE k = 'pilot_slug'),
       'Restaurante piloto', 'ACTIVE', 'pro', 'c1';
INSERT IGNORE INTO branches (tenant_id, branch_id, name)
SELECT (SELECT v FROM kl_migration_settings WHERE k = 'pilot_tenant_id'), 1, 'Matriz';
INSERT IGNORE INTO subscriptions (tenant_id, status, plan)
SELECT (SELECT v FROM kl_migration_settings WHERE k = 'pilot_tenant_id'), 'active', 'pro';
