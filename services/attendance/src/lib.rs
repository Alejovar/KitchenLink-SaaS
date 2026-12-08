//! Servicio `attendance` (checador).
//!
//! Cambios de seguridad respecto al PHP:
//! - `record_attendance.php` era público y aceptaba cualquier `user_id` en modo FACIAL: se podía
//!   checar por otra persona. Ahora el registro facial solo ocurre tras identificar el rostro EN EL
//!   SERVIDOR (`/v1/attendance/face/match`); el alias legado con `user_id` se rechaza.
//! - La tablet del checador opera con una sesión del restaurante (autenticada); el tenant y la
//!   sucursal salen de esa sesión, nunca del cliente.
//! - `get_attendance.php` mostraba registros de cualquier empleado: ahora solo el gerente ve todos;
//!   los demás, los propios.
//! - Enrolamiento facial con consentimiento explícito y versión del aviso de privacidad.

pub mod kiosk;

use chrono_tz::Tz;
use kl_authz::{Permission, Principal};
use kl_biometric::store::FaceStore;
use kl_biometric::{Descriptor, MatchResult};
use kl_core::{AppError, Result, Role};
use kl_db::{Db, TenantCtx, scoped};
use kl_http::{Reply, Req, Router, opts};
use serde_json::json;
use std::sync::Arc;

pub struct AppState {
    pub db: Db,
    pub faces: FaceStore,
    /// Checador sin sesión (manual y modo kiosco). `None` en pruebas que no lo usan.
    pub kiosk: Option<kiosk::KioskDeps>,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new("attendance", state)
        .post(
            "/v1/attendance/record",
            opts()
                .alias("/src/api/attendance/record_attendance.php")
                .alias("/src/attendance/record_attendance.php"),
            record_manual,
        )
        .post("/v1/attendance/face/match", opts(), record_face)
        // Checador de la pantalla de login (sin sesión de usuario). Ver `kiosk`.
        .post(
            "/v1/attendance/kiosk/record",
            opts().public(),
            kiosk::record_manual,
        )
        .post("/v1/attendance/kiosk/face", opts().public(), kiosk::face)
        .get(
            "/v1/attendance/kiosk/status",
            opts().public(),
            kiosk::status,
        )
        .post(
            "/v1/attendance/kiosk/deactivate",
            opts().public(),
            kiosk::deactivate,
        )
        .post("/v1/attendance/kiosk/activate", opts(), kiosk::activate)
        .post("/v1/attendance/kiosk/revoke-all", opts(), kiosk::revoke_all)
        .get(
            "/v1/attendance",
            opts()
                .alias("/src/api/attendance/get_attendance.php")
                .alias("/src/attendance/get_attendance.php"),
            list,
        )
        .get(
            "/v1/attendance/employees",
            opts()
                .alias("/src/api/attendance/get_employees_list.php")
                .alias("/src/attendance/get_employees_list.php"),
            employees,
        )
        .post("/v1/attendance/face/enroll", opts(), enroll)
        .post(
            "/v1/attendance/face/legacy",
            opts()
                .alias("/src/api/manager/users/save_face.php")
                .legacy_errors_200(),
            legacy_save_face,
        )
        .delete("/v1/attendance/face/{user_id}", opts(), delete_face)
        .get("/v1/attendance/health", opts().public(), |_, _| async {
            Ok(Reply::message("ok"))
        })
}

pub const NOTICE_VERSION_DRAFT: &str = "v0-draft";

async fn branch_tz(db: &Db, ctx: &TenantCtx) -> Result<Tz> {
    let tz = scoped(
        ctx,
        "SELECT timezone FROM branches WHERE tenant_id = :tenant AND branch_id = :branch",
    )?
    .fetch_one_json(db.pool())
    .await?
    .and_then(|r| r["timezone"].as_str().map(str::to_string))
    .unwrap_or_else(|| "America/Mexico_City".into());
    Ok(tz.parse().unwrap_or(chrono_tz::America::Mexico_City))
}

/// Regla ENTRADA/SALIDA (pura): no dos entradas seguidas ni salida sin entrada.
pub fn check_sequence(last: Option<&str>, new: &str) -> Result<()> {
    match (new, last) {
        ("ENTRADA", Some("ENTRADA")) => Err(AppError::conflict(
            "ALREADY_IN",
            "Ya tienes una ENTRADA activa. Debes registrar SALIDA antes de volver a checar entrada.",
        )),
        ("SALIDA", l) if l != Some("ENTRADA") => Err(AppError::conflict(
            "NOT_IN",
            "No puedes registrar SALIDA sin una ENTRADA previa activa.",
        )),
        ("ENTRADA" | "SALIDA", _) => Ok(()),
        _ => Err(AppError::bad_request("Tipo inválido (ENTRADA o SALIDA)")),
    }
}

