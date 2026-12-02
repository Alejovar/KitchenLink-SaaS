//! Router HTTP para las Lambdas de dominio.
//!
//! - Independiente de Lambda en su núcleo ([`HttpRequest`] → [`HttpResponse`]) para poder
//!   probar los handlers sin AWS; [`run`] adapta `lambda_http`.
//! - Cada ruta tiene un patrón `/v1/...` y alias legados del PHP (`/src/api/...php`) para el
//!   strangler (CONVENTIONS §5).
//! - Sobre de respuesta `{success, message, ...}` compatible con el frontend existente.

use kl_authz::Principal;
use kl_core::{AppError, Result};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub mod lambda;
pub use lambda::{from_apigw_v2_json, run, to_apigw_v2_json};

/// Petición neutral (sin tipos de Lambda).
#[derive(Debug, Clone, Default)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    /// Llaves en minúsculas.
    pub headers: HashMap<String, String>,
    pub body: Option<Vec<u8>>,
    /// Contexto del Lambda authorizer (`requestContext.authorizer.lambda`).
    pub authorizer: HashMap<String, Value>,
    pub request_id: String,
    pub source_ip: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl HttpResponse {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

/// Petición ya enrutada que recibe el handler.
#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub params: HashMap<String, String>,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Value,
    pub raw_body: Option<Vec<u8>>,
    pub request_id: String,
    pub source_ip: Option<String>,
    pub via_legacy_alias: bool,
    principal: Option<Principal>,
}

impl Req {
    /// Principal autenticado (401 si no hay sesión).
    pub fn principal(&self) -> Result<&Principal> {
        self.principal
            .as_ref()
            .ok_or_else(|| AppError::unauthorized("Sesion expirada o no valida."))
    }

    pub fn principal_opt(&self) -> Option<&Principal> {
        self.principal.as_ref()
    }

    /// Cuerpo deserializado a un tipo.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.body.clone())
            .map_err(|e| AppError::bad_request("Datos inválidos.").with_internal(e.to_string()))
    }

    pub fn field(&self, name: &str) -> Option<&Value> {
        self.body.get(name).filter(|v| !v.is_null())
    }

    pub fn param(&self, name: &str) -> Result<&str> {
        self.params
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| AppError::bad_request(format!("Falta parámetro {name}.")))
    }

    /// Entero desde parámetro de ruta, query o cuerpo (en ese orden). Acepta números o strings
    /// numéricos como `intval()` en PHP, pero rechaza basura en lugar de convertirla a 0.
    pub fn int(&self, name: &str) -> Option<i64> {
        if let Some(p) = self.params.get(name).or_else(|| self.query.get(name)) {
            return p.trim().parse().ok();
        }
        match self.body.get(name)? {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Value::String(s) => s.trim().parse().ok(),
            Value::Bool(b) => Some(*b as i64),
            _ => None,
        }
    }

    pub fn require_int(&self, name: &str, msg: &str) -> Result<i64> {
        self.int(name)
            .ok_or_else(|| AppError::bad_request(msg.to_string()))
    }

    pub fn str(&self, name: &str) -> Option<String> {
        if let Some(p) = self.params.get(name).or_else(|| self.query.get(name)) {
            return Some(p.clone());
        }
        match self.body.get(name)? {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    pub fn idempotency_key(&self) -> Option<&str> {
        self.headers.get("idempotency-key").map(String::as_str)
    }

    pub fn require_idempotency_key(&self) -> Result<&str> {
        self.idempotency_key()
            .ok_or_else(|| AppError::bad_request("Falta el header Idempotency-Key."))
    }

    /// Construye una petición para pruebas unitarias de handlers.
    pub fn for_test(principal: Option<Principal>, body: Value) -> Self {
        Req {
            method: "POST".into(),
            path: "/test".into(),
            params: HashMap::new(),
            query: HashMap::new(),
            headers: HashMap::new(),
            body,
            raw_body: None,
            request_id: "test".into(),
            source_ip: None,
            via_legacy_alias: false,
            principal,
        }
    }

    pub fn with_header(mut self, k: &str, v: &str) -> Self {
        self.headers.insert(k.to_ascii_lowercase(), v.to_string());
        self
    }

    pub fn with_param(mut self, k: &str, v: &str) -> Self {
        self.params.insert(k.into(), v.into());
        self
    }
}

/// Respuesta del handler.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
    pub headers: Vec<(String, String)>,
}

