//! Acceso a datos de KitchenLink.
//!
//! - [`scoped`]: consultas con tenant obligatorio (la única forma de tocar tablas de negocio).
//! - [`platform`]: tablas globales, solo con `PlatformToken`.
//! - [`idempotency`]: claves de operación dentro de la transacción.
//! - [`audit`]: registro inmutable con cadena de hashes.
//! - [`Db`]: pool de conexiones (RDS Proxy en AWS, `DATABASE_URL` en local).

pub mod audit;
pub mod common;
pub mod idempotency;
pub mod json;
pub mod platform;
pub mod scoped;

pub use platform::{PlatformQuery, PlatformToken};
pub use scoped::{Arg, ScopedQuery, TenantCtx, scoped};
pub use sqlx::{Executor, MySql, MySqlConnection, Transaction};

use kl_core::{AppError, Result};
use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions};
use std::time::Duration;
use tokio::sync::OnceCell;

/// Pool de conexiones.
#[derive(Clone, Debug)]
pub struct Db {
    pool: MySqlPool,
}

static GLOBAL: OnceCell<Db> = OnceCell::const_new();

/// Secreto de Secrets Manager (formato de RDS).
#[derive(Debug, serde::Deserialize)]
#[allow(dead_code)]
struct DbSecret {
    host: String,
    #[serde(default = "default_port")]
    port: u16,
    username: String,
    password: String,
    #[serde(default = "default_db", alias = "dbname")]
    dbname: String,
}
fn default_port() -> u16 {
    3306
}
fn default_db() -> String {
    "KitchenLink".into()
}

impl Db {
    pub fn pool(&self) -> &MySqlPool {
        &self.pool
    }

    /// Pool compartido por invocaciones del mismo contenedor Lambda.
    pub async fn global() -> Result<&'static Db> {
        GLOBAL.get_or_try_init(Db::from_env).await
    }

    /// `DATABASE_URL` (local) o `KL_DB_SECRET_ARN` (AWS).
    pub async fn from_env() -> Result<Db> {
        let opts = if let Ok(url) = std::env::var("DATABASE_URL") {
            url.parse::<MySqlConnectOptions>()
                .map_err(|e| AppError::internal(format!("DATABASE_URL inválida: {e}")))?
        } else {
            Self::options_from_secret().await?
        };
        Self::connect_with(opts).await
    }

    pub async fn connect(url: &str) -> Result<Db> {
        let opts = url
            .parse::<MySqlConnectOptions>()
            .map_err(|e| AppError::internal(format!("url inválida: {e}")))?;
        Self::connect_with(opts).await
    }

    async fn connect_with(opts: MySqlConnectOptions) -> Result<Db> {
        // Zona horaria de sesión: UTC por defecto. Durante el strangler se puede igualar a la
        // del PHP (`-05:00`) con KL_DB_SESSION_TZ para que NOW() coincida (ADR-0006).
        let tz = std::env::var("KL_DB_SESSION_TZ").unwrap_or_else(|_| "+00:00".into());
        if !tz
            .chars()
            .all(|c| c.is_ascii_digit() || c == '+' || c == '-' || c == ':')
        {
            return Err(AppError::internal("KL_DB_SESSION_TZ inválida"));
        }
        let max: u32 = std::env::var("KL_DB_MAX_CONNECTIONS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2);
        let opts = opts.charset("utf8mb4");
        let pool = MySqlPoolOptions::new()
            .max_connections(max)
            .min_connections(0)
            .acquire_timeout(Duration::from_secs(5))
            .idle_timeout(Duration::from_secs(60))
            .after_connect(move |conn, _| {
                let tz = tz.clone();
                Box::pin(async move {
                    conn.execute(sqlx::AssertSqlSafe(format!(
                        "SET time_zone = '{tz}', SESSION transaction_isolation = 'READ-COMMITTED'"
                    )))
                    .await?;
                    Ok(())
                })
            })
            .connect_with(opts)
            .await
            .map_err(|e| AppError::internal(format!("conexión BD: {e}")))?;
        Ok(Db { pool })
    }

    #[cfg(feature = "aws")]
    async fn options_from_secret() -> Result<MySqlConnectOptions> {
        let arn = std::env::var("KL_DB_SECRET_ARN")
            .map_err(|_| AppError::internal("falta DATABASE_URL o KL_DB_SECRET_ARN"))?;
        let conf = aws_config::load_from_env().await;
        let sm = aws_sdk_secretsmanager::Client::new(&conf);
        let out = sm
            .get_secret_value()
            .secret_id(&arn)
            .send()
            .await
            .map_err(|e| AppError::internal(format!("secrets manager: {e}")))?;
        let raw = out
            .secret_string()
            .ok_or_else(|| AppError::internal("secreto vacío"))?;
        let s: DbSecret =
            serde_json::from_str(raw).map_err(|e| AppError::internal(format!("secreto: {e}")))?;
        Ok(MySqlConnectOptions::new()
            .host(&s.host)
            .port(s.port)
            .username(&s.username)
            .password(&s.password)
            .database(&s.dbname)
            .ssl_mode(sqlx::mysql::MySqlSslMode::Required))
    }

    #[cfg(not(feature = "aws"))]
    async fn options_from_secret() -> Result<MySqlConnectOptions> {
        Err(AppError::internal(
            "falta DATABASE_URL (compilado sin feature aws)",
        ))
    }

    /// Pool perezoso (no conecta hasta el primer uso). Para herramientas que solo inspeccionan
    /// rutas o configuración.
    pub fn lazy(url: &str) -> Result<Db> {
        let opts = url
            .parse::<MySqlConnectOptions>()
            .map_err(|e| AppError::internal(format!("url inválida: {e}")))?;
        Ok(Db {
            pool: MySqlPoolOptions::new()
                .max_connections(1)
                .connect_lazy_with(opts),
        })
    }

    pub async fn begin(&self) -> Result<Transaction<'static, MySql>> {
        self.pool
            .begin()
            .await
            .map_err(|e| AppError::internal(format!("begin: {e}")))
    }
}

/// Confirma la transacción mapeando el error.
pub async fn commit(tx: Transaction<'static, MySql>) -> Result<()> {
    tx.commit()
        .await
        .map_err(|e| AppError::internal(format!("commit: {e}")))
}

/// Falla con `Conflict` si una actualización optimista no afectó filas.
pub fn expect_updated(rows: u64, code: &'static str, msg: &str) -> Result<()> {
    if rows == 0 {
        Err(AppError::conflict(code, msg.to_string()))
    } else {
        Ok(())
    }
}
