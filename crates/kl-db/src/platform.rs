//! Acceso a tablas globales de plataforma (tenants, planes). Requiere un [`PlatformToken`],
//! que solo existe para superadmin o para procesos de sistema explícitos.

use crate::json::row_to_json;
use crate::scoped::{Arg, db_err};
use kl_authz::{Permission, Principal};
use kl_core::Result;
use sqlx::mysql::{MySqlArguments, MySqlRow};
use sqlx::query::Query;
use sqlx::{Executor, MySql};

/// Prueba de que el llamador puede leer/escribir datos de plataforma.
#[derive(Debug, Clone, Copy)]
pub struct PlatformToken {
    _private: (),
}

impl PlatformToken {
    pub fn from_principal(p: &Principal) -> Result<Self> {
        p.require(Permission::PlatformAdmin)?;
        Ok(Self { _private: () })
    }

    /// Para Lambdas internas invocadas por IAM (Step Functions, authorizer, webhooks).
    pub fn system(reason: &'static str) -> Self {
        tracing::debug!(reason, "PlatformToken de sistema");
        Self { _private: () }
    }
}

#[derive(Debug, Clone)]
pub struct PlatformQuery {
    sql: &'static str,
    args: Vec<Arg>,
}

impl PlatformQuery {
    pub fn new(_t: &PlatformToken, sql: &'static str) -> Self {
        Self {
            sql,
            args: Vec::new(),
        }
    }

    pub fn bind(mut self, a: impl Into<Arg>) -> Self {
        self.args.push(a.into());
        self
    }

    fn build(&self) -> Query<'static, MySql, MySqlArguments> {
        let mut q = sqlx::query::<MySql>(self.sql);
        for a in self.args.iter().cloned() {
            q = match a {
                Arg::I64(v) => q.bind(v),
                Arg::I32(v) => q.bind(v),
                Arg::Str(v) => q.bind(v),
                Arg::Dec(v) => q.bind(v),
                Arg::Bool(v) => q.bind(v),
                Arg::DateTime(v) => q.bind(v),
                Arg::Date(v) => q.bind(v),
                Arg::Time(v) => q.bind(v),
                Arg::Json(v) => q.bind(v.map(sqlx::types::Json)),
            };
        }
        q
    }

    pub async fn fetch_all<'e, E: Executor<'e, Database = MySql>>(
        &self,
        ex: E,
    ) -> Result<Vec<MySqlRow>> {
        self.build().fetch_all(ex).await.map_err(db_err)
    }

    pub async fn fetch_json<'e, E: Executor<'e, Database = MySql>>(
        &self,
        ex: E,
    ) -> Result<Vec<serde_json::Value>> {
        Ok(self.fetch_all(ex).await?.iter().map(row_to_json).collect())
    }

    pub async fn fetch_one_json<'e, E: Executor<'e, Database = MySql>>(
        &self,
        ex: E,
    ) -> Result<Option<serde_json::Value>> {
        Ok(self
            .build()
            .fetch_optional(ex)
            .await
            .map_err(db_err)?
            .as_ref()
            .map(row_to_json))
    }

    pub async fn execute<'e, E: Executor<'e, Database = MySql>>(
        &self,
        ex: E,
    ) -> Result<(u64, u64)> {
        let r = self.build().execute(ex).await.map_err(db_err)?;
        Ok((r.rows_affected(), r.last_insert_id()))
    }
}
