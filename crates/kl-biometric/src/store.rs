//! Almacén de plantillas faciales cifradas por tenant (`face_templates`, `tenant_keys`,
//! `biometric_consents`).
//!
//! Llaves (envelope encryption):
//! - AWS: llave de datos AES-256 por tenant generada con KMS `GenerateDataKey` sobre la CMK
//!   biométrica (`KL_KMS_BIOMETRIC_KEY_ID`); se guarda cifrada en `tenant_keys` y se descifra con
//!   KMS `Decrypt` (cacheada en memoria del contenedor 5 min). La CMK solo la puede usar el rol
//!   de `kl-attendance`/`kl-auth` (política de llave en Terraform).
//! - Local: HMAC-SHA256(llave maestra de desarrollo, tenant) — `KL_LOCAL_BIOMETRIC_KEY` (hex 64).

use crate::{
    DEFAULT_MARGIN, DEFAULT_THRESHOLD, Descriptor, ENROLL_CONSISTENCY, MatchResult, Sealed,
    consistent, open, seal_many, vote,
};
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use kl_core::{AppError, Result, TenantId};
use kl_db::{Db, TenantCtx, scoped};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[async_trait]
pub trait KeyProvider: Send + Sync {
    /// Llave vigente (versión, bytes) para cifrar; la crea si no existe.
    async fn current(&self, db: &Db, ctx: &TenantCtx) -> Result<(i32, [u8; 32])>;
    /// Llave de una versión concreta para descifrar.
    async fn get(&self, db: &Db, ctx: &TenantCtx, version: i32) -> Result<[u8; 32]>;
}

/// Desarrollo local (sin KMS).
pub struct LocalKeys {
    master: Vec<u8>,
}

impl LocalKeys {
    pub fn from_env() -> Result<Self> {
        if std::env::var("KL_ENV").as_deref() != Ok("local") {
            return Err(AppError::internal("LocalKeys solo con KL_ENV=local"));
        }
        let hex_key = std::env::var("KL_LOCAL_BIOMETRIC_KEY")
            .map_err(|_| AppError::internal("falta KL_LOCAL_BIOMETRIC_KEY"))?;
        let master = hex::decode(hex_key.trim())
            .map_err(|_| AppError::internal("KL_LOCAL_BIOMETRIC_KEY no es hex"))?;
        if master.len() != 32 {
            return Err(AppError::internal(
                "KL_LOCAL_BIOMETRIC_KEY debe ser de 32 bytes",
            ));
        }
        Ok(Self { master })
    }

    pub fn new(master: &[u8]) -> Self {
        Self {
            master: master.to_vec(),
        }
    }

    fn derive(&self, tenant: TenantId, version: i32) -> [u8; 32] {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.master).expect("hmac");
        mac.update(format!("kl-face|{tenant}|{version}").as_bytes());
        mac.finalize().into_bytes().into()
    }
}

#[async_trait]
impl KeyProvider for LocalKeys {
    async fn current(&self, _db: &Db, ctx: &TenantCtx) -> Result<(i32, [u8; 32])> {
        Ok((1, self.derive(ctx.tenant_id(), 1)))
    }
    async fn get(&self, _db: &Db, ctx: &TenantCtx, version: i32) -> Result<[u8; 32]> {
        Ok(self.derive(ctx.tenant_id(), version))
    }
}

/// Llaves de datos descifradas por (tenant, versión), con su instante de carga.
type KeyCache = HashMap<(TenantId, i32), (Instant, [u8; 32])>;

/// KMS (AWS).
pub struct KmsKeys {
    client: aws_sdk_kms::Client,
    key_id: String,
    cache: Mutex<KeyCache>,
}

const KEY_PURPOSE: &str = "biometric";

impl KmsKeys {
    pub async fn from_env() -> Result<Self> {
        let key_id = std::env::var("KL_KMS_BIOMETRIC_KEY_ID")
            .map_err(|_| AppError::internal("falta KL_KMS_BIOMETRIC_KEY_ID"))?;
        let conf = aws_config::load_from_env().await;
        Ok(Self {
            client: aws_sdk_kms::Client::new(&conf),
            key_id,
            cache: Mutex::new(HashMap::new()),
        })
    }

