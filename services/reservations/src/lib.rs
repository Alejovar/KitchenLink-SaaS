//! Servicio `reservations`: reservaciones, mesas físicas (`tables`) y lista de espera.
//!
//! Cambios respecto al PHP:
//! - Requiere rol hostess o gerente (el PHP solo exigía sesión; varios endpoints ni eso).
//! - Nombres con acentos/ñ válidos (el PHP solo aceptaba `[a-zA-Z ]`).
//! - Fecha/hora validadas en la zona horaria de la sucursal (`branches.timezone`).
//! - Las mesas de una reservación deben pertenecer al tenant (antes se insertaba cualquier id).

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use chrono_tz::Tz;
use kl_authz::Permission;
use kl_core::{AppError, EventType, Result};
use kl_db::{Db, ScopedQuery, TenantCtx, scoped};
use kl_events::Publisher;
use kl_http::{Reply, Req, Router, opts};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct AppState {
    pub db: Db,
    pub events: Arc<Publisher>,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("reservations", state)
        .post(
            "/v1/reservations",
            opts().alias("/src/api/add_reservation.php"),
            add_reservation,
        )
        .get(
            "/v1/reservations",
            opts().alias("/src/api/get_reservations.php"),
            list_reservations,
        )
        .post(
            "/v1/reservations/update",
            opts().alias("/src/api/update_reservation.php"),
            update_reservation,
        )
        .post(
            "/v1/reservations/archive",
            opts().alias("/src/api/archive_reservation.php"),
            archive_reservation,
        )
        .get(
            "/v1/reservations/{id}",
            opts().alias("/src/api/get_reservation_details.php"),
            reservation_details,
        )
        .get(
            "/v1/reservations/tables/available",
            opts().alias("/src/api/get_available_tables.php"),
            available_tables,
        )
        .get(
            "/v1/reservations/tables/current-available",
            opts().alias("/src/api/get_current_available_tables.php"),
            current_available,
        )
        .get(
            "/v1/reservations/tables/status",
            opts().alias("/src/api/get_table_status.php"),
            table_status,
        )
        .post(
            "/v1/reservations/tables/toggle",
            opts().alias("/src/api/update_table_status.php"),
            toggle_table,
        )
        .post(
            "/v1/reservations/tables/cleanup",
            opts().alias("/src/api/cleanup_tables.php"),
            cleanup_tables,
        )
        .get(
            "/v1/reservations/waitlist",
            opts().alias("/src/api/get_waiting_list.php"),
            waitlist,
        )
        .post(
            "/v1/reservations/waitlist",
            opts().alias("/src/api/add_to_waitlist.php"),
            add_waitlist,
        )
        .post(
            "/v1/reservations/waitlist/archive",
            opts().alias("/src/api/archive_from_waitlist.php"),
            archive_waitlist,
        )
        .post(
            "/v1/reservations/waitlist/seat",
            opts().alias("/src/api/seat_client.php"),
            seat_client,
        )
        .get("/v1/reservations/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

fn hostess(r: &Req) -> Result<(&kl_authz::Principal, TenantCtx)> {
    let p = r.principal()?;
    p.require(Permission::ReservationsManage)
        .map_err(|_| AppError::forbidden("Acceso denegado."))?;
    Ok((p, TenantCtx::from_principal(p)))
}

// ───────────────────────── Validaciones (puras) ─────────────────────────

pub fn valid_name(n: &str) -> bool {
    let n = n.trim();
    !n.is_empty()
        && n.chars().count() <= 150
        && n.chars()
            .all(|c| c.is_alphabetic() || c == ' ' || c == '.' || c == '\'')
}

pub fn valid_people(p: &str) -> Option<i64> {
    let p = p.trim();
    (p.len() <= 2 && p.chars().all(|c| c.is_ascii_digit()))
        .then(|| p.parse().ok())
        .flatten()
        .filter(|n| (1..=99).contains(n))
}

pub fn valid_phone(p: &str) -> bool {
    p.is_empty() || (p.len() <= 10 && p.chars().all(|c| c.is_ascii_digit()))
}

/// Horario permitido de reservaciones (configurable por tenant en el futuro).
pub const OPEN: (u32, u32) = (8, 0);
pub const CLOSE: (u32, u32) = (22, 0);

/// Valida fecha y hora contra "ahora" en la zona de la sucursal.
pub fn validate_slot(
    date: &str,
    time: &str,
    tz: Tz,
    now_utc: chrono::DateTime<chrono::Utc>,
) -> Result<(NaiveDate, NaiveTime)> {
    let d = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| AppError::bad_request("El formato de fecha u hora es inválido."))?;
    let t = NaiveTime::parse_from_str(time, "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(time, "%H:%M:%S"))
        .map_err(|_| AppError::bad_request("El formato de fecha u hora es inválido."))?;
    let local_now = now_utc.with_timezone(&tz).naive_local();
    if NaiveDateTime::new(d, t) < local_now {
        return Err(AppError::bad_request(
            "No se puede reservar en una fecha y hora pasadas.",
        ));
    }
    let open = NaiveTime::from_hms_opt(OPEN.0, OPEN.1, 0).unwrap();
    let close = NaiveTime::from_hms_opt(CLOSE.0, CLOSE.1, 0).unwrap();
    if t < open || t > close {
        return Err(AppError::bad_request(
            "Las reservaciones son solo de 8:00 AM a 10:00 PM.",
        ));
    }
    Ok((d, t))
}

async fn branch_tz(s: &AppState, ctx: &TenantCtx) -> Result<Tz> {
    let tz = scoped(
        ctx,
        "SELECT timezone FROM branches WHERE tenant_id = :tenant AND branch_id = :branch",
    )?
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|r| r["timezone"].as_str().map(str::to_string))
    .unwrap_or_else(|| "America/Mexico_City".into());
    Ok(tz.parse().unwrap_or(chrono_tz::America::Mexico_City))
}

fn ids(v: Option<&Value>) -> Vec<i64> {
    v.and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_i64().or_else(|| x.as_str()?.parse().ok()))
                .filter(|i| *i > 0)
                .collect()
        })
        .unwrap_or_default()
}

