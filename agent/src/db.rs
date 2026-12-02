use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open(path)?;
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS cache(path TEXT PRIMARY KEY, body TEXT NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS outbox(id TEXT PRIMARY KEY, idempotency_key TEXT NOT NULL UNIQUE, tenant_id TEXT NOT NULL, user_id TEXT NOT NULL, method TEXT NOT NULL, path TEXT NOT NULL, body TEXT NOT NULL, created_at INTEGER NOT NULL, status TEXT NOT NULL DEFAULT 'pending', attempts INTEGER NOT NULL DEFAULT 0, last_error TEXT);
CREATE INDEX IF NOT EXISTS outbox_order ON outbox(status,created_at,id);
CREATE TABLE IF NOT EXISTS conflicts(id TEXT PRIMARY KEY, outbox_id TEXT NOT NULL, http_status INTEGER NOT NULL, code TEXT, response_body TEXT NOT NULL, created_at INTEGER NOT NULL, resolved_at INTEGER);
CREATE TABLE IF NOT EXISTS items(detail_id TEXT PRIMARY KEY, order_id TEXT NOT NULL, table_number INTEGER NOT NULL, product_id INTEGER NOT NULL, quantity INTEGER NOT NULL, service_time INTEGER NOT NULL, preparation_area TEXT NOT NULL, item_status TEXT NOT NULL, notes TEXT NOT NULL, product_name TEXT NOT NULL DEFAULT '', local INTEGER NOT NULL DEFAULT 1);
CREATE INDEX IF NOT EXISTS items_station ON items(preparation_area,item_status);
CREATE TABLE IF NOT EXISTS leases(table_number INTEGER PRIMARY KEY, user_id TEXT NOT NULL, expires_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);")?;
    Ok(c)
}
#[derive(Debug, Clone)]
pub struct OutboxEntry {
    pub id: String,
    pub key: String,
    pub tenant_id: String,
    pub user_id: String,
    pub method: String,
    pub path: String,
    pub body: String,
    pub attempts: i64,
}
pub fn pending(c: &Connection) -> rusqlite::Result<Vec<OutboxEntry>> {
    let mut s = c.prepare("SELECT id,idempotency_key,tenant_id,user_id,method,path,body,attempts FROM outbox WHERE status='pending' ORDER BY created_at,id")?;
    s.query_map([], |r| {
        Ok(OutboxEntry {
            id: r.get(0)?,
            key: r.get(1)?,
            tenant_id: r.get(2)?,
            user_id: r.get(3)?,
            method: r.get(4)?,
            path: r.get(5)?,
            body: r.get(6)?,
            attempts: r.get(7)?,
        })
    })?
    .collect()
}
#[allow(clippy::too_many_arguments)]
pub fn enqueue(
    c: &mut Connection,
    id: &str,
    key: &str,
    tenant: &str,
    user: &str,
    method: &str,
    path: &str,
    body: &Value,
    now: i64,
) -> Result<bool, String> {
    let tx = c.transaction().map_err(|e| e.to_string())?;
    let exists: Option<(String, String, String, String, String)> = tx
        .query_row(
            "SELECT body,tenant_id,user_id,method,path FROM outbox WHERE idempotency_key=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(old) = exists {
        return if old
            == (
                body.to_string(),
                tenant.to_owned(),
                user.to_owned(),
                method.to_owned(),
                path.to_owned(),
            ) {
            Ok(false)
        } else {
            Err("Idempotency-Key reutilizada con otro cuerpo".into())
        };
    }
    tx.execute("INSERT INTO outbox(id,idempotency_key,tenant_id,user_id,method,path,body,created_at,status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'pending')", params![id,key,tenant,user,method,path,body.to_string(),now]).map_err(|e| e.to_string())?;
    project(&tx, path, body, id).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}
