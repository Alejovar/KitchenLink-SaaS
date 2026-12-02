//! Consultas con tenant obligatorio.
//!
//! Reglas (ADR-0005):
//! 1. El SQL es un `&'static str` (literal en el código): no se puede construir SQL con datos
//!    del usuario. Los valores siempre van como parámetros.
//! 2. El tenant y la sucursal se escriben como `:tenant` y `:branch` y se enlazan
//!    automáticamente desde [`TenantCtx`]; el código nunca enlaza el tenant a mano.
//! 3. [`check_tenant_sql`] rechaza (en tiempo de ejecución y en pruebas) cualquier SQL en el
//!    que alguna tabla referenciada no tenga su predicado `alias.tenant_id = :tenant`, o un
//!    INSERT sin columna `tenant_id`.
//! 4. Las tablas globales (sin tenant) se listan en [`GLOBAL_TABLES`] y solo se consultan con
//!    [`crate::platform::PlatformQuery`].

use crate::json::row_to_json;
use kl_authz::Principal;
use kl_core::{AppError, BranchId, Result, TenantId};
use rust_decimal::Decimal;
use sqlx::mysql::{MySqlArguments, MySqlRow};
use sqlx::query::Query;
use sqlx::{AssertSqlSafe, Executor, MySql};

/// Catálogos compartidos de solo lectura (sin datos de ningún restaurante): se pueden unir
/// (JOIN) en consultas con tenant sin predicado propio.
pub const SHARED_CATALOGS: &[&str] = &["roles"];

/// Tablas de plataforma sin `tenant_id`: prohibidas en consultas de tenant.
pub const GLOBAL_TABLES: &[&str] = &[
    "tenants",
    "platform_audit_log",
    "billing_events",
    "kl_migration_settings",
    "kl_legacy_migrations",
    "schema_migrations",
];

/// Contexto de tenant para acceso a datos. Solo se construye desde un `Principal` verificado
/// o, en procesos internos (alta de tenant, workers), con [`TenantCtx::system`] indicando el motivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TenantCtx {
    tenant_id: TenantId,
    branch_id: BranchId,
}

impl TenantCtx {
    pub fn from_principal(p: &Principal) -> Self {
        Self {
            tenant_id: p.tenant_id,
            branch_id: p.branch_id,
        }
    }

    /// Contexto para procesos de sistema (Step Functions, workers SQS) que reciben el tenant en
    /// un mensaje interno ya autenticado por IAM. Se registra el motivo en el log.
    pub fn system(tenant_id: TenantId, branch_id: BranchId, reason: &'static str) -> Self {
        tracing::info!(%tenant_id, branch = branch_id.0, reason, "TenantCtx de sistema");
        Self {
            tenant_id,
            branch_id,
        }
    }

    pub fn tenant_id(&self) -> TenantId {
        self.tenant_id
    }
    pub fn branch_id(&self) -> BranchId {
        self.branch_id
    }
}

/// Valor enlazable.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    I64(Option<i64>),
    I32(Option<i32>),
    Str(Option<String>),
    Dec(Option<Decimal>),
    Bool(Option<bool>),
    DateTime(Option<chrono::NaiveDateTime>),
    Date(Option<chrono::NaiveDate>),
    Time(Option<chrono::NaiveTime>),
    Json(Option<serde_json::Value>),
}

macro_rules! impl_arg {
    ($t:ty, $v:ident) => {
        impl From<$t> for Arg {
            fn from(x: $t) -> Self {
                Arg::$v(Some(x.into()))
            }
        }
        impl From<Option<$t>> for Arg {
            fn from(x: Option<$t>) -> Self {
                Arg::$v(x.map(Into::into))
            }
        }
    };
}
impl_arg!(i64, I64);
impl_arg!(i32, I32);
impl_arg!(String, Str);
impl_arg!(&str, Str);
impl_arg!(Decimal, Dec);
impl_arg!(bool, Bool);
impl_arg!(chrono::NaiveDateTime, DateTime);
impl_arg!(chrono::NaiveDate, Date);
impl_arg!(chrono::NaiveTime, Time);
impl_arg!(serde_json::Value, Json);
impl From<&String> for Arg {
    fn from(x: &String) -> Self {
        Arg::Str(Some(x.clone()))
    }
}
impl From<u32> for Arg {
    fn from(x: u32) -> Self {
        Arg::I64(Some(x as i64))
    }
}

