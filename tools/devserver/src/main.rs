//! `kl-devserver`: entorno local completo en un solo proceso (equivale a API Gateway + Lambdas
//! + WebSocket API + CloudFront). Solo para desarrollo: exige `KL_ENV=local`.
//!
//! Variables: ver `local/devserver.env.example`.

use axum::Router as Axum;
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use kl_authorizer::{Authorizer, NoLimit};
use kl_events::{OutgoingEvent, Publisher, Sink};
use kl_http::{HttpRequest, HttpResponse};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::broadcast;

type Handler =
    Box<dyn Fn(HttpRequest) -> Pin<Box<dyn Future<Output = HttpResponse> + Send>> + Send + Sync>;

struct Svc {
    prefixes: &'static [&'static str],
    handle: Handler,
}

fn svc<S: Send + Sync + 'static>(prefixes: &'static [&'static str], r: kl_http::Router<S>) -> Svc {
    let r = Arc::new(r);
    Svc {
        prefixes,
        handle: Box::new(move |req| {
            let r = r.clone();
            Box::pin(async move { r.handle(req).await })
        }),
    }
}

/// Sink que reparte los eventos a los WebSocket locales (como fan-out en AWS).
struct LocalHub {
    tx: broadcast::Sender<(String, String)>,
}

#[async_trait::async_trait]
impl Sink for LocalHub {
    async fn put(&self, events: &[OutgoingEvent]) -> kl_core::Result<Vec<String>> {
        for e in events {
            let env = serde_json::json!({"detail-type": e.detail_type, "source": e.source,
                "detail": serde_json::from_str::<serde_json::Value>(&e.detail).unwrap_or_default()});
            if let Ok((et, ev)) = kl_events::parse_eventbridge_envelope(&env) {
                for (station, topic) in kl_realtime::event_topics(&ev, et) {
                    let _ = self
                        .tx
                        .send((topic, kl_realtime::server_message(&ev, et, &station)));
                }
            }
        }
        Ok(events.iter().map(|e| e.event_id.clone()).collect())
    }
}

struct App {
    services: Vec<Svc>,
    authz: Authorizer,
    hub: broadcast::Sender<(String, String)>,
    static_dir: PathBuf,
}

fn json_resp(status: u16, body: serde_json::Value) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [("content-type", "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn api(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path().to_string();
    let Some(s) = app
        .services
        .iter()
        .find(|s| s.prefixes.iter().any(|p| path.starts_with(p)))
    else {
        return json_resp(
            404,
            serde_json::json!({"success": false, "message": "Ruta no encontrada."}),
        );
    };
    let mut hmap = HashMap::new();
    for (k, v) in headers.iter() {
        if let Ok(v) = v.to_str() {
            hmap.insert(k.as_str().to_ascii_lowercase(), v.to_string());
        }
    }
    // Igual que API Gateway: si hay Bearer, el authorizer decide y entrega el contexto.
    let mut authorizer = HashMap::new();
    if let Some(tok) = hmap
        .get("authorization")
        .and_then(|h| kl_jwt::bearer(h))
        .map(str::to_string)
    {
        match app.authz.authorize(&tok).await {
            Ok(p) => authorizer = p.to_authorizer_context(),
            Err(e) => {
                return json_resp(
                    e.http_status().max(401),
                    serde_json::json!({"success": false, "message": e.message, "code": e.code}),
                );
            }
        }
    }
    let query = uri
        .query()
        .map(|q| {
            q.split('&')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.to_string(), urlish(v)))
                .collect()
        })
        .unwrap_or_default();
    let resp = (s.handle)(HttpRequest {
        method: method.to_string(),
        path,
        query,
        headers: hmap,
        body: (!body.is_empty()).then(|| body.to_vec()),
        authorizer,
        request_id: format!("local-{}", std::process::id()),
        source_ip: Some("127.0.0.1".into()),
    })
    .await;
    let mut b = Response::builder().status(resp.status);
    for (k, v) in resp.headers {
        b = b.header(k, v);
    }
    b.body(Body::from(resp.body)).unwrap()
}

fn urlish(v: &str) -> String {
    v.replace('+', " ").replace("%20", " ").replace("%25", "%")
}