impl Reply {
    /// `{"success": true, ...campos}`.
    pub fn ok(fields: Value) -> Self {
        let mut obj = match fields {
            Value::Object(m) => m,
            Value::Null => Map::new(),
            other => {
                let mut m = Map::new();
                m.insert("data".into(), other);
                m
            }
        };
        obj.entry("success").or_insert(Value::Bool(true));
        Reply {
            status: 200,
            body: Value::Object(obj),
            headers: vec![],
        }
    }

    pub fn message(msg: impl Into<String>) -> Self {
        Reply::ok(json!({"message": msg.into()}))
    }

    /// Cuerpo tal cual (para respuestas legadas que no usan el sobre).
    pub fn raw(status: u16, body: Value) -> Self {
        Reply {
            status,
            body,
            headers: vec![],
        }
    }

    pub fn status(mut self, s: u16) -> Self {
        self.status = s;
        self
    }

    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
}

pub fn error_body(e: &AppError) -> Value {
    json!({"success": false, "message": e.message, "code": e.code})
}

type BoxFut = Pin<Box<dyn Future<Output = Result<Reply>> + Send>>;
type Handler<S> = Arc<dyn Fn(Arc<S>, Req) -> BoxFut + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Requiere Principal (authorizer).
    Authenticated,
    /// Sin autenticación (login, webhooks con firma propia, health).
    Public,
}

struct Route<S> {
    method: &'static str,
    pattern: Vec<Seg>,
    aliases: Vec<&'static str>,
    access: Access,
    legacy_errors_200: bool,
    handler: Handler<S>,
}

#[derive(Debug, Clone, PartialEq)]
enum Seg {
    Lit(String),
    Param(String),
}

fn parse_pattern(p: &str) -> Vec<Seg> {
    p.trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.starts_with('{') && s.ends_with('}') {
                Seg::Param(s[1..s.len() - 1].to_string())
            } else {
                Seg::Lit(s.to_string())
            }
        })
        .collect()
}

fn match_pattern(pattern: &[Seg], path: &str) -> Option<HashMap<String, String>> {
    let parts: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() != pattern.len() {
        return None;
    }
    let mut params = HashMap::new();
    for (seg, part) in pattern.iter().zip(parts) {
        match seg {
            Seg::Lit(l) if l == part => {}
            Seg::Lit(_) => return None,
            Seg::Param(name) => {
                params.insert(name.clone(), part.to_string());
            }
        }
    }
    Some(params)
}

/// Opciones de una ruta.
pub struct RouteOpts {
    pub aliases: Vec<&'static str>,
    pub access: Access,
    /// Por el alias legado, los errores se devuelven con HTTP 200 (como hacía ese PHP).
    pub legacy_errors_200: bool,
}

impl Default for RouteOpts {
    fn default() -> Self {
        Self {
            aliases: vec![],
            access: Access::Authenticated,
            legacy_errors_200: false,
        }
    }
}

impl RouteOpts {
    pub fn alias(mut self, a: &'static str) -> Self {
        self.aliases.push(a);
        self
    }
    pub fn public(mut self) -> Self {
        self.access = Access::Public;
        self
    }
    pub fn legacy_errors_200(mut self) -> Self {
        self.legacy_errors_200 = true;
        self
    }
}

pub fn opts() -> RouteOpts {
    RouteOpts::default()
}

/// Router de un servicio con estado compartido `S`.
pub struct Router<S> {
    service: &'static str,
    state: Arc<S>,
    routes: Vec<Route<S>>,
}