/// Parte del SQL después de procesar los marcadores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    User,
    Tenant,
    Branch,
}

/// Reescribe `:tenant`/`:branch` a `?` y devuelve el orden de los marcadores.
fn compile(sql: &str) -> (String, Vec<Slot>) {
    let mut out = String::with_capacity(sql.len());
    let mut slots = Vec::new();
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut in_str: Option<u8> = None;
    while i < bytes.len() {
        let c = bytes[i];
        if let Some(q) = in_str {
            out.push(c as char);
            if c == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' | b'"' => {
                in_str = Some(c);
                out.push(c as char);
                i += 1;
            }
            b'?' => {
                slots.push(Slot::User);
                out.push('?');
                i += 1;
            }
            b':' if sql[i..].starts_with(":tenant") && !is_ident(bytes.get(i + 7)) => {
                slots.push(Slot::Tenant);
                out.push('?');
                i += 7;
            }
            b':' if sql[i..].starts_with(":branch") && !is_ident(bytes.get(i + 7)) => {
                slots.push(Slot::Branch);
                out.push('?');
                i += 7;
            }
            _ => {
                // Copia el carácter UTF-8 completo.
                let ch = sql[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    (out, slots)
}

fn is_ident(b: Option<&u8>) -> bool {
    matches!(b, Some(c) if c.is_ascii_alphanumeric() || *c == b'_')
}

/// Referencia a tabla encontrada en el SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TableRef {
    table: String,
    alias: Option<String>,
}

const KEYWORDS_AFTER_TABLE: &[&str] = &[
    "where", "join", "left", "right", "inner", "outer", "cross", "on", "set", "group", "order",
    "limit", "having", "values", "for", "using", "union", "(", ")", ",", "select", "value",
];

fn tokenize(sql: &str) -> Vec<String> {
    let mut toks = Vec::new();
    let mut cur = String::new();
    let mut in_str: Option<char> = None;
    for ch in sql.chars() {
        if let Some(q) = in_str {
            if ch == q {
                in_str = None;
            }
            continue; // ignorar literales
        }
        match ch {
            '\'' | '"' => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
                in_str = Some(ch);
            }
            '(' | ')' | ',' | '=' | ';' => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
                toks.push(ch.to_string());
            }
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c.to_ascii_lowercase()),
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    toks.into_iter()
        .map(|t| t.trim_matches('`').to_string())
        .collect()
}

fn table_refs(tokens: &[String]) -> Vec<TableRef> {
    let mut refs = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i].as_str();
        // `ON DUPLICATE KEY UPDATE col = ...` no introduce una tabla.
        let after_key = i > 0 && tokens[i - 1] == "key";
        let is_intro =
            matches!(t, "from" | "join" | "update" | "into") && !(t == "update" && after_key);
        if is_intro
            && let Some(name) = tokens.get(i + 1)
            && name != "("
            && name != "select"
        {
            let table = name.rsplit('.').next().unwrap_or(name).to_string();
            let mut alias = None;
            let mut j = i + 2;
            if tokens.get(j).map(String::as_str) == Some("as") {
                j += 1;
            }
            if let Some(a) = tokens.get(j)
                && !KEYWORDS_AFTER_TABLE.contains(&a.as_str())
                && a != "="
                && a != ";"
            {
                alias = Some(a.clone());
            }
            refs.push(TableRef { table, alias });
        }
        i += 1;
    }
    refs
}

/// Reemplaza el contenido de literales de texto por vacío (`'...'` → `''`).
fn strip_literals(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut in_str: Option<char> = None;
    for ch in sql.chars() {
        match in_str {
            Some(q) => {
                if ch == q {
                    in_str = None;
                    out.push(ch);
                }
            }
            None => {
                if ch == '\'' || ch == '"' {
                    in_str = Some(ch);
                }
                out.push(ch);
            }
        }
    }
    out
}