async fn changed(
    s: &AppState,
    tx: &mut kl_db::MySqlConnection,
    ctx: &TenantCtx,
    p: &kl_authz::Principal,
    et: EventType,
    data: Value,
) -> Result<String> {
    let _ = s;
    kl_events::stage(tx, ctx, et, Some(p.user_id), data).await
}

// ───────────────────────── Reservaciones ─────────────────────────

pub async fn add_reservation(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = hostess(&r)?;
    let tables = ids(r.field("table_ids"));
    let name = r
        .str("customer_name")
        .unwrap_or_default()
        .trim()
        .to_string();
    let date = r.str("reservation_date").unwrap_or_default();
    let time = r.str("reservation_time").unwrap_or_default();
    let people = r.str("number_of_people").unwrap_or_default();
    let phone = r
        .str("customer_phone")
        .unwrap_or_default()
        .trim()
        .to_string();
    let notes = r
        .str("special_requests")
        .unwrap_or_default()
        .trim()
        .chars()
        .take(500)
        .collect::<String>();
    if tables.is_empty()
        || name.is_empty()
        || date.is_empty()
        || time.is_empty()
        || people.trim().is_empty()
    {
        return Err(AppError::bad_request(
            "Faltan datos requeridos (Fecha, Hora, Mesas, Nombre o N° de Personas).",
        ));
    }
    if !valid_name(&name) {
        return Err(AppError::bad_request(
            "El nombre solo puede contener letras y espacios.",
        ));
    }
    let people = valid_people(&people)
        .ok_or_else(|| AppError::bad_request("El número de personas debe ser entre 1 y 99."))?;
    if !valid_phone(&phone) {
        return Err(AppError::bad_request(
            "El teléfono debe contener máximo 10 dígitos.",
        ));
    }
    let (d, t) = validate_slot(&date, &time, branch_tz(&s, &ctx).await?, chrono::Utc::now())?;

    let mut tx = s.db.begin().await?;
    // Las mesas deben existir en el tenant/sucursal y no estar reservadas en el mismo horario.
    let q = ScopedQuery::new_with_in_list(
        &ctx,
        "SELECT id FROM tables WHERE tenant_id = :tenant AND branch_id = :branch AND id IN ({in}) FOR UPDATE",
        tables.len(),
    )?;
    let found = tables
        .iter()
        .fold(q, |q, i| q.bind(*i))
        .fetch_json(&mut *tx)
        .await?;
    if found.len() != tables.len() {
        return Err(AppError::bad_request("Alguna mesa no existe."));
    }
    let q = ScopedQuery::new_with_in_list(&ctx,
        "SELECT rt.table_id FROM reservation_tables rt JOIN reservations r ON r.id = rt.reservation_id AND r.tenant_id = :tenant \
         WHERE rt.tenant_id = :tenant AND r.reservation_date = ? AND r.reservation_time = ? AND rt.table_id IN ({in})", tables.len())?
        .bind(d).bind(t);
    if !tables
        .iter()
        .fold(q, |q, i| q.bind(*i))
        .fetch_json(&mut *tx)
        .await?
        .is_empty()
    {
        return Err(AppError::conflict(
            "TABLE_RESERVED",
            "Alguna mesa ya está reservada en ese horario.",
        ));
    }
    let (_, rid) = scoped(&ctx,
        "INSERT INTO reservations (tenant_id, branch_id, hostess_id, customer_name, customer_phone, reservation_date, reservation_time, \
            number_of_people, special_requests) VALUES (:tenant, :branch, ?, ?, ?, ?, ?, ?, ?)")?
        .bind(p.user_id.0).bind(name.as_str()).bind(phone.as_str()).bind(d).bind(t).bind(people).bind(notes.as_str())
        .execute(&mut *tx).await?;
    for tid in &tables {
        scoped(&ctx, "INSERT INTO reservation_tables (tenant_id, branch_id, reservation_id, table_id) VALUES (:tenant, :branch, ?, ?)")?
            .bind(rid as i64).bind(*tid).execute(&mut *tx).await?;
    }
    let ev = changed(
        &s,
        &mut tx,
        &ctx,
        p,
        EventType::ReservationChanged,
        json!({"reservation_id": rid, "action": "created"}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::ok(json!({"id": rid})))
}

pub async fn list_reservations(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = hostess(&r)?;
    let date = match r.str("date") {
        Some(d) => NaiveDate::parse_from_str(&d, "%Y-%m-%d")
            .map_err(|_| AppError::bad_request("Fecha inválida."))?,
        None => chrono::Utc::now()
            .with_timezone(&branch_tz(&s, &ctx).await?)
            .date_naive(),
    };
    let mut rows = scoped(&ctx,
        "SELECT r.id, r.customer_name, r.customer_phone, r.reservation_time, r.number_of_people, r.special_requests, \
                'reservada' AS status, u.name AS hostess_name, \
                GROUP_CONCAT(t.table_name ORDER BY t.table_name SEPARATOR ', ') AS table_names \
         FROM reservations r \
         LEFT JOIN users u ON r.hostess_id = u.id AND u.tenant_id = :tenant \
         LEFT JOIN reservation_tables rt ON r.id = rt.reservation_id AND rt.tenant_id = :tenant \
         LEFT JOIN tables t ON rt.table_id = t.id AND t.tenant_id = :tenant \
         WHERE r.tenant_id = :tenant AND r.branch_id = :branch AND r.reservation_date = ? \
         GROUP BY r.id, r.customer_name, r.customer_phone, r.reservation_time, r.number_of_people, r.special_requests, u.name \
         ORDER BY r.reservation_time ASC")?
        .bind(date).fetch_json(s.db.pool()).await?;
    for row in rows.iter_mut() {
        if row["table_names"].is_null() {
            row["table_names"] = json!("Ninguna asignada");
        }
    }
    // Contrato PHP: arreglo desnudo (sin sobre).
    Ok(Reply::raw(200, Value::Array(rows)))
}

pub async fn reservation_details(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = hostess(&r)?;
    let id = r
        .int("id")
        .filter(|i| *i > 0)
        .ok_or_else(|| AppError::bad_request("ID de reservación inválido."))?;
    match scoped(&ctx,
        "SELECT customer_name, customer_phone, reservation_date, reservation_time, number_of_people, special_requests \
         FROM reservations WHERE tenant_id = :tenant AND id = ?")?
        .bind(id).fetch_one_json(s.db.pool()).await?
    {
        Some(res) => Ok(Reply::ok(json!({"reservation": res}))),
        None => Ok(Reply::raw(200, json!({"success": false, "message": "Reservación no encontrada."}))),
    }
}

pub async fn update_reservation(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = hostess(&r)?;
    let id = r.int("reservation_id").filter(|i| *i > 0);
    let name = r
        .str("customer_name")
        .unwrap_or_default()
        .trim()
        .to_string();
    let date = r.str("reservation_date").unwrap_or_default();
    let time = r.str("reservation_time").unwrap_or_default();
    let people = r.str("number_of_people").unwrap_or_default();
    let (Some(id), false, false, false, false) = (
        id,
        name.is_empty(),
        date.is_empty(),
        time.is_empty(),
        people.is_empty(),
    ) else {
        return Err(AppError::bad_request(
            "Faltan campos obligatorios para actualizar.",
        ));
    };
    if !valid_name(&name) {
        return Err(AppError::bad_request(
            "El nombre solo puede contener letras y espacios.",
        ));
    }
    let people = valid_people(&people)
        .ok_or_else(|| AppError::bad_request("El número de personas debe ser entre 1 y 99."))?;
    let phone = r.str("customer_phone").unwrap_or_default();
    if !valid_phone(phone.trim()) {
        return Err(AppError::bad_request(
            "El teléfono debe contener máximo 10 dígitos.",
        ));
    }
    let (d, t) = validate_slot(&date, &time, branch_tz(&s, &ctx).await?, chrono::Utc::now())?;
    let mut tx = s.db.begin().await?;
    let (n, _) = scoped(&ctx,
        "UPDATE reservations SET customer_name = ?, customer_phone = ?, reservation_date = ?, reservation_time = ?, \
            number_of_people = ?, special_requests = ? WHERE tenant_id = :tenant AND id = ?")?
        .bind(name.as_str()).bind(phone.trim()).bind(d).bind(t).bind(people)
        .bind(r.str("special_requests").map(|x| x.chars().take(500).collect::<String>())).bind(id)
        .execute(&mut *tx).await?;
    if n == 0 {
        return Ok(Reply::raw(
            200,
            json!({"success": false, "message": "No se realizaron cambios o la reservación no existe."}),
        ));
    }
    let ev = changed(
        &s,
        &mut tx,
        &ctx,
        p,
        EventType::ReservationChanged,
        json!({"reservation_id": id, "action": "updated"}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::message("Reservación actualizada con éxito."))
}

pub async fn archive_reservation(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = hostess(&r)?;
    let id = r.int("reservation_id").unwrap_or(0);
    let status = r.str("status").unwrap_or_default();
    if id <= 0 || !["completada", "cancelada", "no-show"].contains(&status.as_str()) {
        return Ok(Reply::raw(
            200,
            json!({"success": false, "message": "Datos inválidos."}),
        ));
    }
    let mut tx = s.db.begin().await?;
    let res = scoped(
        &ctx,
        "SELECT * FROM reservations WHERE tenant_id = :tenant AND id = ? FOR UPDATE",
    )?
    .bind(id)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("Reservación no encontrada."))?;
    let tables: Vec<i64> = scoped(
        &ctx,
        "SELECT table_id FROM reservation_tables WHERE tenant_id = :tenant AND reservation_id = ?",
    )?
    .bind(id)
    .fetch_json(&mut *tx)
    .await?
    .iter()
    .filter_map(|r| r["table_id"].as_i64())
    .collect();
    for tid in tables
        .iter()
        .map(|t| Some(*t))
        .chain(tables.is_empty().then_some(None))
    {
        scoped(&ctx,
            "INSERT INTO reservations_history (tenant_id, branch_id, original_reservation_id, hostess_id, table_id, customer_name, \
                customer_phone, reservation_date, reservation_time, number_of_people, special_requests, created_at, final_status) \
             VALUES (:tenant, :branch, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")?
            .bind(id).bind(res["hostess_id"].as_i64()).bind(tid).bind(res["customer_name"].as_str().unwrap_or_default())
            .bind(res["customer_phone"].as_str().map(str::to_string)).bind(res["reservation_date"].as_str().unwrap_or_default())
            .bind(res["reservation_time"].as_str().unwrap_or_default()).bind(res["number_of_people"].as_i64())
            .bind(res["special_requests"].as_str().map(str::to_string)).bind(res["created_at"].as_str().map(str::to_string))
            .bind(status.as_str())
            .execute(&mut *tx).await?;
    }
    if status == "completada" && !tables.is_empty() {
        let q = ScopedQuery::new_with_in_list(
            &ctx,
            "UPDATE tables SET status = 'ocupado', status_changed_at = NOW() WHERE tenant_id = :tenant AND id IN ({in})",
            tables.len(),
        )?;
        tables
            .iter()
            .fold(q, |q, i| q.bind(*i))
            .execute(&mut *tx)
            .await?;
    }
    scoped(
        &ctx,
        "DELETE FROM reservation_tables WHERE tenant_id = :tenant AND reservation_id = ?",
    )?
    .bind(id)
    .execute(&mut *tx)
    .await?;
    scoped(
        &ctx,
        "DELETE FROM reservations WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let ev = changed(
        &s,
        &mut tx,
        &ctx,
        p,
        EventType::ReservationChanged,
        json!({"reservation_id": id, "action": status}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::ok(json!({})))
}

// ───────────────────────── Mesas físicas ─────────────────────────

pub async fn available_tables(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = hostess(&r)?;
    let (Some(date), Some(time)) = (r.str("date"), r.str("time")) else {
        return Ok(Reply::raw(200, json!([])));
    };
    let tz = branch_tz(&s, &ctx).await?;
    let d = NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .map_err(|_| AppError::bad_request("Fecha inválida."))?;
    let t = NaiveTime::parse_from_str(&time, "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(&time, "%H:%M:%S"))
        .map_err(|_| AppError::bad_request("Hora inválida."))?;
    let today = chrono::Utc::now().with_timezone(&tz).date_naive();
    let rows = if d == today {
        scoped(&ctx,
            "SELECT t.id, t.table_name FROM tables t WHERE t.tenant_id = :tenant AND t.branch_id = :branch \
             AND t.id NOT IN (SELECT rt.table_id FROM reservation_tables rt JOIN reservations r ON rt.reservation_id = r.id AND r.tenant_id = :tenant \
                              WHERE rt.tenant_id = :tenant AND r.reservation_date = ? AND r.reservation_time = ?) \
             AND (t.status = 'disponible' OR (t.status = 'ocupado' AND ADDTIME(t.status_changed_at, '06:00:00') <= ?))")?
            .bind(d).bind(t).bind(NaiveDateTime::new(d, t)).fetch_json(s.db.pool()).await?
    } else {
        scoped(&ctx,
            "SELECT t.id, t.table_name FROM tables t WHERE t.tenant_id = :tenant AND t.branch_id = :branch \
             AND t.id NOT IN (SELECT rt.table_id FROM reservation_tables rt JOIN reservations r ON rt.reservation_id = r.id AND r.tenant_id = :tenant \
                              WHERE rt.tenant_id = :tenant AND r.reservation_date = ? AND r.reservation_time = ?)")?
            .bind(d).bind(t).fetch_json(s.db.pool()).await?
    };
    Ok(Reply::raw(200, Value::Array(rows)))
}

pub async fn current_available(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = hostess(&r)?;
    let rows = scoped(&ctx, "SELECT id, table_name FROM tables WHERE tenant_id = :tenant AND branch_id = :branch AND status = 'disponible' ORDER BY table_name")?
        .fetch_json(s.db.pool()).await?;
    Ok(Reply::ok(json!({"tables": rows})))
}

pub async fn table_status(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::TablesRead)?;
    let ctx = TenantCtx::from_principal(p);
    let rows = scoped(&ctx, "SELECT id, table_name, status FROM tables WHERE tenant_id = :tenant AND branch_id = :branch ORDER BY table_name")?
        .fetch_json(s.db.pool()).await?;
    Ok(Reply::raw(200, Value::Array(rows)))
}

pub async fn toggle_table(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = hostess(&r)?;
    let Some(id) = r.int("table_id").filter(|i| *i > 0) else {
        return Ok(Reply::raw(
            200,
            json!({"success": false, "message": "ID de mesa inválido."}),
        ));
    };
    let mut tx = s.db.begin().await?;
    let cur = scoped(
        &ctx,
        "SELECT status FROM tables WHERE tenant_id = :tenant AND id = ? FOR UPDATE",
    )?
    .bind(id)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("La mesa no fue encontrada."))?;
    let new = if cur["status"].as_str() == Some("disponible") {
        "ocupado"
    } else {
        "disponible"
    };
    scoped(&ctx, "UPDATE tables SET status = ?, status_changed_at = NOW() WHERE tenant_id = :tenant AND id = ?")?
        .bind(new).bind(id).execute(&mut *tx).await?;
    let ev = changed(
        &s,
        &mut tx,
        &ctx,
        p,
        EventType::ReservationChanged,
        json!({"table_id": id, "status": new}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::ok(json!({"new_status": new})))
}

/// Libera mesas físicas ocupadas por más de 6 h (antes un "cron" PHP que exigía sesión y no corría).
pub async fn cleanup_tables(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = hostess(&r)?;
    let (n, _) = scoped(&ctx,
        "UPDATE tables SET status = 'disponible', status_changed_at = NULL \
         WHERE tenant_id = :tenant AND status = 'ocupado' AND status_changed_at <= NOW() - INTERVAL 6 HOUR")?
        .execute(s.db.pool()).await?;
    Ok(Reply::ok(json!({"released": n})))
}

// ───────────────────────── Lista de espera ─────────────────────────

pub async fn waitlist(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (_, ctx) = hostess(&r)?;
    let rows = scoped(&ctx,
        "SELECT id, customer_name, number_of_people, customer_phone, created_at FROM waiting_list WHERE tenant_id = :tenant AND branch_id = :branch ORDER BY created_at ASC")?
        .fetch_json(s.db.pool()).await?;
    Ok(Reply::raw(200, Value::Array(rows)))
}

pub async fn add_waitlist(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = hostess(&r)?;
    let name = r
        .str("customer_name")
        .unwrap_or_default()
        .trim()
        .to_string();
    let people = r.str("number_of_people").unwrap_or_default();
    let phone = r
        .str("customer_phone")
        .unwrap_or_default()
        .trim()
        .to_string();
    if !valid_name(&name) {
        return Err(AppError::bad_request(
            "El nombre del cliente solo puede contener letras y espacios.",
        ));
    }
    let people = valid_people(&people).ok_or_else(|| {
        AppError::bad_request("El número de personas debe ser un número entre 1 y 99.")
    })?;
    if !valid_phone(&phone) {
        return Err(AppError::bad_request(
            "El teléfono solo puede contener números y un máximo de 10 dígitos.",
        ));
    }
    let mut tx = s.db.begin().await?;
    let (_, id) = scoped(&ctx, "INSERT INTO waiting_list (tenant_id, branch_id, customer_name, number_of_people, customer_phone) VALUES (:tenant, :branch, ?, ?, ?)")?
        .bind(name.as_str()).bind(people).bind(phone.as_str()).execute(&mut *tx).await?;
    let ev = changed(
        &s,
        &mut tx,
        &ctx,
        p,
        EventType::WaitlistChanged,
        json!({"id": id, "action": "added"}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::ok(json!({"id": id})))
}

async fn take_from_waitlist(
    tx: &mut kl_db::MySqlConnection,
    ctx: &TenantCtx,
    id: i64,
) -> Result<Value> {
    scoped(
        ctx,
        "SELECT * FROM waiting_list WHERE tenant_id = :tenant AND id = ? FOR UPDATE",
    )?
    .bind(id)
    .fetch_one_json(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("Cliente no encontrado en la lista de espera."))
}

pub async fn archive_waitlist(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = hostess(&r)?;
    let id = r.int("id").filter(|i| *i > 0);
    let status = r.str("status").unwrap_or_default();
    let (Some(id), true) = (id, ["seated", "cancelled"].contains(&status.as_str())) else {
        return Err(AppError::bad_request("ID de cliente o estado inválido."));
    };
    let mut tx = s.db.begin().await?;
    let c = take_from_waitlist(&mut tx, &ctx, id).await?;
    scoped(&ctx,
        "INSERT INTO waiting_list_history (tenant_id, branch_id, original_id, customer_name, number_of_people, customer_phone, created_at, status) \
         VALUES (:tenant, :branch, ?, ?, ?, ?, ?, ?)")?
        .bind(id).bind(c["customer_name"].as_str().unwrap_or_default()).bind(c["number_of_people"].as_i64())
        .bind(c["customer_phone"].as_str().map(str::to_string)).bind(c["created_at"].as_str().map(str::to_string)).bind(status.as_str())
        .execute(&mut *tx).await?;
    scoped(
        &ctx,
        "DELETE FROM waiting_list WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let ev = changed(
        &s,
        &mut tx,
        &ctx,
        p,
        EventType::WaitlistChanged,
        json!({"id": id, "action": status}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::message("Cliente archivado correctamente."))
}

pub async fn seat_client(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let (p, ctx) = hostess(&r)?;
    let id = r.int("client_id").filter(|i| *i > 0);
    let tables = ids(r.field("table_ids"));
    let (Some(id), false) = (id, tables.is_empty()) else {
        return Err(AppError::bad_request("Faltan datos requeridos."));
    };
    let mut tx = s.db.begin().await?;
    let c = take_from_waitlist(&mut tx, &ctx, id)
        .await
        .map_err(|_| AppError::not_found("Cliente no encontrado."))?;
    let q = ScopedQuery::new_with_in_list(
        &ctx,
        "SELECT table_name FROM tables WHERE tenant_id = :tenant AND id IN ({in}) FOR UPDATE",
        tables.len(),
    )?;
    let names: Vec<String> = tables
        .iter()
        .fold(q, |q, i| q.bind(*i))
        .fetch_json(&mut *tx)
        .await?
        .iter()
        .filter_map(|r| r["table_name"].as_str().map(str::to_string))
        .collect();
    if names.len() != tables.len() {
        return Err(AppError::bad_request("Alguna mesa no existe."));
    }
    scoped(&ctx,
        "INSERT INTO waiting_list_history (tenant_id, branch_id, original_id, customer_name, number_of_people, customer_phone, created_at, status, tables_assigned) \
         VALUES (:tenant, :branch, ?, ?, ?, ?, ?, 'seated', ?)")?
        .bind(id).bind(c["customer_name"].as_str().unwrap_or_default()).bind(c["number_of_people"].as_i64())
        .bind(c["customer_phone"].as_str().map(str::to_string)).bind(c["created_at"].as_str().map(str::to_string)).bind(names.join(", "))
        .execute(&mut *tx).await?;
    let q = ScopedQuery::new_with_in_list(
        &ctx,
        "UPDATE tables SET status = 'ocupado', status_changed_at = NOW() WHERE tenant_id = :tenant AND id IN ({in})",
        tables.len(),
    )?;
    tables
        .iter()
        .fold(q, |q, i| q.bind(*i))
        .execute(&mut *tx)
        .await?;
    scoped(
        &ctx,
        "DELETE FROM waiting_list WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let ev = changed(
        &s,
        &mut tx,
        &ctx,
        p,
        EventType::WaitlistChanged,
        json!({"id": id, "action": "seated", "tables": names}),
    )
    .await?;
    kl_db::commit(tx).await?;
    s.events.flush(&s.db, &ctx, &[ev]).await;
    Ok(Reply::message("Cliente sentado con éxito."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn names_people_phone() {
        assert!(valid_name("María José Peña"));
        assert!(!valid_name("Robert'); DROP TABLE x;--"));
        assert!(!valid_name("   "));
        assert_eq!(valid_people("4"), Some(4));
        assert_eq!(valid_people("0"), None);
        assert_eq!(valid_people("100"), None);
        assert!(
            valid_phone("")
                && valid_phone("6641234567")
                && !valid_phone("66412345678")
                && !valid_phone("+52")
        );
    }

    #[test]
    fn slot_validation_in_branch_timezone() {
        let tz = chrono_tz::America::Mexico_City; // UTC-6
        // 2026-12-01 15:00 UTC = 09:00 en CDMX
        let now = chrono::Utc.with_ymd_and_hms(2026, 12, 1, 15, 0, 0).unwrap();
        assert!(
            validate_slot("2026-12-01", "08:30", tz, now).is_err(),
            "08:30 local ya pasó"
        );
        assert!(validate_slot("2026-12-01", "10:00", tz, now).is_ok());
        assert_eq!(
            validate_slot("2026-12-02", "23:00", tz, now)
                .unwrap_err()
                .message,
            "Las reservaciones son solo de 8:00 AM a 10:00 PM."
        );
        assert!(validate_slot("2026-13-02", "10:00", tz, now).is_err());
        assert!(validate_slot("2026-12-02", "10:00:00", tz, now).is_ok());
    }
}
