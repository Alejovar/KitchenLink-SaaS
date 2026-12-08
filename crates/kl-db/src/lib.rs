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

/// Secreto de Secrets Manager. El secreto que administra RDS (`manage_master_user_password`)
/// solo trae `username` y `password`: host, puerto y base llegan por `KL_DB_HOST`, `KL_DB_PORT` y
/// `KL_DB_NAME` (Terraform). Si el secreto sí los trae (formato clásico de RDS), las variables
/// de entorno tienen prioridad.
#[derive(Debug, serde::Deserialize)]
#[allow(dead_code)]
struct DbSecret {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    username: String,
    password: String,
    #[serde(default, alias = "dbname")]
    dbname: Option<String>,
}

/// (host, puerto, base) combinando entorno y secreto.
#[allow(dead_code)]
fn resolve_target(
    s: &DbSecret,
    env: impl Fn(&str) -> Option<String>,
) -> Result<(String, u16, String)> {
    let host = env("KL_DB_HOST")
        .or_else(|| s.host.clone())
        .ok_or_else(|| AppError::internal("falta KL_DB_HOST (el secreto no trae host)"))?;
    let port = match env("KL_DB_PORT") {
        Some(p) => p
            .parse()
            .map_err(|_| AppError::internal("KL_DB_PORT inválido"))?,
        None => s.port.unwrap_or(3306),
    };
    let db = env("KL_DB_NAME")
        .or_else(|| s.dbname.clone())
        .unwrap_or_else(|| "KitchenLink".into());
    Ok((host, port, db))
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
        let (host, port, db) = resolve_target(&s, |k| std::env::var(k).ok())?;
        Ok(MySqlConnectOptions::new()
            .host(&host)
            .port(port)
            .username(&s.username)
            .password(&s.password)
            .database(&db)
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

#[cfg(test)]
mod secret_tests {
    use super::*;

    fn secret(json: &str) -> DbSecret {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn rds_managed_secret_uses_env() {
        // Formato real del secreto administrado por RDS: solo usuario y contraseña.
        let s = secret(r#"{"username":"kladmin","password":"x"}"#);
        let env = |k: &str| match k {
            "KL_DB_HOST" => Some("cluster.example".to_string()),
            "KL_DB_NAME" => Some("kitchenlink".to_string()),
            _ => None,
        };
        assert_eq!(
            resolve_target(&s, env).unwrap(),
            ("cluster.example".into(), 3306, "kitchenlink".into())
        );
        assert!(resolve_target(&s, |_| None).is_err());
    }

    #[test]
    fn classic_secret_and_env_priority() {
        let s = secret(r#"{"host":"h","port":3307,"username":"u","password":"p","dbname":"d"}"#);
        assert_eq!(
            resolve_target(&s, |_| None).unwrap(),
            ("h".into(), 3307, "d".into())
        );
        let env = |k: &str| (k == "KL_DB_HOST").then(|| "proxy".to_string());
        assert_eq!(resolve_target(&s, env).unwrap().0, "proxy");
    }
}