    fn cached(&self, t: TenantId, v: i32) -> Option<[u8; 32]> {
        let c = self.cache.lock().unwrap();
        c.get(&(t, v))
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(300))
            .map(|(_, k)| *k)
    }

    fn to_key(b: &[u8]) -> Result<[u8; 32]> {
        b.try_into()
            .map_err(|_| AppError::internal("llave de datos de tamaño inválido"))
    }

    fn context(t: TenantId) -> (String, String) {
        // Contexto de cifrado: KMS exige el mismo contexto para descifrar (y queda en CloudTrail).
        ("kl:tenant".to_string(), t.to_string())
    }
}

#[async_trait]
impl KeyProvider for KmsKeys {
    async fn current(&self, db: &Db, ctx: &TenantCtx) -> Result<(i32, [u8; 32])> {
        let row = scoped(
            ctx,
            "SELECT key_version FROM tenant_keys WHERE tenant_id = :tenant AND purpose = ? ORDER BY key_version DESC LIMIT 1",
        )?
        .bind(KEY_PURPOSE)
        .fetch_one_json(db.pool())
        .await?;
        if let Some(v) = row.and_then(|r| r["key_version"].as_i64()) {
            let v = v as i32;
            return Ok((v, self.get(db, ctx, v).await?));
        }
        let (k, v) = Self::context(ctx.tenant_id());
        let out = self
            .client
            .generate_data_key()
            .key_id(&self.key_id)
            .key_spec(aws_sdk_kms::types::DataKeySpec::Aes256)
            .encryption_context(k, v)
            .send()
            .await
            .map_err(|e| AppError::internal(format!("kms generate: {e}")))?;
        let plain = Self::to_key(
            out.plaintext()
                .ok_or_else(|| AppError::internal("kms sin plaintext"))?
                .as_ref(),
        )?;
        let blob = out
            .ciphertext_blob()
            .ok_or_else(|| AppError::internal("kms sin blob"))?
            .as_ref()
            .to_vec();
        let res = scoped(
            ctx,
            "INSERT INTO tenant_keys (tenant_id, branch_id, purpose, key_version, encrypted_data_key, kms_key_id, created_at) \
             VALUES (:tenant, 0, ?, 1, ?, ?, UTC_TIMESTAMP())",
        )?
        .bind(KEY_PURPOSE)
        .bind(hex::encode(&blob))
        .bind(self.key_id.as_str())
        .execute(db.pool())
        .await;
        match res {
            Ok(_) => {
                self.cache
                    .lock()
                    .unwrap()
                    .insert((ctx.tenant_id(), 1), (Instant::now(), plain));
                Ok((1, plain))
            }
            // Otra invocación la creó en paralelo: usar la suya.
            Err(e) if e.code == "DUPLICATE" => Ok((1, self.get(db, ctx, 1).await?)),
            Err(e) => Err(e),
        }
    }

    async fn get(&self, db: &Db, ctx: &TenantCtx, version: i32) -> Result<[u8; 32]> {
        if let Some(k) = self.cached(ctx.tenant_id(), version) {
            return Ok(k);
        }
        let row = scoped(
            ctx,
            "SELECT encrypted_data_key FROM tenant_keys WHERE tenant_id = :tenant AND purpose = ? AND key_version = ?",
        )?
        .bind(KEY_PURPOSE)
        .bind(version)
        .fetch_one_json(db.pool())
        .await?
        .ok_or_else(|| AppError::internal("llave biométrica inexistente"))?;
        let blob = hex::decode(row["encrypted_data_key"].as_str().unwrap_or_default())
            .map_err(|_| AppError::internal("blob de llave corrupto"))?;
        let (k, v) = Self::context(ctx.tenant_id());
        let out = self
            .client
            .decrypt()
            .ciphertext_blob(aws_sdk_kms::primitives::Blob::new(blob))
            .key_id(&self.key_id)
            .encryption_context(k, v)
            .send()
            .await
            .map_err(|e| AppError::internal(format!("kms decrypt: {e}")))?;
        let plain = Self::to_key(
            out.plaintext()
                .ok_or_else(|| AppError::internal("kms sin plaintext"))?
                .as_ref(),
        )?;
        self.cache
            .lock()
            .unwrap()
            .insert((ctx.tenant_id(), version), (Instant::now(), plain));
        Ok(plain)
    }
}

