mod auth;
mod config;
mod db;
mod sync;

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{
        Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use config::Config;
use futures_util::StreamExt;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::broadcast;
use uuid::Uuid;

pub struct App {
    config: Config,
    client: reqwest::Client,
    db: Mutex<Connection>,
    connectivity: Mutex<sync::Connectivity>,
    events: broadcast::Sender<Value>,
    sync_bearer: Option<String>,
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
fn failure(status: StatusCode, code: &str, message: &str, legacy: bool) -> Response {
    let actual = if legacy && status.is_client_error() {
        StatusCode::OK
    } else {
        status
    };
    (
        actual,
        axum::Json(json!({"success":false,"message":message,"code":code})),
    )
        .into_response()
}
fn json_reply(value: Value) -> Response {
    axum::Json(value).into_response()
}
impl App {
    fn is_online(&self) -> bool {
        self.connectivity.lock().is_ok_and(|s| s.online)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::load()?;
    fs::create_dir_all(&config.data_dir)?;
    let db = db::open(&config.data_dir.join("agent.sqlite3"))?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .build()?;
    let (events, _) = broadcast::channel(256);
    let app = Arc::new(App {
        config: config.clone(),
        client,
        db: Mutex::new(db),
        connectivity: Mutex::new(sync::Connectivity::default()),
        events,
        sync_bearer: env::var("KL_AGENT_SYNC_BEARER_TOKEN").ok(),
    });
    let monitor_app = app.clone();
    tokio::spawn(async move {
        sync::monitor(monitor_app).await;
    });
    let router = Router::new()
        .route("/health", get(health))
        .route("/ws", get(ws))
        .route("/agent/conflicts", get(conflicts))
        .fallback(dispatch)
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(config.listen_addr).await?;
    axum::serve(listener, router).await?;
    Ok(())
}
async fn health(State(app): State<Arc<App>>) -> Response {
    let pending = app
        .db
        .lock()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM outbox WHERE status='pending'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .ok()
        })
        .unwrap_or(0);
    json_reply(json!({"success":true,"online":app.is_online(),"pending":pending}))
}
async fn conflicts(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    let claims = match app.verify(&headers, !app.is_online()) {
        Ok(c) => c,
        Err(_) => {
            return failure(
                StatusCode::UNAUTHORIZED,
                "UNAUTHORIZED",
                "Token inválido",
                false,
            );
        }
    };
    if claims.role != "manager" {
        return failure(StatusCode::FORBIDDEN, "FORBIDDEN", "Solo gerencia", false);
    }
    let Ok(c) = app.db.lock() else {
        return failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "DB_ERROR",
            "Base local ocupada",
            false,
        );
    };
    let Ok(mut stmt) = c.prepare("SELECT id,outbox_id,http_status,code,response_body,created_at FROM conflicts WHERE resolved_at IS NULL ORDER BY created_at,id") else { return failure(StatusCode::INTERNAL_SERVER_ERROR,"DB_ERROR","No se pudieron leer conflictos",false); };
    let Ok(rows) = stmt.query_map([], |r| Ok(json!({"id":r.get::<_,String>(0)?,"outbox_id":r.get::<_,String>(1)?,"http_status":r.get::<_,i64>(2)?,"code":r.get::<_,Option<String>>(3)?,"response_body":r.get::<_,String>(4)?,"created_at":r.get::<_,i64>(5)?}))) else { return failure(StatusCode::INTERNAL_SERVER_ERROR,"DB_ERROR","No se pudieron leer conflictos",false); };
    let Ok(items) = rows.collect::<rusqlite::Result<Vec<_>>>() else {
        return failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "DB_ERROR",
            "No se pudieron leer conflictos",
            false,
        );
    };
    json_reply(json!({"success":true,"conflicts":items}))
}
async fn ws(
    State(app): State<Arc<App>>,
    Query(query): Query<HashMap<String, String>>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(token) = query.get("token") else {
        return failure(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Falta token",
            false,
        );
    };
    let Ok(claims) = app.verify_token(token, !app.is_online()) else {
        return failure(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Token inválido",
            false,
        );
    };
    upgrade
        .on_upgrade(move |socket| socket_loop(app, claims, socket))
        .into_response()
}
async fn socket_loop(app: Arc<App>, claims: auth::Claims, mut socket: WebSocket) {
    let mut rx = app.events.subscribe();
    let mut subscriptions: Vec<String> = Vec::new();
    loop {
        tokio::select! {
            incoming = socket.next() => {
                let Some(Ok(Message::Text(text))) = incoming else { break; };
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    if v["action"] == "ping" { let _ = socket.send(Message::Text(json!({"type":"pong","ts":now()*1000}).to_string().into())).await; }
                    if v["action"] == "subscribe" {
                        subscriptions = v["stations"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| matches!(*s,"waiter"|"kitchen"|"bar"|"cashier"|"manager"|"hostess")).filter(|s| *s == claims.role || claims.role == "manager" || (*s == "waiter" && claims.role == "waiter")).map(|s| if s == "waiter" { format!("waiter:{}",claims.legacy_user_id.as_deref().unwrap_or(&claims.sub)) } else { s.into() }).collect();
                    }
                }
            }
            event = rx.recv() => {
                let Ok(mut v) = event else { continue; };
                if v["tenant_id"].as_str() != Some(claims.tenant_id.as_str()) || v["branch_id"].as_i64() != Some(app.config.branch_id) { continue; }
                if v["topic"].as_str().is_some_and(|s| subscriptions.iter().any(|x| x == s)) {
                    if let Some(map) = v.as_object_mut() { map.remove("tenant_id"); map.remove("branch_id"); }
                    if socket.send(Message::Text(v.to_string().into())).await.is_err() { break; }
                }
            }
        }
    }
}
async fn dispatch(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path();
    if method == Method::GET && !path.starts_with("/v1/") && !path.starts_with("/src/api/") {
        return static_file(&app.config.static_dir, path);
    }
    let legacy = path.starts_with("/src/api/");
    if !allowed(path, &method) {
        return failure(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "Ruta no disponible",
            legacy,
        );
    }
    if app.is_online() {
        match proxy(&app, &method, &uri, &headers, body.clone()).await {
            Ok(response) => return response,
            Err(_) => {
                return failure(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "CLOUD_UNREACHABLE",
                    "La nube no responde; esperando confirmación de desconexión",
                    legacy,
                );
            }
        }
    }
    let claims = match app.verify(&headers, true) {
        Ok(c) => c,
        Err(e) => return failure(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", &e, legacy),
    };
    if method == Method::GET {
        return offline_get(&app, path, uri.query(), &claims);
    }
    if path.contains("payment") && !app.config.allow_offline_payments {
        return failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "OFFLINE_PAYMENT_DISABLED",
            "Cobros sin conexión deshabilitados",
            legacy,
        );
    }
    let input: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return failure(
                StatusCode::BAD_REQUEST,
                "INVALID_JSON",
                "JSON inválido",
                legacy,
            );
        }
    };
    if !role_allowed(path, &claims.role) {
        return failure(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "Rol no autorizado",
            legacy,
        );
    }
    if path.contains("lock_table")
        || path.contains("unlock_table")
        || path.contains("renew_lock")
        || path.ends_with("/lock")
        || path.ends_with("/unlock")
    {
        return lease(&app, path, &input, &claims, legacy);
    }
    if (path.ends_with("/send") || path.ends_with("/send_order.php"))
        && (db::number(&input["table_number"]).unwrap_or(0) <= 0
            || input["times"].as_array().is_none_or(Vec::is_empty))
    {
        return failure(
            StatusCode::BAD_REQUEST,
            "INVALID_ORDER",
            "Datos incompletos",
            legacy,
        );
    }
    if (path.ends_with("update_item_status.php") || path.ends_with("/status"))
        && (!matches!(
            input["new_status"].as_str(),
            Some("EN_PREPARACION" | "LISTO")
        ) || input["detail_id"].is_null())
    {
        return failure(
            StatusCode::BAD_REQUEST,
            "INVALID_STATUS",
            "Estado o ítem inválido",
            legacy,
        );
    }
    let key = match headers.get("Idempotency-Key").and_then(|v| v.to_str().ok()) {
        Some(k) if Uuid::parse_str(k).is_ok() => k.to_owned(),
        None if legacy => Uuid::new_v4().to_string(),
        _ => {
            return failure(
                StatusCode::BAD_REQUEST,
                "IDEMPOTENCY_KEY_REQUIRED",
                "Falta Idempotency-Key UUID",
                legacy,
            );
        }
    };
    let id = Uuid::new_v4().to_string();
    let user = claims.legacy_user_id.as_deref().unwrap_or(&claims.sub);
    let result = {
        let mut c = match app.db.lock() {
            Ok(c) => c,
            Err(_) => {
                return failure(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "DB_ERROR",
                    "Base local ocupada",
                    legacy,
                );
            }
        };
        db::enqueue(
            &mut c,
            &id,
            &key,
            &claims.tenant_id,
            user,
            method.as_str(),
            path,
            &input,
            now(),
        )
    };
    match result {
        Ok(created) => {
            if created {
                let mut topics = Vec::new();
                let event = if path.ends_with("/send") || path.ends_with("send_order.php") {
                    if let Ok(c) = app.db.lock()
                        && let Ok(mut stmt) = c.prepare(
                            "SELECT DISTINCT preparation_area FROM items WHERE order_id=?1",
                        )
                        && let Ok(rows) =
                            stmt.query_map([format!("local:{id}")], |r| r.get::<_, String>(0))
                    {
                        for area in rows.flatten() {
                            topics.push(if area == "BARRA" {
                                "bar".to_owned()
                            } else {
                                "kitchen".to_owned()
                            });
                        }
                    }
                    topics.push(format!("waiter:{user}"));
                    "order.sent"
                } else {
                    topics.push(if path.contains("bar") {
                        "bar".to_owned()
                    } else {
                        "kitchen".to_owned()
                    });
                    topics.push("manager".to_owned());
                    "item.status_changed"
                };
                for topic in topics {
                    let message = json!({"type":"event","event":event,"topic":topic,"data":input.clone(),"event_id":id.clone(),"ts":now()*1000,"tenant_id":app.config.tenant_id.clone(),"branch_id":app.config.branch_id});
                    let _ = app.events.send(message);
                }
            }
            json_reply(
                json!({"success":true,"message":"Guardado localmente; pendiente de sincronizar.","offline":true,"idempotency_key":key}),
            )
        }
        Err(e) => failure(StatusCode::CONFLICT, "LOCAL_WRITE_FAILED", &e, legacy),
    }
}
fn allowed(path: &str, method: &Method) -> bool {
    match method.as_str() {
        "GET" => {
            path.starts_with("/v1/orders/menu/")
                || path == "/v1/orders/tables"
                || path == "/src/api/orders/get_tables.php"
                || path == "/src/api/orders/tpv/get_products_by_category.php"
                || path == "/src/api/manager/menu/get_categories.php"
                || path == "/src/api/manager/menu/get_products_by_category.php"
                || path == "/src/api/kitchen/get_kitchen_orders.php"
                || path == "/src/api/bar/get_bar_orders.php"
                || path.starts_with("/v1/kitchen/")
                || path.starts_with("/v1/bar/")
        }
        "POST" => {
            path == "/v1/orders/send"
                || path == "/src/api/orders/tpv/send_order.php"
                || path.ends_with("update_item_status.php")
                || path.ends_with("/status")
                || (path.contains("lock_table.php") || path.contains("renew_lock.php"))
                || path.ends_with("/lock")
                || path.ends_with("/unlock")
                || path.contains("process_payment")
        }
        _ => false,
    }
}
fn role_allowed(path: &str, role: &str) -> bool {
    if path.contains("send_order") || path.ends_with("/send") || path.contains("lock") {
        matches!(role, "waiter" | "manager")
    } else if path.contains("kitchen") {
        matches!(role, "kitchen" | "manager")
    } else if path.contains("bar") {
        matches!(role, "bar" | "manager")
    } else if path.contains("payment") {
        matches!(role, "cashier" | "manager")
    } else {
        true
    }
}
async fn proxy(
    app: &App,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Response, String> {
    let url = format!("{}{}", app.config.cloud_api_base.trim_end_matches('/'), uri);
    let mut req = app
        .client
        .request(
            reqwest::Method::from_bytes(method.as_str().as_bytes()).map_err(|e| e.to_string())?,
            url,
        )
        .body(body);
    for name in ["authorization", "idempotency-key", "content-type"] {
        if let Some(v) = headers.get(name) {
            req = req.header(name, v.as_bytes());
        }
    }
    let response = req.send().await.map_err(|e| e.to_string())?;
    let status = StatusCode::from_u16(response.status().as_u16()).map_err(|e| e.to_string())?;
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_owned();
    let bytes = response.bytes().await.map_err(|e| e.to_string())?;
    if method == Method::GET
        && status.is_success()
        && content_type.contains("application/json")
        && let (Ok(mut c), Ok(claims)) = (app.db.lock(), app.verify(headers, false))
    {
        let cache_key = format!("{}#{}", uri, claims.sub);
        let _ = c.execute("INSERT INTO cache(path,body,updated_at) VALUES(?1,?2,?3) ON CONFLICT(path) DO UPDATE SET body=excluded.body,updated_at=excluded.updated_at", params![cache_key,String::from_utf8_lossy(&bytes).to_string(),now()]);
        if (uri.path().contains("get_kitchen_orders") || uri.path().starts_with("/v1/kitchen/"))
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
        {
            let _ = db::mirror_station(&mut c, "COCINA", &value);
        }
        if (uri.path().contains("get_bar_orders") || uri.path().starts_with("/v1/bar/"))
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
        {
            let _ = db::mirror_station(&mut c, "BARRA", &value);
        }
    }
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(bytes))
        .map_err(|e| e.to_string())
}
fn offline_get(app: &App, path: &str, query: Option<&str>, claims: &auth::Claims) -> Response {
    if !role_allowed(path, &claims.role) {
        return failure(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "Rol no autorizado",
            path.starts_with("/src/api/"),
        );
    }
    let c = match app.db.lock() {
        Ok(c) => c,
        Err(_) => {
            return failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "DB_ERROR",
                "Base local ocupada",
                false,
            );
        }
    };
    if path.contains("get_kitchen_orders") || path.starts_with("/v1/kitchen/") {
        return db::station(&c, "COCINA")
            .map(json_reply)
            .unwrap_or_else(|_| {
                failure(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "DB_ERROR",
                    "Error local",
                    false,
                )
            });
    }
    if path.contains("get_bar_orders") || path.starts_with("/v1/bar/") {
        return db::station(&c, "BARRA")
            .map(json_reply)
            .unwrap_or_else(|_| {
                failure(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "DB_ERROR",
                    "Error local",
                    false,
                )
            });
    }
    let cache_key = if let Some(q) = query {
        format!("{path}?{q}#{}", claims.sub)
    } else {
        format!("{path}#{}", claims.sub)
    };
    match c
        .query_row("SELECT body FROM cache WHERE path=?1", [cache_key], |r| {
            r.get::<_, String>(0)
        })
        .optional()
    {
        Ok(Some(body)) => Response::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        _ => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "CACHE_MISS",
            "Dato no disponible sin conexión",
            false,
        ),
    }
}
fn lease(app: &App, path: &str, body: &Value, claims: &auth::Claims, legacy: bool) -> Response {
    let table = db::number(&body["table_number"])
        .or_else(|| path.split('/').find_map(|s| s.parse::<i64>().ok()))
        .unwrap_or(0);
    if table <= 0 {
        return failure(
            StatusCode::BAD_REQUEST,
            "INVALID_TABLE",
            "Mesa inválida",
            legacy,
        );
    }
    let user = claims.legacy_user_id.as_deref().unwrap_or(&claims.sub);
    let c = match app.db.lock() {
        Ok(c) => c,
        Err(_) => {
            return failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "DB_ERROR",
                "Base local ocupada",
                legacy,
            );
        }
    };
    if path.contains("unlock") {
        let n = c
            .execute(
                "DELETE FROM leases WHERE table_number=?1 AND user_id=?2",
                params![table, user],
            )
            .unwrap_or(0);
        return json_reply(json!({"success":n>0}));
    }
    let expires: Option<(String, i64)> = c
        .query_row(
            "SELECT user_id,expires_at FROM leases WHERE table_number=?1",
            [table],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .unwrap_or(None);
    if let Some((owner, until)) = expires
        && until > now()
        && owner != user
    {
        return failure(
            StatusCode::CONFLICT,
            "TABLE_LOCKED",
            "Mesa bloqueada por otro usuario",
            legacy,
        );
    }
    let _ = c.execute("INSERT INTO leases(table_number,user_id,expires_at) VALUES(?1,?2,?3) ON CONFLICT(table_number) DO UPDATE SET user_id=excluded.user_id,expires_at=excluded.expires_at",params![table,user,now()+60]);
    json_reply(json!({"success":true}))
}
fn static_file(dir: &PathBuf, path: &str) -> Response {
    let relative = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    let Ok(base) = fs::canonicalize(dir) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(target) = fs::canonicalize(base.join(relative)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !target.starts_with(base) || !target.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mime = match target.extension().and_then(|s| s.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    };
    match fs::read(target) {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, mime)
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