async fn record(
    s: &AppState,
    ctx: &TenantCtx,
    user_id: i64,
    user_name: &str,
    kind: &str,
    method: &str,
    comment: &str,
) -> Result<Reply> {
    let tz = branch_tz(&s.db, ctx).await?;
    let now = chrono::Utc::now().with_timezone(&tz).naive_local();
    let mut tx = s.db.begin().await?;
    // Serializa por empleado: bloquea su fila de usuario.
    scoped(
        ctx,
        "SELECT id FROM users WHERE tenant_id = :tenant AND id = ? FOR UPDATE",
    )?
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;
    let last = scoped(ctx,
        "SELECT type, timestamp FROM attendance_records WHERE tenant_id = :tenant AND user_id = ? ORDER BY timestamp DESC, id DESC LIMIT 1")?
        .bind(user_id).fetch_one_json(&mut *tx).await?;
    let last_type = last
        .as_ref()
        .and_then(|l| l["type"].as_str().map(str::to_string));
    check_sequence(last_type.as_deref(), kind)?;
    let comment: String = comment.trim().chars().take(60).collect();
    let (_, id) = scoped(ctx,
        "INSERT INTO attendance_records (tenant_id, branch_id, user_id, type, method, comment, timestamp) VALUES (:tenant, :branch, ?, ?, ?, ?, ?)")?
        .bind(user_id).bind(kind).bind(method).bind(comment.as_str()).bind(now).execute(&mut *tx).await?;
    kl_db::commit(tx).await?;
    let ts = now.format("%Y-%m-%d %H:%M:%S").to_string();
    let entry = if kind == "SALIDA" {
        last.and_then(|l| l["timestamp"].as_str().map(str::to_string))
    } else {
        Some(ts.clone())
    };
    Ok(Reply::ok(json!({
        "record_id": id, "id": id, "user_id": user_id, "user_name": user_name, "type": kind, "method": method,
        "timestamp": ts, "entry_timestamp": entry, "exit_timestamp": if kind == "SALIDA" { Some(ts.clone()) } else { None },
        "comment": comment,
    })))
}

fn kind(r: &Req) -> String {
    r.str("type")
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase()
}

/// Registro manual (usuario + contraseña) desde la tablet del checador.
pub async fn record_manual(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = TenantCtx::from_principal(p);
    let method = r
        .str("method")
        .unwrap_or_else(|| "FACIAL".into())
        .to_ascii_uppercase();
    if method != "MANUAL" {
        return Err(AppError::forbidden(
            "El registro facial se hace con /v1/attendance/face/match (identificación en servidor).",
        ));
    }
    let username = r.str("username").unwrap_or_default();
    let password = r.str("password").unwrap_or_default();
    if username.trim().is_empty() || password.is_empty() {
        return Err(AppError::bad_request("Usuario y contraseña requeridos"));
    }
    let row = scoped(
        &ctx,
        "SELECT id, password, name, status FROM users WHERE tenant_id = :tenant AND user = ?",
    )?
    .bind(username.trim())
    .fetch_one_json(s.db.pool())
    .await?;
    let ok = match &row {
        Some(u) => {
            let h = u["password"].as_str().unwrap_or_default().to_string();
            tokio::task::spawn_blocking(move || bcrypt::verify(password, &h).unwrap_or(false))
                .await
                .map_err(|e| AppError::internal(e.to_string()))?
        }
        None => false,
    };
    let Some(u) = row.filter(|_| ok) else {
        return Err(AppError::unauthorized("Usuario o contraseña incorrectos."));
    };
    if u["status"].as_str() != Some("ACTIVO") {
        return Err(AppError::forbidden("Cuenta desactivada"));
    }
    record(
        &s,
        &ctx,
        u["id"].as_i64().unwrap_or(0),
        u["name"].as_str().unwrap_or_default(),
        &kind(&r),
        "MANUAL",
        &r.str("comment").unwrap_or_default(),
    )
    .await
}

