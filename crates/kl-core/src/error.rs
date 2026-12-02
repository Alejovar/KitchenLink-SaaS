use serde::Serialize;
use std::fmt;

/// Clase de error; determina el código HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorKind {
    BadRequest,
    Unauthorized,
    SessionRevoked,
    Forbidden,
    NotFound,
    Conflict,
    /// Recurso que existía y ya no (p. ej. mesa cerrada por caja). PHP usaba 410.
    Gone,
    /// Regla de negocio que bloquea la operación (turno cerrado, precuenta pedida).
    Blocked,
    /// Se excedió un límite del plan del tenant.
    PlanLimit,
    /// Tenant suspendido o dado de baja.
    TenantInactive,
    TooManyRequests,
    Internal,
}

impl ErrorKind {
    pub fn http_status(self) -> u16 {
        match self {
            ErrorKind::BadRequest => 400,
            ErrorKind::Unauthorized | ErrorKind::SessionRevoked => 401,
            ErrorKind::PlanLimit => 402,
            ErrorKind::Forbidden | ErrorKind::Blocked | ErrorKind::TenantInactive => 403,
            ErrorKind::NotFound => 404,
            ErrorKind::Conflict => 409,
            ErrorKind::Gone => 410,
            ErrorKind::TooManyRequests => 429,
            ErrorKind::Internal => 500,
        }
    }
}

/// Error de aplicación con mensaje apto para el usuario final (en español, como el PHP)
/// y un código estable para el frontend.
#[derive(Debug, Clone)]
pub struct AppError {
    pub kind: ErrorKind,
    pub code: &'static str,
    pub message: String,
    /// Detalle interno: se registra en logs, nunca se envía al cliente.
    pub internal: Option<String>,
}

pub type Result<T, E = AppError> = std::result::Result<T, E>;

impl AppError {
    pub fn new(kind: ErrorKind, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            code,
            message: message.into(),
            internal: None,
        }
    }

    pub fn with_internal(mut self, detail: impl Into<String>) -> Self {
        self.internal = Some(detail.into());
        self
    }

    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::BadRequest, "BAD_REQUEST", msg)
    }
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unauthorized, "UNAUTHORIZED", msg)
    }
    pub fn session_revoked() -> Self {
        Self::new(
            ErrorKind::SessionRevoked,
            "SESSION_REVOKED",
            "Sesion expirada o no valida.",
        )
    }
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Forbidden, "FORBIDDEN", msg)
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotFound, "NOT_FOUND", msg)
    }
    pub fn conflict(code: &'static str, msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Conflict, code, msg)
    }
    pub fn gone(code: &'static str, msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Gone, code, msg)
    }
    pub fn blocked(code: &'static str, msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Blocked, code, msg)
    }
    pub fn plan_limit(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::PlanLimit, "PLAN_LIMIT", msg)
    }
    pub fn tenant_inactive() -> Self {
        Self::new(
            ErrorKind::TenantInactive,
            "TENANT_INACTIVE",
            "La cuenta del restaurante no está activa.",
        )
    }
    pub fn too_many_requests() -> Self {
        Self::new(
            ErrorKind::TooManyRequests,
            "RATE_LIMITED",
            "Demasiadas solicitudes, intenta de nuevo en unos segundos.",
        )
    }
    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(
            ErrorKind::Internal,
            "INTERNAL",
            "Error interno del servidor.",
        )
        .with_internal(detail)
    }

    /// Errores frecuentes del dominio (mensajes idénticos al PHP para contratos de oro).
    pub fn shift_closed() -> Self {
        Self::blocked("SHIFT_CLOSED", "El turno de caja está cerrado.")
    }

    pub fn http_status(&self) -> u16 {
        self.kind.http_status()
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}): {}",
            self.code,
            self.kind.http_status(),
            self.message
        )?;
        if let Some(i) = &self.internal {
            write!(f, " [{i}]")?;
        }
        Ok(())
    }
}

impl std::error::Error for AppError {}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        AppError::bad_request("JSON inválido.").with_internal(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_mapping() {
        assert_eq!(AppError::shift_closed().http_status(), 403);
        assert_eq!(AppError::gone("TABLE_CLOSED", "x").http_status(), 410);
        assert_eq!(AppError::session_revoked().http_status(), 401);
        assert_eq!(AppError::plan_limit("x").http_status(), 402);
    }

    #[test]
    fn internal_detail_not_in_message() {
        let e = AppError::internal("password=secret");
        assert!(!e.message.contains("secret"));
    }
}