async fn config(headers: HeaderMap) -> Response {
    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("127.0.0.1:3000")
        .to_string();
    json_resp(
        200,
        serde_json::json!({
            "tenant_slug": std::env::var("KL_DEV_TENANT").unwrap_or_else(|_| "demo".into()),
            "api_base": "", "ws_url": format!("ws://{host}/ws"), "cell": "c1", "env": "local",
        }),
    )
}

async fn ws(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
    up: WebSocketUpgrade,
) -> Response {
    let Some(tok) = q.get("token") else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Ok(p) = app.authz.authorize(tok).await else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let rx = app.hub.subscribe();
    up.on_upgrade(move |socket| ws_session(socket, p, rx))
}

async fn ws_session(
    socket: WebSocket,
    p: kl_authz::Principal,
    mut rx: broadcast::Receiver<(String, String)>,
) {
    let (mut tx, mut inbound) = socket.split();
    let topics: Arc<tokio::sync::RwLock<HashSet<String>>> = Arc::default();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<String>(256);
    let writer = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if tx.send(Message::Text(m.into())).await.is_err() {
                break;
            }
        }
    });
    let t2 = topics.clone();
    let o2 = out_tx.clone();
    let fanout = tokio::spawn(async move {
        while let Ok((topic, msg)) = rx.recv().await {
            if t2.read().await.contains(&topic) && o2.send(msg).await.is_err() {
                break;
            }
        }
    });
    while let Some(Ok(msg)) = inbound.next().await {
        let Message::Text(text) = msg else { continue };
        let reply = match kl_realtime::parse_client(&text) {
            Some(kl_realtime::ClientMsg::Ping) => kl_realtime::pong(),
            Some(kl_realtime::ClientMsg::Subscribe { stations }) => {
                match kl_realtime::subscription_topics(&p, &stations) {
                    Ok(ts) => {
                        topics.write().await.extend(ts);
                        kl_realtime::subscribed(&stations)
                    }
                    Err(e) => kl_realtime::error_msg(&e),
                }
            }
            None => kl_realtime::error_msg("mensaje no reconocido"),
        };
        if out_tx.send(reply).await.is_err() {
            break;
        }
    }
    fanout.abort();
    writer.abort();
}

const DEV_CSP: &str = "default-src 'self'; \
    script-src 'self' https://cdnjs.cloudflare.com https://cdn.jsdelivr.net; \
    style-src 'self' 'unsafe-inline' https://fonts.googleapis.com https://cdnjs.cloudflare.com; \
    font-src 'self' https://fonts.gstatic.com https://cdnjs.cloudflare.com data:; \
    img-src 'self' data: blob:; media-src 'self' blob: mediastream:; \
    connect-src 'self' ws: https://cdn.jsdelivr.net; worker-src 'self' blob:; \
    object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

async fn static_file(State(app): State<Arc<App>>, uri: Uri) -> Response {
    let mut rel = uri.path().trim_start_matches('/').to_string();
    // Mismo comportamiento que frontend/cloudfront/rewrite.js.
    if rel == "admin" {
        return axum::response::Redirect::permanent("/admin/").into_response();
    }
    if rel.is_empty() || rel.ends_with('/') {
        rel.push_str("index.html");
    }
    // Mismo mapeo que la CloudFront Function: páginas .php → .html.
    if rel.ends_with(".php") && !rel.starts_with("src/api/") {
        rel = rel.trim_end_matches(".php").to_string() + ".html";
    }
    if rel.contains("..") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let path = app.static_dir.join(&rel);
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let ct = match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
                "html" => "text/html; charset=utf-8",
                "js" | "mjs" => "text/javascript; charset=utf-8",
                "css" => "text/css; charset=utf-8",
                "json" | "webmanifest" => "application/json",
                "png" => "image/png",
                "svg" => "image/svg+xml",
                "jpg" | "jpeg" => "image/jpeg",
                _ => "application/octet-stream",
            };
            // Mismos encabezados de seguridad que la CloudFront de producción (modules/edge),
            // para que las pruebas locales detecten si algo rompe la CSP.
            (
                [
                    ("content-type", ct),
                    ("content-security-policy", DEV_CSP),
                    ("x-frame-options", "DENY"),
                    ("x-content-type-options", "nosniff"),
                    ("referrer-policy", "strict-origin-when-cross-origin"),
                ],
                bytes,
            )
                .into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