/// Registro facial: identificación en servidor contra plantillas cifradas.
pub async fn record_face(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    if !p.plan.limits().facial_attendance {
        return Err(AppError::plan_limit(
            "Tu plan no incluye reconocimiento facial.",
        ));
    }
    let ctx = TenantCtx::from_principal(p);
    let probe = frames(&r)?;
    identify_and_record(
        &s,
        &ctx,
        &probe,
        &kind(&r),
        &r.str("comment").unwrap_or_default(),
    )
    .await
}

/// Cuadros del intento: `descriptors` (varios, votación) o `descriptor` (uno).
pub(crate) fn frames(r: &Req) -> Result<Vec<Descriptor>> {
    Descriptor::many_from_request(
        r.field("descriptors"),
        r.field("descriptor"),
        kl_biometric::MAX_FRAMES,
    )
}

/// Identifica el rostro contra las plantillas del tenant/sucursal de `ctx` y registra.
async fn identify_and_record(
    s: &AppState,
    ctx: &TenantCtx,
    probe: &[Descriptor],
    kind: &str,
    comment: &str,
) -> Result<Reply> {
    let user_id = match s.faces.identify_frames(ctx, probe).await? {
        MatchResult::Match { user_id, .. } => user_id,
        MatchResult::Ambiguous => {
            return Err(AppError::unauthorized(
                "No se pudo distinguir el rostro. Usa registro manual.",
            ));
        }
        MatchResult::NoMatch => return Err(AppError::unauthorized("Rostro no reconocido.")),
    };
    let name = scoped(
        ctx,
        "SELECT name FROM users WHERE tenant_id = :tenant AND id = ?",
    )?
    .bind(user_id)
    .fetch_one_json(s.db.pool())
    .await?
    .and_then(|u| u["name"].as_str().map(str::to_string))
    .unwrap_or_default();
    record(s, ctx, user_id, &name, kind, "FACIAL", comment).await
}

pub async fn list(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = TenantCtx::from_principal(p);
    let tz = branch_tz(&s.db, &ctx).await?;
    let today = chrono::Utc::now().with_timezone(&tz).date_naive();
    let parse = |k: &str| {
        r.str(k)
            .filter(|v| !v.trim().is_empty())
            .map(|v| chrono::NaiveDate::parse_from_str(v.trim(), "%Y-%m-%d"))
    };
    let from = parse("date_from")
        .transpose()
        .map_err(|_| AppError::bad_request("Fecha inválida."))?
        .unwrap_or_else(|| today.with_day0(0).unwrap_or(today));
    let to = parse("date_to")
        .transpose()
        .map_err(|_| AppError::bad_request("Fecha inválida."))?
        .unwrap_or(today);
    // Gerente: cualquiera (o filtro por user_id). Resto: solo sus propios registros.
    let user_filter = if p.can(Permission::AttendanceView) {
        r.int("user_id").filter(|u| *u > 0)
    } else {
        Some(p.user_id.0)
    };
    let end = to.succ_opt().unwrap_or(to);
    let rows = match user_filter {
        Some(uid) => scoped(&ctx,
            "SELECT ar.id, ar.user_id, u.name AS user_name, u.user AS username, r.rol_name, ar.type, ar.method, ar.timestamp, ar.comment \
             FROM attendance_records ar JOIN users u ON u.id = ar.user_id AND u.tenant_id = :tenant LEFT JOIN roles r ON r.id = u.rol_id \
             WHERE ar.tenant_id = :tenant AND ar.timestamp >= ? AND ar.timestamp < ? AND ar.user_id = ? ORDER BY ar.timestamp DESC")?
            .bind(from).bind(end).bind(uid).fetch_json(s.db.pool()).await?,
        None => scoped(&ctx,
            "SELECT ar.id, ar.user_id, u.name AS user_name, u.user AS username, r.rol_name, ar.type, ar.method, ar.timestamp, ar.comment \
             FROM attendance_records ar JOIN users u ON u.id = ar.user_id AND u.tenant_id = :tenant LEFT JOIN roles r ON r.id = u.rol_id \
             WHERE ar.tenant_id = :tenant AND ar.timestamp >= ? AND ar.timestamp < ? ORDER BY ar.timestamp DESC")?
            .bind(from).bind(end).fetch_json(s.db.pool()).await?,
    };
    Ok(Reply::ok(json!({"records": rows})))
}

trait Day0 {
    fn with_day0(self, d: u32) -> Option<chrono::NaiveDate>;
}
impl Day0 for chrono::NaiveDate {
    fn with_day0(self, d: u32) -> Option<chrono::NaiveDate> {
        use chrono::Datelike;
        self.with_day(d + 1)
    }
}