/// Verifica que el SQL respeta el aislamiento por tenant.
pub fn check_tenant_sql(sql: &str) -> Result<()> {
    let lower = strip_literals(sql).to_ascii_lowercase();
    let compact: String = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    let compact = compact
        .replace(" = ", "=")
        .replace("= ", "=")
        .replace(" =", "=")
        .replace('`', "");
    let tokens = tokenize(sql);
    let refs = table_refs(&tokens);
    if refs.is_empty() {
        return Err(AppError::internal(format!(
            "SQL sin tablas reconocibles: {sql}"
        )));
    }
    if refs
        .iter()
        .all(|r| SHARED_CATALOGS.contains(&r.table.as_str()))
    {
        return Err(AppError::internal(
            "un catálogo compartido solo se consulta con PlatformQuery o unido a una tabla de tenant",
        ));
    }
    let is_insert = tokens.first().map(String::as_str) == Some("insert");
    for (idx, r) in refs.iter().enumerate() {
        if SHARED_CATALOGS.contains(&r.table.as_str())
            && !(is_insert && idx == 0)
            && !matches!(
                tokens.first().map(String::as_str),
                Some("update" | "delete")
            )
        {
            continue;
        }
        if GLOBAL_TABLES.contains(&r.table.as_str()) {
            return Err(AppError::internal(format!(
                "la tabla global `{}` solo se consulta con PlatformQuery",
                r.table
            )));
        }
        if is_insert && idx == 0 {
            // INSERT INTO t (cols...) VALUES (...): exige columna tenant_id y marcador :tenant.
            let cols_ok = tokens.iter().any(|t| t == "tenant_id");
            if !cols_ok || !lower.contains(":tenant") {
                return Err(AppError::internal(format!(
                    "INSERT en `{}` sin tenant_id/:tenant",
                    r.table
                )));
            }
            continue;
        }
        let qualified = match &r.alias {
            Some(a) => format!("{a}.tenant_id=:tenant"),
            None => format!("{}.tenant_id=:tenant", r.table),
        };
        let ok = compact.contains(&qualified)
            || (refs.len() == 1 || (is_insert && refs.len() == 2))
                && compact.contains("tenant_id=:tenant");
        if !ok {
            return Err(AppError::internal(format!(
                "la tabla `{}` no tiene predicado `{}`: {sql}",
                r.table, qualified
            )));
        }
    }
    Ok(())
}

/// Consulta con tenant obligatorio.
#[derive(Debug, Clone)]
pub struct ScopedQuery {
    ctx: TenantCtx,
    sql: String,
    slots: Vec<Slot>,
    args: Vec<Arg>,
}

impl ScopedQuery {
    /// Crea la consulta. Falla si el SQL no respeta el aislamiento por tenant.
    pub fn new(ctx: &TenantCtx, sql: &'static str) -> Result<Self> {
        check_tenant_sql(sql)?;
        let (compiled, slots) = compile(sql);
        Ok(Self {
            ctx: *ctx,
            sql: compiled,
            slots,
            args: Vec::new(),
        })
    }

    /// Variante para SQL con una lista `IN` de longitud variable: `{in}` se expande a `?,?,…`.
    pub fn new_with_in_list(ctx: &TenantCtx, sql: &'static str, n: usize) -> Result<Self> {
        if n == 0 {
            return Err(AppError::bad_request("Lista vacía."));
        }
        check_tenant_sql(sql)?;
        let placeholders = vec!["?"; n].join(",");
        let expanded = sql.replacen("{in}", &placeholders, 1);
        let (compiled, slots) = compile(&expanded);
        Ok(Self {
            ctx: *ctx,
            sql: compiled,
            slots,
            args: Vec::new(),
        })
    }

    pub fn bind(mut self, a: impl Into<Arg>) -> Self {
        self.args.push(a.into());
        self
    }

    pub fn sql(&self) -> &str {
        &self.sql
    }