fn ddb(endpoint: &str) -> kl_ddb::Ddb {
    let conf = aws_sdk_dynamodb::Config::builder()
        .behavior_version(aws_sdk_dynamodb::config::BehaviorVersion::latest())
        .region(aws_sdk_dynamodb::config::Region::new("mx-central-1"))
        .endpoint_url(endpoint)
        .credentials_provider(aws_sdk_dynamodb::config::Credentials::new(
            "local",
            "local",
            None,
            None,
            "devserver",
        ))
        .build();
    kl_ddb::Ddb {
        client: aws_sdk_dynamodb::Client::from_conf(conf),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var("KL_ENV").as_deref() != Ok("local") {
        return Err("kl-devserver solo se ejecuta con KL_ENV=local".into());
    }
    kl_obs::init("devserver");
    let db = kl_db::Db::from_env().await?;
    let d =
        ddb(&std::env::var("KL_DDB_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:38000".into()));
    let (hub, _) = broadcast::channel(1024);
    let events = Arc::new(Publisher::new(Arc::new(LocalHub { tx: hub.clone() })));
    let sessions = Arc::new(kl_ddb::Sessions::new(d.clone(), "kl-local-sessions".into()));
    let directory = Arc::new(kl_ddb::Directory::new(
        d.clone(),
        "kl-local-directory".into(),
    ));
    let signer = || kl_jwt::LocalSigner::from_env();
    let face = kl_biometric::store::LocalKeys::from_env().ok().map(|k| {
        Arc::new(kl_auth::face::FaceIdentifier {
            store: kl_biometric::store::FaceStore::new(db.clone(), Box::new(k)),
        })
    });

    let store: Arc<dyn kl_reports::Store> = Arc::new(kl_reports::LocalStore {
        dir: PathBuf::from(
            std::env::var("KL_LOCAL_STORE_DIR").unwrap_or_else(|_| "local/data/store".into()),
        ),
    });
    let reports_queue: Arc<dyn kl_reports::JobQueue> = Arc::new(kl_reports::InlineQueue {
        db: db.clone(),
        store: store.clone(),
        events: events.clone(),
    });
    let services = vec![
        svc(
            &[
                "/v1/auth/",
                "/src/api/manager/users/get_all_users.php",
                "/src/api/manager/users/get_roles.php",
                "/src/api/manager/users/save_user.php",
                "/src/api/manager/users/toggle_user_status.php",
            ],
            kl_auth::router(kl_auth::AppState {
                db: db.clone(),
                sessions: sessions.clone(),
                directory: directory.clone(),
                mode: kl_auth::Mode::Local(signer()?),
                legacy_compat: false,
                face,
            }),
        ),
        svc(
            &[
                "/v1/orders/",
                "/src/api/orders/",
                "/src/php/ajax_check_notifications.php",
            ],
            kl_orders::router(kl_orders::AppState {
                db: db.clone(),
                events: events.clone(),
                sessions: Some(sessions.clone()),
                holds: Some(Arc::new(kl_ddb::Holds::new(
                    d.clone(),
                    "kl-local-sessions".into(),
                ))),
            }),
        ),
        svc(
            &["/v1/kitchen/", "/src/api/kitchen/", "/src/api/bar/"],
            kl_kitchen::router(kl_kitchen::AppState {
                db: db.clone(),
                events: events.clone(),
            }),
        ),
        svc(
            &[
                "/v1/cashier/",
                "/src/api/cashier/",
                "/src/api/manager/get_active_servers.php",
            ],
            kl_cashier::router(kl_cashier::AppState {
                db: db.clone(),
                events: events.clone(),
            }),
        ),
        svc(
            &[
                "/v1/inventory/",
                "/src/api/manager/menu/",
                "/src/api/manager/waste/",
            ],
            kl_inventory::router(kl_inventory::AppState {
                db: db.clone(),
                events: events.clone(),
            }),
        ),
        svc(
            &[
                "/v1/reservations/",
                "/src/api/add_reservation.php",
                "/src/api/get_reservations.php",
                "/src/api/update_reservation.php",
                "/src/api/archive_reservation.php",
                "/src/api/get_reservation_details.php",
                "/src/api/get_available_tables.php",
                "/src/api/get_current_available_tables.php",
                "/src/api/get_table_status.php",
                "/src/api/update_table_status.php",
                "/src/api/cleanup_tables.php",
                "/src/api/get_waiting_list.php",
                "/src/api/add_to_waitlist.php",
                "/src/api/archive_from_waitlist.php",
                "/src/api/seat_client.php",
            ],
            kl_reservations::router(kl_reservations::AppState {
                db: db.clone(),
                events: events.clone(),
            }),
        ),
        svc(
            &[
                "/v1/attendance/",
                "/src/api/attendance/",
                "/src/attendance/",
                "/src/api/manager/users/save_face.php",
            ],
            kl_attendance::router(kl_attendance::AppState {
                db: db.clone(),
                faces: kl_biometric::store::FaceStore::new(
                    db.clone(),
                    Box::new(kl_biometric::store::LocalKeys::from_env()?),
                ),
                kiosk: Some(kl_attendance::kiosk::KioskDeps {
                    directory: directory.clone(),
                    kiosks: kl_ddb::Kiosks::new(d.clone(), "kl-local-sessions".into()),
                    limiter: kl_ddb::RateLimiter::new(d.clone(), "kl-local-usage".into()),
                }),
            }),
        ),
        svc(
            &["/v1/reports/", "/src/api/manager/reports/"],
            kl_reports::router(kl_reports::AppState {
                db: db.clone(),
                queue: reports_queue.clone(),
                store: store.clone(),
                events: events.clone(),
            }),
        ),
        svc(
            &["/v1/tenants"],
            kl_tenants::router(kl_tenants::AppState {
                db: db.clone(),
                directory: directory.clone(),
                workflows: Arc::new(kl_tenants::InlineWorkflows {
                    deps: Arc::new(kl_tenants::StepDeps {
                        db: db.clone(),
                        directory: directory.clone(),
                        identity: Arc::new(kl_tenants::NoIdentity),
                        store: store.clone(),
                    }),
                }),
                identity: Arc::new(kl_tenants::NoIdentity),
                store: store.clone(),
                events: events.clone(),
                signup_limiter: Arc::new(kl_tenants::NoSignupLimit),
                quotes: Arc::new(kl_tenants::quotes::MemoryQuotes::default()),
            }),
        ),
        svc(
            &["/v1/billing/"],
            kl_billing::router(kl_billing::AppState {
                db: db.clone(),
                directory: directory.clone(),
                http: reqwest::Client::new(),
                stripe: kl_billing::StripeConfig {
                    webhook_secret: std::env::var("KL_STRIPE_WEBHOOK_SECRET").unwrap_or_default(),
                    ..Default::default()
                },
            }),
        ),
    ];
    let authz = Authorizer {
        verifier: kl_jwt::Verifier::Local(signer()?),
        sessions: Box::new(kl_ddb::Sessions::new(d.clone(), "kl-local-sessions".into())),
        directory: Box::new(kl_ddb::Directory::new(d, "kl-local-directory".into())),
        limiter: Box::new(NoLimit),
    };
    let static_dir =
        PathBuf::from(std::env::var("KL_STATIC_DIR").unwrap_or_else(|_| "frontend/public".into()));
    let app = Arc::new(App {
        services,
        authz,
        hub,
        static_dir,
    });
    let router = Axum::new()
        .route("/config.json", get(config))
        .route("/ws", get(ws))
        .route("/v1/{*rest}", axum::routing::any(api))
        .route("/src/api/{*rest}", axum::routing::any(api))
        .route(
            "/src/php/ajax_check_notifications.php",
            axum::routing::any(api),
        )
        .fallback(static_file)
        .with_state(app);
    let addr = std::env::var("KL_DEV_ADDR").unwrap_or_else(|_| "127.0.0.1:3000".into());
    tracing::info!(%addr, "kl-devserver escuchando");
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, router).await?;
    Ok(())
}
