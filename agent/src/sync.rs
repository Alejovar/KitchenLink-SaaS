use crate::{App, db, now};
use rusqlite::params;
use std::sync::Arc;
use tokio::time::{Duration, sleep};

#[derive(Default)]
pub struct Connectivity {
    pub online: bool,
    pub failures: u8,
    pub successes: u8,
    pub offline_since: Option<i64>,
}
impl Connectivity {
    pub fn observe(&mut self, success: bool, timestamp: i64) -> bool {
        if success {
            self.successes = self.successes.saturating_add(1);
            self.failures = 0;
            if !self.online && self.successes >= 2 {
                self.online = true;
                self.offline_since = None;
                return true;
            }
        } else {
            self.failures = self.failures.saturating_add(1);
            self.successes = 0;
            if self.online && self.failures >= 3 {
                self.online = false;
                self.offline_since = Some(timestamp);
                return true;
            }
            if !self.online && self.offline_since.is_none() {
                self.offline_since = Some(timestamp);
            }
        }
        false
    }
}
pub async fn monitor(app: Arc<App>) {
    loop {
        let url = format!(
            "{}{}",
            app.config.cloud_api_base.trim_end_matches('/'),
            app.config.cloud_health_path
        );
        let success = app
            .client
            .get(&url)
            .send()
            .await
            .is_ok_and(|r| r.status().is_success());
        let changed = if let Ok(mut state) = app.connectivity.lock() {
            state.observe(success, now())
        } else {
            false
        };
        if changed && success {
            let _ = app.refresh_jwks().await;
        }
        if success && app.is_online() {
            let _ = replay(&app).await;
        }
        sleep(Duration::from_secs(5)).await;
    }
}
pub async fn replay(app: &App) -> Result<(), String> {
    let entries = {
        let c = app.db.lock().map_err(|e| e.to_string())?;
        db::pending(&c).map_err(|e| e.to_string())?
    };
    let had_entries = !entries.is_empty();
    for entry in entries {
        if !app.is_online() {
            break;
        }
        let method =
            reqwest::Method::from_bytes(entry.method.as_bytes()).map_err(|e| e.to_string())?;
        let url = format!(
            "{}{}",
            app.config.cloud_api_base.trim_end_matches('/'),
            entry.path
        );
        let mut request = app
            .client
            .request(method, url)
            .header("Idempotency-Key", &entry.key)
            .header("Content-Type", "application/json")
            .header("X-KL-Tenant-Id", &entry.tenant_id)
            .header("X-KL-Actor-User-Id", &entry.user_id)
            .header("X-KL-Branch-Id", app.config.branch_id.to_string());
        if let Some(token) = &app.sync_bearer {
            request = request.bearer_auth(token);
        }
        let outcome = match request.body(entry.body.clone()).send().await {
            Ok(r) if r.status().is_success() => ("done", 0, String::new()),
            Ok(r) => {
                let status = r.status().as_u16();
                let body = r.text().await.unwrap_or_default();
                if db::classify(status) {
                    ("conflict", status, body)
                } else {
                    ("retry", status, body)
                }
            }
            Err(e) => ("retry", 0, e.to_string()),
        };
        {
            let mut c = app.db.lock().map_err(|e| e.to_string())?;
            match outcome.0 {
                "done" => {
                    c.execute("UPDATE outbox SET status='done',attempts=attempts+1,last_error=NULL WHERE id=?1", [&entry.id]).map_err(|e| e.to_string())?;
                }
                "conflict" => {
                    let code = serde_json::from_str::<serde_json::Value>(&outcome.2)
                        .ok()
                        .and_then(|v| v["code"].as_str().map(str::to_owned));
                    let tx = c.transaction().map_err(|e| e.to_string())?;
                    tx.execute("INSERT INTO conflicts(id,outbox_id,http_status,code,response_body,created_at) VALUES(?1,?2,?3,?4,?5,?6)", params![uuid::Uuid::new_v4().to_string(),entry.id,outcome.1,code,outcome.2,now()]).map_err(|e| e.to_string())?;
                    tx.execute("UPDATE outbox SET status='conflict',attempts=attempts+1,last_error=?1 WHERE id=?2", params![format!("HTTP {}",outcome.1),entry.id]).map_err(|e| e.to_string())?;
                    tx.commit().map_err(|e| e.to_string())?;
                }
                _ => {
                    c.execute(
                        "UPDATE outbox SET attempts=attempts+1,last_error=?1 WHERE id=?2",
                        params![format!("HTTP {} {}", outcome.1, outcome.2), entry.id],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
        }
        let delay = 250_u64.saturating_mul(2_u64.saturating_pow(entry.attempts.min(6) as u32));
        sleep(Duration::from_millis(delay)).await;
        if outcome.0 == "retry" {
            break;
        }
    }
    if had_entries && app.is_online() {
        for (path, area) in [
            ("/src/api/kitchen/get_kitchen_orders.php", "COCINA"),
            ("/src/api/bar/get_bar_orders.php", "BARRA"),
        ] {
            let url = format!(
                "{}{}",
                app.config.cloud_api_base.trim_end_matches('/'),
                path
            );
            let mut req = app.client.get(url);
            if let Some(token) = &app.sync_bearer {
                req = req.bearer_auth(token);
            }
            if let Ok(response) = req.send().await
                && let Ok(value) = response.json::<serde_json::Value>().await
                && let Ok(mut c) = app.db.lock()
            {
                let _ = db::mirror_station(&mut c, area, &value);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use axum::{Json, Router, http::HeaderMap, routing::post};
    use serde_json::json;
    use std::{path::PathBuf, sync::Mutex};
    #[test]
    fn hysteresis() {
        let mut s = Connectivity {
            online: true,
            ..Default::default()
        };
        assert!(!s.observe(false, 10));
        assert!(!s.observe(false, 11));
        assert!(s.observe(false, 12));
        assert!(!s.online);
        assert_eq!(s.offline_since, Some(12));
        assert!(!s.observe(true, 13));
        assert!(s.observe(true, 14));
        assert!(s.online);
    }
    #[tokio::test]
    async fn replay_preserves_idempotency_header() {
        let router = Router::new().route(
            "/v1/orders/send",
            post(|headers: HeaderMap| async move {
                assert_eq!(headers.get("Idempotency-Key").unwrap(), "original-key");
                Json(json!({"success":true}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let file =
            std::env::temp_dir().join(format!("kl-agent-test-{}.sqlite3", uuid::Uuid::new_v4()));
        let mut conn = db::open(&file).unwrap();
        db::enqueue(
            &mut conn,
            "one",
            "original-key",
            "t",
            "u",
            "POST",
            "/v1/orders/send",
            &json!({"table_number":1,"times":[{"service_time":1,"items":[{"id":1}]}]}),
            1,
        )
        .unwrap();
        let (events, _) = tokio::sync::broadcast::channel(2);
        let app = crate::App {
            config: Config {
                tenant_id: "t".into(),
                branch_id: 1,
                cloud_api_base: format!("http://{addr}"),
                listen_addr: addr,
                data_dir: PathBuf::new(),
                static_dir: PathBuf::new(),
                cognito_issuer: "issuer".into(),
                cognito_client_id: "client".into(),
                allow_offline_payments: false,
                offline_auth_grace_hours: 8,
                cloud_health_path: "/health".into(),
            },
            client: reqwest::Client::new(),
            db: Mutex::new(conn),
            connectivity: Mutex::new(Connectivity {
                online: true,
                ..Default::default()
            }),
            events,
            sync_bearer: None,
        };
        replay(&app).await.unwrap();
        let c = app.db.lock().unwrap();
        assert!(db::pending(&c).unwrap().is_empty());
        drop(c);
        std::fs::remove_file(file).ok();
    }
}