impl<S: Send + Sync + 'static> Router<S> {
    pub fn new(service: &'static str, state: S) -> Self {
        Self {
            service,
            state: Arc::new(state),
            routes: vec![],
        }
    }

    pub fn route<F, Fut>(mut self, method: &'static str, pattern: &str, o: RouteOpts, f: F) -> Self
    where
        F: Fn(Arc<S>, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Reply>> + Send + 'static,
    {
        self.routes.push(Route {
            method,
            pattern: parse_pattern(pattern),
            aliases: o.aliases,
            access: o.access,
            legacy_errors_200: o.legacy_errors_200,
            handler: Arc::new(move |s, r| Box::pin(f(s, r))),
        });
        self
    }

    pub fn get<F, Fut>(self, pattern: &str, o: RouteOpts, f: F) -> Self
    where
        F: Fn(Arc<S>, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Reply>> + Send + 'static,
    {
        self.route("GET", pattern, o, f)
    }

    pub fn post<F, Fut>(self, pattern: &str, o: RouteOpts, f: F) -> Self
    where
        F: Fn(Arc<S>, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Reply>> + Send + 'static,
    {
        self.route("POST", pattern, o, f)
    }

    pub fn put<F, Fut>(self, pattern: &str, o: RouteOpts, f: F) -> Self
    where
        F: Fn(Arc<S>, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Reply>> + Send + 'static,
    {
        self.route("PUT", pattern, o, f)
    }

    pub fn delete<F, Fut>(self, pattern: &str, o: RouteOpts, f: F) -> Self
    where
        F: Fn(Arc<S>, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Reply>> + Send + 'static,
    {
        self.route("DELETE", pattern, o, f)
    }

    pub fn state(&self) -> &Arc<S> {
        &self.state
    }

    /// Rutas públicas (sin authorizer) como (método, patrón).
    pub fn public_routes(&self) -> Vec<(String, String)> {
        self.describe_full()
            .into_iter()
            .filter(|r| r.3)
            .map(|r| (r.0, r.1))
            .collect()
    }

    /// (método, patrón, alias, pública)
    pub fn describe_full(&self) -> Vec<(String, String, Vec<String>, bool)> {
        self.describe()
            .into_iter()
            .zip(self.routes.iter())
            .map(|((m, p, a), r)| (m, p, a, r.access == Access::Public))
            .collect()
    }

    /// Lista de rutas: (método, patrón, alias). Se usa para generar rutas de API Gateway.
    pub fn describe(&self) -> Vec<(String, String, Vec<String>)> {
        self.routes
            .iter()
            .map(|r| {
                let p = r
                    .pattern
                    .iter()
                    .map(|s| match s {
                        Seg::Lit(l) => l.clone(),
                        Seg::Param(n) => format!("{{{n}}}"),
                    })
                    .collect::<Vec<_>>()
                    .join("/");
                (
                    r.method.to_string(),
                    format!("/{p}"),
                    r.aliases.iter().map(|a| a.to_string()).collect(),
                )
            })
            .collect()
    }

    pub async fn handle(&self, req: HttpRequest) -> HttpResponse {
        let started = std::time::Instant::now();
        let method = req.method.to_ascii_uppercase();
        let path = req.path.split('?').next().unwrap_or("").to_string();

        // Gana la ruta más específica (menos parámetros), sin depender del orden de registro:
        // `/v1/orders/move-data` no debe caer en `/v1/orders/{order_id}`.
        let mut found: Option<(&Route<S>, HashMap<String, String>, bool)> = None;
        let mut method_mismatch = false;
        for r in &self.routes {
            let by_alias = r.aliases.iter().any(|a| *a == path);
            let params = if by_alias {
                Some(HashMap::new())
            } else {
                match_pattern(&r.pattern, &path)
            };
            if let Some(params) = params {
                // Los alias legados aceptan GET y POST como el PHP (que no validaba método).
                if r.method == method || (by_alias && (method == "GET" || method == "POST")) {
                    let better = match &found {
                        None => true,
                        Some((_, fp, fa)) => !fa && (by_alias || params.len() < fp.len()),
                    };
                    if better {
                        found = Some((r, params, by_alias));
                    }
                } else {
                    method_mismatch = true;
                }
            }
        }
        let Some((route, params, by_alias)) = found else {
            let e = if method_mismatch {
                AppError::new(
                    kl_core::ErrorKind::BadRequest,
                    "METHOD_NOT_ALLOWED",
                    "Método no permitido.",
                )
            } else {
                AppError::not_found("Ruta no encontrada.")
            };
            return to_response(Err(e), false);
        };

        let principal = if req.authorizer.is_empty() {
            dev_principal(&req.headers)
        } else {
            match Principal::from_authorizer_context(&req.authorizer) {
                Ok(p) => Some(p),
                Err(e) => return to_response(Err(e), false),
            }
        };
        if route.access == Access::Authenticated && principal.is_none() {
            return to_response(
                Err(AppError::unauthorized("Sesion expirada o no valida.")),
                false,
            );
        }

        let body = match parse_body(&req) {
            Ok(b) => b,
            Err(e) => return to_response(Err(e), by_alias && route.legacy_errors_200),
        };
        let tenant = principal.as_ref().map(|p| p.tenant_id.to_string());
        let span = tracing::info_span!(
            "request",
            service = self.service,
            request_id = %req.request_id,
            tenant_id = tenant.as_deref().unwrap_or("-"),
            user_id = principal.as_ref().map(|p| p.user_id.0).unwrap_or(0),
            method = %method,
            path = %path,
        );

        let r = Req {
            method,
            path: path.clone(),
            params,
            query: req.query.clone(),
            headers: req.headers.clone(),
            body,
            raw_body: req.body.clone(),
            request_id: req.request_id.clone(),
            source_ip: req.source_ip.clone(),
            via_legacy_alias: by_alias,
            principal,
        };
        let result = {
            use tracing::Instrument;
            (route.handler)(self.state.clone(), r)
                .instrument(span.clone())
                .await
        };
        let _g = span.enter();
        let ms = started.elapsed().as_millis() as f64;
        match &result {
            Ok(rep) => tracing::info!(status = rep.status, ms, "ok"),
            Err(e) if e.http_status() >= 500 => tracing::error!(error = %e, ms, "error"),
            Err(e) => tracing::warn!(error = %e, ms, "rechazado"),
        }
        kl_obs::metric(
            self.service,
            tenant.as_deref(),
            "Latency",
            ms,
            kl_obs::Unit::Milliseconds,
        );
        if let Err(e) = &result
            && e.http_status() >= 500
        {
            kl_obs::metric(
                self.service,
                tenant.as_deref(),
                "Errors5xx",
                1.0,
                kl_obs::Unit::Count,
            );
        }
        to_response(result, by_alias && route.legacy_errors_200)
    }
}

/// ¿Se permite el principal inseguro de desarrollo? SOLO `KL_ENV=local` y `KL_DEV_INSECURE_AUTH=1`.
fn dev_auth_allowed(env: Option<&str>, flag: Option<&str>) -> bool {
    env == Some("local") && flag == Some("1")
}

/// Principal de desarrollo local (ver [`dev_auth_allowed`]).
fn dev_principal(headers: &HashMap<String, String>) -> Option<Principal> {
    let env = std::env::var("KL_ENV").ok();
    let flag = std::env::var("KL_DEV_INSECURE_AUTH").ok();
    if !dev_auth_allowed(env.as_deref(), flag.as_deref()) {
        return None;
    }
    let raw = headers.get("x-kl-dev-principal")?;
    let ctx: HashMap<String, Value> = serde_json::from_str(raw).ok()?;
    Principal::from_authorizer_context(&ctx).ok()
}

fn parse_body(req: &HttpRequest) -> Result<Value> {
    let ct = req
        .headers
        .get("content-type")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let mut obj = Map::new();
    // La query también se expone como campos (los GET legados leían $_GET).
    for (k, v) in &req.query {
        obj.insert(k.clone(), Value::String(v.clone()));
    }
    let Some(bytes) = req.body.as_ref().filter(|b| !b.is_empty()) else {
        return Ok(Value::Object(obj));
    };
    if ct.starts_with("application/x-www-form-urlencoded") {
        let s = String::from_utf8_lossy(bytes);
        for pair in s.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let (k, v) = (url_decode(k), Value::String(url_decode(v)));
            // `campo[]=a&campo[]=b` → arreglo en `campo` (como `$_POST` de PHP).
            if let Some(base) = k.strip_suffix("[]") {
                match obj
                    .entry(base.to_string())
                    .or_insert_with(|| Value::Array(vec![]))
                {
                    Value::Array(a) => a.push(v),
                    other => *other = Value::Array(vec![v]),
                }
            } else {
                obj.insert(k, v);
            }
        }
        return Ok(Value::Object(obj));
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| {
        AppError::bad_request("No se recibieron datos válidos (JSON).").with_internal(e.to_string())
    })?;
    match v {
        Value::Object(m) => {
            for (k, val) in m {
                obj.insert(k, val);
            }
            Ok(Value::Object(obj))
        }
        other => Ok(other),
    }
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() + 1 && i + 2 <= bytes.len() - 1 => {
                let h = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                match h {
                    Some(b) => {
                        out.push(b);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn to_response(r: Result<Reply>, errors_as_200: bool) -> HttpResponse {
    let mut headers = vec![
        (
            "content-type".to_string(),
            "application/json; charset=utf-8".to_string(),
        ),
        ("cache-control".to_string(), "no-store".to_string()),
    ];
    match r {
        Ok(rep) => {
            headers.extend(rep.headers);
            HttpResponse {
                status: rep.status,
                headers,
                body: rep.body.to_string(),
            }
        }
        Err(e) => {
            let status = if errors_as_200 { 200 } else { e.http_status() };
            HttpResponse {
                status,
                headers,
                body: error_body(&e).to_string(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kl_core::{BranchId, Plan, Role, TenantId, UserId};

    fn principal() -> Principal {
        Principal {
            tenant_id: TenantId::generate(),
            branch_id: BranchId(1),
            user_id: UserId(7),
            role: Role::Waiter,
            session_version: 1,
            plan: Plan::Pro,
            cell: "c1".into(),
            name: "Ana".into(),
        }
    }

    fn router() -> Router<()> {
        Router::new("test", ())
            .get(
                "/v1/orders/tables",
                opts().alias("/src/api/orders/get_tables.php"),
                |_, r| async move {
                    let p = r.principal()?;
                    Ok(Reply::ok(json!({"tables": [], "user": p.user_id.0})))
                },
            )
            .post(
                "/v1/orders/tables/{number}/lock",
                opts()
                    .alias("/src/api/orders/lock_table.php")
                    .legacy_errors_200(),
                |_, r| async move {
                    let n = r.int("number").or_else(|| r.int("table_number"));
                    match n {
                        Some(5) => Err(AppError::conflict("TABLE_LOCKED", "Mesa bloqueada")),
                        Some(n) => Ok(Reply::ok(json!({"n": n}))),
                        None => Err(AppError::bad_request("Mesa no especificada.")),
                    }
                },
            )
            .get("/v1/health", opts().public(), |_, _| async {
                Ok(Reply::message("ok"))
            })
    }

    fn req(method: &str, path: &str, body: Option<Value>, auth: bool) -> HttpRequest {
        HttpRequest {
            method: method.into(),
            path: path.into(),
            body: body.map(|b| b.to_string().into_bytes()),
            authorizer: if auth {
                principal().to_authorizer_context()
            } else {
                HashMap::new()
            },
            headers: [("content-type".to_string(), "application/json".to_string())].into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn routes_v1_and_alias() {
        let r = router();
        let a = r.handle(req("GET", "/v1/orders/tables", None, true)).await;
        assert_eq!(a.status, 200);
        assert_eq!(a.json()["success"], true);
        assert_eq!(a.json()["user"], 7);
        let b = r
            .handle(req("GET", "/src/api/orders/get_tables.php", None, true))
            .await;
        assert_eq!(a.body, b.body);
    }

    #[tokio::test]
    async fn path_params_and_body_fields() {
        let r = router();
        let a = r
            .handle(req("POST", "/v1/orders/tables/12/lock", None, true))
            .await;
        assert_eq!(a.json()["n"], 12);
        let b = r
            .handle(req(
                "POST",
                "/src/api/orders/lock_table.php",
                Some(json!({"table_number": "9"})),
                true,
            ))
            .await;
        assert_eq!(b.json()["n"], 9);
    }

    #[tokio::test]
    async fn legacy_errors_200_only_via_alias() {
        let r = router();
        let v1 = r
            .handle(req("POST", "/v1/orders/tables/5/lock", None, true))
            .await;
        assert_eq!(v1.status, 409);
        assert_eq!(v1.json()["code"], "TABLE_LOCKED");
        let legacy = r
            .handle(req(
                "POST",
                "/src/api/orders/lock_table.php",
                Some(json!({"table_number": 5})),
                true,
            ))
            .await;
        assert_eq!(legacy.status, 200);
        assert_eq!(legacy.json()["success"], false);
    }

    #[tokio::test]
    async fn auth_required_and_public() {
        let r = router();
        assert_eq!(
            r.handle(req("GET", "/v1/orders/tables", None, false))
                .await
                .status,
            401
        );
        assert_eq!(
            r.handle(req("GET", "/v1/health", None, false)).await.status,
            200
        );
    }

    #[tokio::test]
    async fn not_found_and_method() {
        let r = router();
        assert_eq!(
            r.handle(req("GET", "/v1/nope", None, true)).await.status,
            404
        );
        assert_eq!(
            r.handle(req("DELETE", "/v1/orders/tables", None, true))
                .await
                .status,
            400
        );
    }

    #[tokio::test]
    async fn bad_json() {
        let r = router();
        let mut q = req("POST", "/v1/orders/tables/1/lock", None, true);
        q.body = Some(b"{no json".to_vec());
        assert_eq!(r.handle(q).await.status, 400);
    }

    #[test]
    fn dev_auth_requires_local_env_and_flag() {
        assert!(dev_auth_allowed(Some("local"), Some("1")));
        for (env, flag) in [
            (None, None),
            (Some("local"), None),
            (None, Some("1")),
            (Some("prod"), Some("1")),
            (Some("dev"), Some("1")),
            (Some("local"), Some("0")),
            (Some("local"), Some("true")),
        ] {
            assert!(!dev_auth_allowed(env, flag), "{env:?} {flag:?}");
        }
    }

    #[tokio::test]
    async fn dev_principal_disabled_by_default() {
        // Depende del entorno del proceso: si quien corre las pruebas exportó las variables del
        // devserver, la regla ya está cubierta por `dev_auth_requires_local_env_and_flag`.
        if dev_auth_allowed(
            std::env::var("KL_ENV").ok().as_deref(),
            std::env::var("KL_DEV_INSECURE_AUTH").ok().as_deref(),
        ) {
            return;
        }
        let r = router();
        let mut q = req("GET", "/v1/orders/tables", None, false);
        q.headers.insert(
            "x-kl-dev-principal".into(),
            serde_json::to_string(&principal().to_authorizer_context()).unwrap(),
        );
        assert_eq!(r.handle(q).await.status, 401);
    }

    #[tokio::test]
    async fn literal_route_beats_param_route_regardless_of_order() {
        let r: Router<()> = Router::new("t", ())
            .get("/v1/orders/{order_id}", opts(), |_, _| async {
                Ok(Reply::message("param"))
            })
            .get("/v1/orders/move-data", opts(), |_, _| async {
                Ok(Reply::message("literal"))
            });
        let a = r
            .handle(req("GET", "/v1/orders/move-data", None, true))
            .await;
        assert_eq!(a.json()["message"], "literal");
        let b = r.handle(req("GET", "/v1/orders/42", None, true)).await;
        assert_eq!(b.json()["message"], "param");
    }

    #[test]
    fn form_arrays_like_php() {
        let req = HttpRequest {
            headers: [(
                "content-type".to_string(),
                "application/x-www-form-urlencoded".to_string(),
            )]
            .into(),
            body: Some(
                b"table_ids%5B%5D=1&table_ids%5B%5D=3&customer_name=Ana+Mar%C3%ADa".to_vec(),
            ),
            ..Default::default()
        };
        let v = parse_body(&req).unwrap();
        assert_eq!(v["table_ids"], json!(["1", "3"]));
        assert_eq!(v["customer_name"], "Ana María");
    }

    #[test]
    fn form_decoding() {
        assert_eq!(url_decode("Mesa+10%21"), "Mesa 10!");
        assert_eq!(url_decode("100%"), "100%");
        assert_eq!(url_decode("%C3%B1"), "ñ");
        assert_eq!(url_decode("a%2"), "a%2");
    }
}
