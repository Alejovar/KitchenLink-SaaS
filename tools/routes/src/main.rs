//! `cargo run -q -p kl-routes > infra/terraform/routes.generated.json`
//!
//! Construye cada router con estado inerte (BD perezosa, sin red) y emite:
//! - `migrated_legacy_routes`: rutas protegidas (authorizer) → Lambda, incluidas las rutas `/v1`
//!   exactas y los alias legados `ANY /src/api/...php` (el PHP aceptaba GET y POST).
//! - `extra_public_routes`: rutas sin authorizer (login, refresh, face-login, webhook, config).
//!
//! Así API Gateway y el código no pueden divergir (una prueba compara el archivo versionado).

use serde_json::{Map, Value, json};
use std::sync::Arc;

fn collect(
    out: &mut Map<String, Value>,
    public: &mut Map<String, Value>,
    lambda: &str,
    routes: Vec<(String, String, Vec<String>, bool)>,
) {
    for (method, path, aliases, is_public) in routes {
        let key = format!("{method} {path}");
        if is_public {
            public.insert(key, json!(lambda));
        } else {
            out.insert(key, json!(lambda));
        }
        for a in aliases {
            out.insert(format!("ANY {a}"), json!(lambda));
        }
    }
}

#[tokio::main]
async fn main() {
    let db = kl_db::Db::lazy("mysql://inerte:inerte@127.0.0.1:1/inerte").expect("url");
    let conf = aws_sdk_dynamodb::Config::builder()
        .behavior_version(aws_sdk_dynamodb::config::BehaviorVersion::latest())
        .region(aws_sdk_dynamodb::config::Region::new("mx-central-1"))
        .credentials_provider(aws_sdk_dynamodb::config::Credentials::new(
            "x", "x", None, None, "routes",
        ))
        .build();
    let ddb = kl_ddb::Ddb {
        client: aws_sdk_dynamodb::Client::from_conf(conf),
    };
    let events = Arc::new(kl_events::Publisher::new(Arc::new(
        kl_events::MemorySink::default(),
    )));
    let sessions = Arc::new(kl_ddb::Sessions::new(ddb.clone(), "x".into()));
    let directory = Arc::new(kl_ddb::Directory::new(ddb.clone(), "x".into()));
    let store: Arc<dyn kl_reports::Store> = Arc::new(kl_reports::LocalStore { dir: "/tmp".into() });
    let faces = || {
        kl_biometric::store::FaceStore::new(
            db.clone(),
            Box::new(kl_biometric::store::LocalKeys::new(&[0u8; 32])),
        )
    };

    let (mut out, mut public) = (Map::new(), Map::new());
    collect(
        &mut out,
        &mut public,
        "kl-auth",
        kl_auth::router(kl_auth::AppState {
            db: db.clone(),
            sessions: sessions.clone(),
            directory: directory.clone(),
            mode: kl_auth::Mode::Local(kl_jwt::LocalSigner::new(&[0u8; 32])),
            legacy_compat: false,
            face: None,
        })
        .describe_full(),
    );
    collect(
        &mut out,
        &mut public,
        "kl-orders",
        kl_orders::router(kl_orders::AppState {
            db: db.clone(),
            events: events.clone(),
            sessions: None,
            holds: Some(Arc::new(kl_ddb::Holds::new(ddb.clone(), "x".into()))),
        })
        .describe_full(),
    );
    collect(
        &mut out,
        &mut public,
        "kl-kitchen",
        kl_kitchen::router(kl_kitchen::AppState {
            db: db.clone(),
            events: events.clone(),
        })
        .describe_full(),
    );
    collect(
        &mut out,
        &mut public,
        "kl-cashier",
        kl_cashier::router(kl_cashier::AppState {
            db: db.clone(),
            events: events.clone(),
        })
        .describe_full(),
    );
    collect(
        &mut out,
        &mut public,
        "kl-inventory",
        kl_inventory::router(kl_inventory::AppState {
            db: db.clone(),
            events: events.clone(),
        })
        .describe_full(),
    );
    collect(
        &mut out,
        &mut public,
        "kl-reservations",
        kl_reservations::router(kl_reservations::AppState {
            db: db.clone(),
            events: events.clone(),
        })
        .describe_full(),
    );
    collect(
        &mut out,
        &mut public,
        "kl-attendance",
        kl_attendance::router(kl_attendance::AppState {
            db: db.clone(),
            faces: faces(),
            kiosk: Some(kl_attendance::kiosk::KioskDeps {
                directory: directory.clone(),
                kiosks: kl_ddb::Kiosks::new(ddb.clone(), "x".into()),
                limiter: kl_ddb::RateLimiter::new(ddb.clone(), "x".into()),
            }),
        })
        .describe_full(),
    );
    let queue: Arc<dyn kl_reports::JobQueue> = Arc::new(kl_reports::InlineQueue {
        db: db.clone(),
        store: store.clone(),
        events: events.clone(),
    });
    collect(
        &mut out,
        &mut public,
        "kl-reports-api",
        kl_reports::router(kl_reports::AppState {
            db: db.clone(),
            queue,
            store: store.clone(),
            events: events.clone(),
        })
        .describe_full(),
    );
    let deps = Arc::new(kl_tenants::StepDeps {
        db: db.clone(),
        directory: directory.clone(),
        identity: Arc::new(kl_tenants::NoIdentity),
        store: store.clone(),
    });
    collect(
        &mut out,
        &mut public,
        "kl-tenants",
        kl_tenants::router(kl_tenants::AppState {
            db: db.clone(),
            directory: directory.clone(),
            workflows: Arc::new(kl_tenants::InlineWorkflows { deps }),
            identity: Arc::new(kl_tenants::NoIdentity),
            store: store.clone(),
            events: events.clone(),
            signup_limiter: Arc::new(kl_tenants::NoSignupLimit),
            quotes: Arc::new(kl_tenants::quotes::MemoryQuotes::default()),
        })
        .describe_full(),
    );
    collect(
        &mut out,
        &mut public,
        "kl-billing",
        kl_billing::router(kl_billing::AppState {
            db: db.clone(),
            directory: directory.clone(),
            stripe: Default::default(),
            http: reqwest::Client::new(),
        })
        .describe_full(),
    );
    struct NoDir;
    #[async_trait::async_trait]
    impl kl_directory::Lookup for NoDir {
        async fn by_slug(&self, _: &str) -> kl_core::Result<Option<kl_ddb::TenantEntry>> {
            Ok(None)
        }
    }
    collect(
        &mut out,
        &mut public,
        "kl-directory",
        kl_directory::router(kl_directory::AppState {
            dir: Arc::new(NoDir),
            domain: String::new(),
            env: String::new(),
        })
        .describe_full(),
    );

    let doc = json!({"migrated_legacy_routes": out, "extra_public_routes": public});
    println!("{}", serde_json::to_string_pretty(&doc).expect("json"));
}