fn project(c: &Connection, path: &str, body: &Value, id: &str) -> rusqlite::Result<()> {
    if path.ends_with("/send") || path.ends_with("/send_order.php") {
        let table = number(&body["table_number"]).unwrap_or_default();
        let mut seq = 0;
        if let Some(times) = body["times"].as_array() {
            for time in times {
                let service_time = number(&time["service_time"]).unwrap_or_default();
                if let Some(items) = time["items"].as_array() {
                    for item in items {
                        if !item["sentTimestamp"].is_null() && item["sentTimestamp"] != false {
                            continue;
                        }
                        seq += 1;
                        let detail_id = format!("local:{id}:{seq}");
                        let product = product_info(c, number(&item["id"]).unwrap_or_default())?;
                        let area = item["preparation_area"]
                            .as_str()
                            .or_else(|| {
                                product
                                    .as_ref()
                                    .and_then(|v| v["preparation_area"].as_str())
                            })
                            .unwrap_or("COCINA");
                        let name = product
                            .as_ref()
                            .and_then(|v| v["name"].as_str())
                            .unwrap_or("");
                        c.execute("INSERT INTO items(detail_id,order_id,table_number,product_id,quantity,service_time,preparation_area,item_status,notes,product_name) VALUES(?1,?2,?3,?4,?5,?6,?7,'PENDIENTE',?8,?9)", params![detail_id, format!("local:{id}"), table, number(&item["id"]).unwrap_or_default(), number(&item["quantity"]).unwrap_or(1), service_time, area, item["comment"].as_str().unwrap_or(""),name])?;
                    }
                }
            }
        }
    } else if path.ends_with("update_item_status.php") || path.ends_with("/status") {
        let detail = body["detail_id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| body["detail_id"].to_string());
        c.execute(
            "UPDATE items SET item_status=?1 WHERE detail_id=?2",
            params![body["new_status"].as_str().unwrap_or(""), detail],
        )?;
    }
    Ok(())
}
pub fn station(c: &Connection, area: &str) -> rusqlite::Result<Value> {
    let mut s = c.prepare("SELECT detail_id,order_id,table_number,product_id,quantity,service_time,item_status,notes,product_name FROM items WHERE preparation_area=?1 AND item_status IN ('PENDIENTE','EN_PREPARACION') ORDER BY rowid")?;
    let rows = s.query_map([area], |r| Ok(json!({"detail_id":r.get::<_,String>(0)?,"order_id":r.get::<_,String>(1)?,"table_number":r.get::<_,i64>(2)?,"product_id":r.get::<_,i64>(3)?,"quantity":r.get::<_,i64>(4)?,"service_time":r.get::<_,i64>(5)?,"item_status":r.get::<_,String>(6)?,"special_notes":r.get::<_,String>(7)?,"product_name":r.get::<_,String>(8)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"success":true,"production_items":rows,"server_time":now_timestamp()}))
}
pub fn classify(status: u16) -> bool {
    matches!(status, 403 | 409 | 410 | 422)
}

fn now_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn mirror_station(c: &mut Connection, area: &str, value: &Value) -> rusqlite::Result<()> {
    let Some(rows) = value["production_items"].as_array() else {
        return Ok(());
    };
    let tx = c.transaction()?;
    tx.execute("DELETE FROM items WHERE preparation_area=?1 AND (local=0 OR EXISTS (SELECT 1 FROM outbox WHERE outbox.id=substr(items.order_id,7) AND outbox.status='done'))", [area])?;
    for row in rows {
        let str_id = |v: &Value| {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
        };
        tx.execute("INSERT INTO items(detail_id,order_id,table_number,product_id,quantity,service_time,preparation_area,item_status,notes,product_name,local) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,0) ON CONFLICT(detail_id) DO UPDATE SET item_status=excluded.item_status,product_name=excluded.product_name,local=0",params![str_id(&row["detail_id"]),str_id(&row["order_id"]),row["table_number"].as_i64().unwrap_or(0),row["product_id"].as_i64().unwrap_or(0),row["quantity"].as_i64().unwrap_or(0),row["service_time"].as_i64().unwrap_or(0),area,row["item_status"].as_str().unwrap_or("PENDIENTE"),row["special_notes"].as_str().unwrap_or(""),row["product_name"].as_str().unwrap_or("")])?;
    }
    tx.commit()
}

fn product_info(c: &Connection, id: i64) -> rusqlite::Result<Option<Value>> {
    fn find(v: &Value, id: i64) -> Option<Value> {
        if v["product_id"].as_i64() == Some(id)
            || v["id"].as_i64() == Some(id) && v["name"].is_string()
        {
            return Some(v.clone());
        }
        if let Some(a) = v.as_array() {
            for x in a {
                if let Some(p) = find(x, id) {
                    return Some(p);
                }
            }
        }
        if let Some(o) = v.as_object() {
            for x in o.values() {
                if let Some(p) = find(x, id) {
                    return Some(p);
                }
            }
        }
        None
    }
    let mut s =
        c.prepare("SELECT body FROM cache WHERE path LIKE '%product%' ORDER BY updated_at DESC")?;
    let rows = s.query_map([], |r| r.get::<_, String>(0))?;
    for body in rows {
        if let Ok(value) = serde_json::from_str::<Value>(&body?)
            && let Some(p) = find(&value, id)
        {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

pub fn number(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn database() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE outbox(id TEXT PRIMARY KEY,idempotency_key TEXT UNIQUE,tenant_id TEXT,user_id TEXT,method TEXT,path TEXT,body TEXT,created_at INTEGER,status TEXT,attempts INTEGER DEFAULT 0,last_error TEXT); CREATE TABLE cache(path TEXT PRIMARY KEY,body TEXT,updated_at INTEGER); CREATE TABLE items(detail_id TEXT PRIMARY KEY,order_id TEXT,table_number INTEGER,product_id INTEGER,quantity INTEGER,service_time INTEGER,preparation_area TEXT,item_status TEXT,notes TEXT,product_name TEXT DEFAULT '',local INTEGER DEFAULT 1);").unwrap();
        c
    }
    #[test]
    fn outbox_order_and_keys() {
        let mut c = database();
        let b =
            json!({"table_number":4,"times":[{"service_time":1,"items":[{"id":9,"quantity":2}]}]});
        enqueue(
            &mut c,
            "b",
            "key-b",
            "t",
            "u",
            "POST",
            "/v1/orders/send",
            &b,
            2,
        )
        .unwrap();
        enqueue(
            &mut c,
            "a",
            "key-a",
            "t",
            "u",
            "POST",
            "/v1/orders/send",
            &b,
            1,
        )
        .unwrap();
        let p = pending(&c).unwrap();
        assert_eq!((p[0].id.as_str(), p[0].key.as_str()), ("a", "key-a"));
        assert_eq!((p[1].id.as_str(), p[1].key.as_str()), ("b", "key-b"));
        assert!(
            !enqueue(
                &mut c,
                "c",
                "key-a",
                "t",
                "u",
                "POST",
                "/v1/orders/send",
                &b,
                3
            )
            .unwrap()
        );
        assert_eq!(pending(&c).unwrap().len(), 2);
    }
    #[test]
    fn projection_send_and_status() {
        let mut c = database();
        let b = json!({"table_number":4,"times":[{"service_time":1,"items":[{"id":9,"quantity":2,"comment":"sin sal"}]}]});
        enqueue(
            &mut c,
            "one",
            "one",
            "t",
            "u",
            "POST",
            "/v1/orders/send",
            &b,
            1,
        )
        .unwrap();
        let items = station(&c, "COCINA").unwrap();
        assert_eq!(items["production_items"][0]["table_number"], 4);
        assert_eq!(items["production_items"][0]["quantity"], 2);
        enqueue(
            &mut c,
            "two",
            "two",
            "t",
            "u",
            "POST",
            "/src/api/kitchen/update_item_status.php",
            &json!({"detail_id":"local:one:1","new_status":"LISTO"}),
            2,
        )
        .unwrap();
        assert!(
            station(&c, "COCINA").unwrap()["production_items"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn conflict_statuses() {
        for n in [403, 409, 410, 422] {
            assert!(classify(n));
        }
        for n in [200, 400, 429, 500] {
            assert!(!classify(n));
        }
    }
}