    fn build(&self) -> Result<Query<'static, MySql, MySqlArguments>> {
        let user_slots = self.slots.iter().filter(|s| **s == Slot::User).count();
        if user_slots != self.args.len() {
            return Err(AppError::internal(format!(
                "parámetros: esperados {user_slots}, recibidos {} en `{}`",
                self.args.len(),
                self.sql
            )));
        }
        let mut q = sqlx::query::<MySql>(AssertSqlSafe(self.sql.clone()));
        let mut user = self.args.iter();
        for s in &self.slots {
            q = match s {
                Slot::Tenant => q.bind(self.ctx.tenant_id.as_db()),
                Slot::Branch => q.bind(self.ctx.branch_id.0),
                Slot::User => match user.next().cloned().expect("contado arriba") {
                    Arg::I64(v) => q.bind(v),
                    Arg::I32(v) => q.bind(v),
                    Arg::Str(v) => q.bind(v),
                    Arg::Dec(v) => q.bind(v),
                    Arg::Bool(v) => q.bind(v),
                    Arg::DateTime(v) => q.bind(v),
                    Arg::Date(v) => q.bind(v),
                    Arg::Time(v) => q.bind(v),
                    Arg::Json(v) => q.bind(v.map(sqlx::types::Json)),
                },
            };
        }
        Ok(q)
    }

    pub async fn fetch_all<'e, E: Executor<'e, Database = MySql>>(
        &self,
        ex: E,
    ) -> Result<Vec<MySqlRow>> {
        self.build()?.fetch_all(ex).await.map_err(db_err)
    }

    pub async fn fetch_optional<'e, E: Executor<'e, Database = MySql>>(
        &self,
        ex: E,
    ) -> Result<Option<MySqlRow>> {
        self.build()?.fetch_optional(ex).await.map_err(db_err)
    }

    /// Filas como objetos JSON (formato compatible con `fetch_assoc` de PHP).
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
        Ok(self.fetch_optional(ex).await?.as_ref().map(row_to_json))
    }

    /// Ejecuta y devuelve (filas afectadas, último id insertado).
    pub async fn execute<'e, E: Executor<'e, Database = MySql>>(
        &self,
        ex: E,
    ) -> Result<(u64, u64)> {
        let r = self.build()?.execute(ex).await.map_err(db_err)?;
        Ok((r.rows_affected(), r.last_insert_id()))
    }
}

/// Atajo: `scoped(&ctx, "SELECT ...")?.bind(x)`.
pub fn scoped(ctx: &TenantCtx, sql: &'static str) -> Result<ScopedQuery> {
    ScopedQuery::new(ctx, sql)
}