/// Operaciones sobre plantillas.
pub struct FaceStore {
    pub db: Db,
    pub keys: Box<dyn KeyProvider>,
    pub threshold: f32,
}

/// Retención por defecto tras la baja del empleado (a validar por el abogado).
pub const DEFAULT_RETENTION_DAYS: i64 = 30;

impl FaceStore {
    pub fn new(db: Db, keys: Box<dyn KeyProvider>) -> Self {
        let threshold = std::env::var("KL_FACE_THRESHOLD")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_THRESHOLD);
        Self {
            db,
            keys,
            threshold,
        }
    }

    /// Identifica a un empleado ACTIVO del tenant/sucursal con consentimiento vigente.
    pub async fn identify(&self, ctx: &TenantCtx, probe: &Descriptor) -> Result<MatchResult> {
        self.identify_frames(ctx, std::slice::from_ref(probe)).await
    }

    /// Igual que `identify`, con varios cuadros del mismo intento (votación, ver `vote`).
    pub async fn identify_frames(
        &self,
        ctx: &TenantCtx,
        probes: &[Descriptor],
    ) -> Result<MatchResult> {
        let rows = scoped(
            ctx,
            "SELECT f.user_id, f.ciphertext, f.nonce, f.key_version FROM face_templates f \
             JOIN users u ON u.id = f.user_id AND u.tenant_id = :tenant \
             WHERE f.tenant_id = :tenant AND f.branch_id = :branch AND u.status = 'ACTIVO' \
               AND (f.expires_at IS NULL OR f.expires_at > UTC_TIMESTAMP()) \
               AND EXISTS (SELECT 1 FROM biometric_consents c WHERE c.tenant_id = :tenant AND c.user_id = f.user_id \
                           AND c.accepted = 1 AND c.revoked_at IS NULL)",
        )?
        .fetch_all(self.db.pool())
        .await?;
        let mut gallery = Vec::with_capacity(rows.len());
        let tenant = ctx.tenant_id().to_string();
        for r in rows {
            use sqlx_row::get;
            let user_id: i64 = get(&r, "user_id")?;
            let version: i32 = get::<i64>(&r, "key_version")? as i32;
            let key = self.keys.get(&self.db, ctx, version).await?;
            let sealed = Sealed {
                ciphertext: get(&r, "ciphertext")?,
                nonce: get(&r, "nonce")?,
            };
            match open(&key, &tenant, user_id, &sealed) {
                Ok(samples) => gallery.extend(samples.into_iter().map(|d| (user_id, d))),
                Err(e) => {
                    tracing::error!(user_id, error = %e, "plantilla no descifrable; se omite")
                }
            }
        }
        Ok(vote(probes, &gallery, self.threshold, DEFAULT_MARGIN))
    }

    /// Registra/reemplaza la plantilla de un empleado con su consentimiento.
    pub async fn enroll(
        &self,
        ctx: &TenantCtx,
        user_id: i64,
        samples: &[Descriptor],
        notice_version: &str,
        recorded_by: i64,
    ) -> Result<()> {
        let (version, key) = self.keys.current(&self.db, ctx).await?;
        if !consistent(samples, ENROLL_CONSISTENCY) {
            return Err(AppError::bad_request(
                "Las muestras no parecen de la misma persona. Repite la captura con una sola persona frente a la cámara.",
            ));
        }
        let sealed = seal_many(&key, &ctx.tenant_id().to_string(), user_id, samples)?;
        let mut tx = self.db.begin().await?;
        let exists = scoped(
            ctx,
            "SELECT id FROM users WHERE tenant_id = :tenant AND id = ? AND status = 'ACTIVO'",
        )?
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
        if exists.is_none() {
            return Err(AppError::not_found("Empleado no encontrado o inactivo."));
        }
        scoped(
            ctx,
            "INSERT INTO biometric_consents (tenant_id, branch_id, user_id, notice_version, accepted, recorded_by, recorded_at) \
             VALUES (:tenant, :branch, ?, ?, 1, ?, UTC_TIMESTAMP())",
        )?
        .bind(user_id)
        .bind(notice_version)
        .bind(recorded_by)
        .execute(&mut *tx)
        .await?;
        scoped(
            ctx,
            "DELETE FROM face_templates WHERE tenant_id = :tenant AND user_id = ?",
        )?
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        scoped(
            ctx,
            "INSERT INTO face_templates (tenant_id, branch_id, user_id, ciphertext, nonce, key_version, created_at) \
             VALUES (:tenant, :branch, ?, UNHEX(?), UNHEX(?), ?, UTC_TIMESTAMP())",
        )?
        .bind(user_id)
        .bind(sqlx_bytes(&sealed.ciphertext))
        .bind(sqlx_bytes(&sealed.nonce))
        .bind(version)
        .execute(&mut *tx)
        .await?;
        kl_db::audit::record(
            &mut tx,
            ctx,
            Some(kl_core::UserId(recorded_by)),
            kl_db::audit::AuditAction::FaceEnrolled,
            "user",
            user_id,
            serde_json::json!({"notice_version": notice_version, "key_version": version, "samples": samples.len()}),
        )
        .await?;
        kl_db::commit(tx).await
    }

    /// Borra la plantilla y revoca el consentimiento (derecho de cancelación / baja).
    pub async fn delete(&self, ctx: &TenantCtx, user_id: i64, by: i64) -> Result<bool> {
        let mut tx = self.db.begin().await?;
        let (n, _) = scoped(
            ctx,
            "DELETE FROM face_templates WHERE tenant_id = :tenant AND user_id = ?",
        )?
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        scoped(
            ctx,
            "UPDATE biometric_consents SET revoked_at = UTC_TIMESTAMP() WHERE tenant_id = :tenant AND user_id = ? AND revoked_at IS NULL",
        )?
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        kl_db::audit::record(
            &mut tx,
            ctx,
            Some(kl_core::UserId(by)),
            kl_db::audit::AuditAction::FaceDeleted,
            "user",
            user_id,
            serde_json::json!({}),
        )
        .await?;
        kl_db::commit(tx).await?;
        Ok(n > 0)
    }
}

/// Los VARBINARY se enlazan como hex y se convierten en SQL con `UNHEX(?)` (no se amplía `Arg`).
fn sqlx_bytes(b: &[u8]) -> String {
    hex::encode(b)
}

mod sqlx_row {
    use kl_core::{AppError, Result};

    pub fn get<T>(r: &kl_db::json::MySqlRowRef, col: &str) -> Result<T>
    where
        T: FromCol,
    {
        T::from_col(r, col)
    }

    pub trait FromCol: Sized {
        fn from_col(r: &kl_db::json::MySqlRowRef, col: &str) -> Result<Self>;
    }
    impl FromCol for i64 {
        fn from_col(r: &kl_db::json::MySqlRowRef, col: &str) -> Result<Self> {
            kl_db::json::get_i64(r, col).ok_or_else(|| AppError::internal(format!("columna {col}")))
        }
    }
    impl FromCol for Vec<u8> {
        fn from_col(r: &kl_db::json::MySqlRowRef, col: &str) -> Result<Self> {
            kl_db::json::get_bytes(r, col)
                .ok_or_else(|| AppError::internal(format!("columna {col}")))
        }
    }
}
