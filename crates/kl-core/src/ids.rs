use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

/// Identificador de tenant (restaurante / cuenta del SaaS).
///
/// Solo puede construirse a partir de un UUID válido. El tenant de plataforma
/// (superadministración) es el UUID nulo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(transparent)]
pub struct TenantId(Uuid);

impl TenantId {
    pub const PLATFORM: TenantId = TenantId(Uuid::nil());

    pub fn new(id: Uuid) -> Self {
        Self(id)
    }

    pub fn generate() -> Self {
        Self(Uuid::new_v4())
    }

    pub fn as_uuid(&self) -> Uuid {
        self.0
    }

    pub fn is_platform(&self) -> bool {
        self.0.is_nil()
    }

    /// Representación canónica (36 caracteres, minúsculas) usada en `CHAR(36)`.
    pub fn as_db(&self) -> String {
        self.0.hyphenated().to_string()
    }
}

impl fmt::Display for TenantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

impl FromStr for TenantId {
    type Err = crate::AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s)
            .map(TenantId)
            .map_err(|_| crate::AppError::bad_request("tenant_id inválido"))
    }
}

/// Sucursal dentro de un tenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(transparent)]
pub struct BranchId(pub i32);

impl fmt::Display for BranchId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Usuario de operación (id de la tabla `users`, compatible con el PHP).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(transparent)]
pub struct UserId(pub i64);

impl fmt::Display for UserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tenant_roundtrip() {
        let t = TenantId::generate();
        let parsed: TenantId = t.to_string().parse().unwrap();
        assert_eq!(t, parsed);
        assert_eq!(t.as_db().len(), 36);
    }

    #[test]
    fn tenant_invalid() {
        assert!("no-es-uuid".parse::<TenantId>().is_err());
    }

    #[test]
    fn platform_tenant() {
        assert!(TenantId::PLATFORM.is_platform());
        assert!(!TenantId::generate().is_platform());
    }
}