pub(crate) fn db_err(e: sqlx::Error) -> AppError {
    if let sqlx::Error::Database(d) = &e {
        // 1062 = duplicate entry
        if d.code().as_deref() == Some("23000") && d.message().contains("Duplicate") {
            return AppError::conflict("DUPLICATE", "El registro ya existe.")
                .with_internal(d.message().to_string());
        }
        // 1213 deadlock / 1205 lock wait timeout: el cliente puede reintentar.
        if d.message().contains("Deadlock") || d.message().contains("Lock wait timeout") {
            return AppError::conflict("RETRY", "Operación concurrente, intenta de nuevo.")
                .with_internal(d.message().to_string());
        }
    }
    AppError::internal(format!("db: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> TenantCtx {
        TenantCtx {
            tenant_id: "6f1c2b9e-1111-4222-8333-944455556666".parse().unwrap(),
            branch_id: BranchId(3),
        }
    }

    #[test]
    fn accepts_single_table_with_tenant() {
        assert!(
            check_tenant_sql("SELECT * FROM products WHERE tenant_id = :tenant AND product_id = ?")
                .is_ok()
        );
    }

    #[test]
    fn rejects_missing_tenant() {
        assert!(check_tenant_sql("SELECT * FROM products WHERE product_id = ?").is_err());
    }

    #[test]
    fn rejects_join_without_tenant_on_each_table() {
        let bad = "SELECT * FROM order_details od JOIN products p ON p.product_id = od.product_id \
                   WHERE od.tenant_id = :tenant";
        assert!(check_tenant_sql(bad).is_err());
        let good = "SELECT * FROM order_details od JOIN products p ON p.product_id = od.product_id \
                    AND p.tenant_id = :tenant WHERE od.tenant_id = :tenant";
        assert!(check_tenant_sql(good).is_ok());
    }

    #[test]
    fn left_join_and_aliases_with_as() {
        let sql = "SELECT rt.table_id FROM restaurant_tables AS rt LEFT JOIN users u ON rt.assigned_server_id = u.id \
                   AND u.tenant_id = :tenant WHERE rt.tenant_id = :tenant AND rt.branch_id = :branch";
        assert!(check_tenant_sql(sql).is_ok());
    }

    #[test]
    fn subquery_needs_tenant_too() {
        let bad = "UPDATE orders o SET o.total = (SELECT SUM(x) FROM order_details od WHERE od.order_id = ?) \
                   WHERE o.tenant_id = :tenant AND o.order_id = ?";
        assert!(check_tenant_sql(bad).is_err());
        let good = "UPDATE orders o SET o.total = (SELECT SUM(x) FROM order_details od WHERE od.order_id = ? \
                    AND od.tenant_id = :tenant) WHERE o.tenant_id = :tenant AND o.order_id = ?";
        assert!(check_tenant_sql(good).is_ok());
    }

    #[test]
    fn insert_requires_tenant_column() {
        assert!(
            check_tenant_sql("INSERT INTO orders (table_id, server_id) VALUES (?, ?)").is_err()
        );
        assert!(
            check_tenant_sql(
                "INSERT INTO orders (tenant_id, branch_id, table_id) VALUES (:tenant, :branch, ?)"
            )
            .is_ok()
        );
    }

    #[test]
    fn insert_select_requires_tenant_in_select() {
        let bad = "INSERT INTO kitchen_production_history (tenant_id, x) SELECT :tenant, od.x FROM order_details od \
                   WHERE od.detail_id = ?";
        assert!(check_tenant_sql(bad).is_err());
        let good = "INSERT INTO kitchen_production_history (tenant_id, x) SELECT :tenant, od.x FROM order_details od \
                    WHERE od.detail_id = ? AND od.tenant_id = :tenant";
        assert!(check_tenant_sql(good).is_ok());
    }

    #[test]
    fn upsert_on_duplicate_key_is_not_a_table() {
        assert!(check_tenant_sql(
            "INSERT INTO audit_chain_heads (tenant_id, last_hash) VALUES (:tenant, ?) ON DUPLICATE KEY UPDATE tenant_id = tenant_id"
        )
        .is_ok());
    }

    #[test]
    fn delete_requires_tenant() {
        assert!(check_tenant_sql("DELETE FROM order_details WHERE order_id = ?").is_err());
        assert!(
            check_tenant_sql(
                "DELETE FROM order_details WHERE order_id = ? AND tenant_id = :tenant"
            )
            .is_ok()
        );
    }

    #[test]
    fn shared_catalog_can_be_joined_but_not_written() {
        assert!(check_tenant_sql("SELECT u.id, r.rol_name FROM users u LEFT JOIN roles r ON r.id = u.rol_id WHERE u.tenant_id = :tenant").is_ok());
        assert!(check_tenant_sql("UPDATE roles SET rol_name = ? WHERE id = ?").is_err());
        assert!(
            check_tenant_sql("SELECT * FROM roles").is_err(),
            "sin tabla de tenant no hay nada que filtrar"
        );
    }

    #[test]
    fn global_tables_rejected() {
        assert!(check_tenant_sql("SELECT * FROM tenants WHERE tenant_id = :tenant").is_err());
    }

    #[test]
    fn tenant_inside_string_literal_does_not_count() {
        assert!(
            check_tenant_sql("SELECT 'tenant_id = :tenant' FROM products WHERE product_id = ?")
                .is_err()
        );
    }

    #[test]
    fn compile_orders_slots() {
        let (sql, slots) = compile(
            "SELECT a FROM t WHERE tenant_id = :tenant AND b = ? AND branch_id = :branch AND c = ?",
        );
        assert_eq!(
            sql,
            "SELECT a FROM t WHERE tenant_id = ? AND b = ? AND branch_id = ? AND c = ?"
        );
        assert_eq!(
            slots,
            vec![Slot::Tenant, Slot::User, Slot::Branch, Slot::User]
        );
    }

    #[test]
    fn compile_ignores_markers_in_strings_and_identifiers() {
        let (sql, slots) = compile("SELECT ':tenant', ':branchx' FROM t WHERE x = :tenants_x");
        assert_eq!(
            sql,
            "SELECT ':tenant', ':branchx' FROM t WHERE x = :tenants_x"
        );
        assert!(slots.is_empty());
    }

    #[test]
    fn bind_count_checked() {
        let q = ScopedQuery::new(
            &ctx(),
            "SELECT * FROM products WHERE tenant_id = :tenant AND product_id = ?",
        )
        .unwrap();
        assert!(q.build().is_err());
        let q = q.bind(5i64);
        assert!(q.build().is_ok());
    }

    #[test]
    fn in_list_expansion() {
        let q = ScopedQuery::new_with_in_list(
            &ctx(),
            "SELECT * FROM products WHERE tenant_id = :tenant AND product_id IN ({in})",
            3,
        )
        .unwrap();
        assert_eq!(
            q.sql(),
            "SELECT * FROM products WHERE tenant_id = ? AND product_id IN (?,?,?)"
        );
    }
}