fn manager_only(p: &Principal) -> Result<()> {
    p.require(Permission::AttendanceView)
        .map_err(|_| AppError::forbidden("No autorizado"))
}

pub async fn employees(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    manager_only(p)?;
    let ctx = TenantCtx::from_principal(p);
    let rows = scoped(&ctx,
        "SELECT u.id, u.name, u.user, r.rol_name, \
                EXISTS(SELECT 1 FROM face_templates f WHERE f.tenant_id = :tenant AND f.user_id = u.id) AS has_face \
         FROM users u LEFT JOIN roles r ON r.id = u.rol_id WHERE u.tenant_id = :tenant AND u.status = 'ACTIVO' ORDER BY u.name ASC")?
        .fetch_json(s.db.pool()).await?;
    Ok(Reply::ok(json!({"employees": rows})))
}

pub async fn enroll(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    p.require(Permission::FaceEnroll)?;
    if !p.plan.limits().facial_attendance {
        return Err(AppError::plan_limit(
            "Tu plan no incluye reconocimiento facial.",
        ));
    }
    let ctx = TenantCtx::from_principal(p);
    let user_id = r
        .int("user_id")
        .filter(|u| *u > 0)
        .ok_or_else(|| AppError::bad_request("ID de usuario inválido"))?;
    let consent = r.field("consent");
    let accepted = consent
        .and_then(|c| c["accepted"].as_bool())
        .unwrap_or(false);
    let notice = consent
        .and_then(|c| c["notice_version"].as_str())
        .unwrap_or("")
        .to_string();
    if !accepted || notice.is_empty() || notice.len() > 32 {
        return Err(AppError::bad_request(
            "Se requiere el consentimiento expreso del empleado (aviso de privacidad).",
        ));
    }
    let samples = Descriptor::many_from_request(
        r.field("descriptors"),
        r.field("descriptor"),
        kl_biometric::MAX_SAMPLES,
    )?;
    s.faces
        .enroll(&ctx, user_id, &samples, &notice, p.user_id.0)
        .await?;
    Ok(Reply::ok(json!({
        "message": "Rostro registrado correctamente", "samples": samples.len(),
    })))
}

pub async fn delete_face(s: Arc<AppState>, r: Req) -> Result<Reply> {
    let p = r.principal()?;
    let ctx = TenantCtx::from_principal(p);
    let user_id = r
        .int("user_id")
        .filter(|u| *u > 0)
        .ok_or_else(|| AppError::bad_request("ID de usuario inválido"))?;
    // El gerente o el propio empleado (derecho de cancelación).
    if !(p.can(Permission::FaceEnroll) || p.user_id.0 == user_id) {
        return Err(AppError::forbidden("No autorizado"));
    }
    s.faces.delete(&ctx, user_id, p.user_id.0).await?;
    Ok(Reply::message("Rostro eliminado correctamente"))
}

/// Alias de `manager/users/save_face.php`: `descriptor: null` borra; con descriptor exige
/// consentimiento (el JS anterior no lo enviaba: el frontend nuevo usa /face/enroll).
pub async fn legacy_save_face(s: Arc<AppState>, r: Req) -> Result<Reply> {
    if r.field("descriptor").is_none() {
        return delete_face(s, r).await;
    }
    if r.field("consent").is_none() {
        return Err(AppError::bad_request(
            "Se requiere el consentimiento expreso del empleado (aviso de privacidad).",
        ));
    }
    enroll(s, r).await
}

/// Para pruebas: rol del principal.
pub fn is_manager(p: &Principal) -> bool {
    p.role == Role::Manager
}

#[cfg(test)]
mod tests {
    use super::check_sequence;

    #[test]
    fn entry_exit_sequence() {
        assert!(check_sequence(None, "ENTRADA").is_ok());
        assert!(check_sequence(Some("SALIDA"), "ENTRADA").is_ok());
        assert!(check_sequence(Some("ENTRADA"), "ENTRADA").is_err());
        assert!(check_sequence(Some("ENTRADA"), "SALIDA").is_ok());
        assert!(check_sequence(None, "SALIDA").is_err());
        assert!(check_sequence(Some("SALIDA"), "SALIDA").is_err());
        assert_eq!(
            check_sequence(None, "COMIDA").unwrap_err().http_status(),
            400
        );
    }
}
