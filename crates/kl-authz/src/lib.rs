//! Autorización: quién es el usuario (`Principal`), qué puede hacer (`Permission`)
//! y sobre qué filas (RLS).
//!
//! El `Principal` solo se construye a partir del contexto que inyecta el Lambda
//! authorizer (claims ya verificados). Ningún handler debe confiar en tenant/rol
//! enviados en el cuerpo de la petición.

use kl_core::{AppError, BranchId, Plan, PreparationArea, Result, Role, TenantId, UserId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Usuario autenticado y su contexto de tenant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Principal {
    pub tenant_id: TenantId,
    pub branch_id: BranchId,
    pub user_id: UserId,
    pub role: Role,
    pub session_version: i64,
    pub plan: Plan,
    pub cell: String,
    pub name: String,
}

/// Claves del contexto que devuelve el authorizer (CONVENTIONS §4).
pub mod ctx_keys {
    pub const TENANT_ID: &str = "tenant_id";
    pub const BRANCH_ID: &str = "branch_id";
    pub const USER_ID: &str = "user_id";
    pub const ROLE: &str = "role";
    pub const ROLE_ID: &str = "role_id";
    pub const SESSION_VERSION: &str = "session_version";
    pub const CELL: &str = "cell";
    pub const PLAN: &str = "plan";
    pub const NAME: &str = "name";
}

impl Principal {
    /// Construye el principal desde el contexto del authorizer (valores string o número).
    pub fn from_authorizer_context(ctx: &HashMap<String, serde_json::Value>) -> Result<Self> {
        fn get_str(ctx: &HashMap<String, serde_json::Value>, k: &str) -> Option<String> {
            ctx.get(k).and_then(|v| match v {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Number(n) => Some(n.to_string()),
                serde_json::Value::Bool(b) => Some(b.to_string()),
                _ => None,
            })
        }
        let missing = |k: &str| {
            AppError::unauthorized("Sesion expirada o no valida.")
                .with_internal(format!("falta {k} en contexto"))
        };
        let tenant_id: TenantId = get_str(ctx, ctx_keys::TENANT_ID)
            .ok_or_else(|| missing("tenant_id"))?
            .parse()?;
        let branch_id = get_str(ctx, ctx_keys::BRANCH_ID)
            .and_then(|s| s.parse::<i32>().ok())
            .map(BranchId)
            .ok_or_else(|| missing("branch_id"))?;
        let user_id = get_str(ctx, ctx_keys::USER_ID)
            .and_then(|s| s.parse::<i64>().ok())
            .map(UserId)
            .ok_or_else(|| missing("user_id"))?;
        let role: Role = get_str(ctx, ctx_keys::ROLE)
            .ok_or_else(|| missing("role"))?
            .parse()?;
        let session_version = get_str(ctx, ctx_keys::SESSION_VERSION)
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let plan: Plan = get_str(ctx, ctx_keys::PLAN)
            .unwrap_or_else(|| "trial".into())
            .parse()?;
        let cell = get_str(ctx, ctx_keys::CELL).unwrap_or_else(|| "c1".into());
        let name = get_str(ctx, ctx_keys::NAME).unwrap_or_default();

        // Coherencia: superadmin solo en tenant de plataforma, y viceversa.
        if (role == Role::SuperAdmin) != tenant_id.is_platform() {
            return Err(
                AppError::forbidden("Acceso denegado.").with_internal("rol/tenant incoherente")
            );
        }
        Ok(Self {
            tenant_id,
            branch_id,
            user_id,
            role,
            session_version,
            plan,
            cell,
            name,
        })
    }

    /// Exporta el principal como contexto (lo usa el authorizer al responder).
    pub fn to_authorizer_context(&self) -> HashMap<String, serde_json::Value> {
        use serde_json::Value as V;
        let mut m = HashMap::new();
        m.insert(
            ctx_keys::TENANT_ID.into(),
            V::String(self.tenant_id.to_string()),
        );
        m.insert(
            ctx_keys::BRANCH_ID.into(),
            V::String(self.branch_id.0.to_string()),
        );
        m.insert(
            ctx_keys::USER_ID.into(),
            V::String(self.user_id.0.to_string()),
        );
        m.insert(ctx_keys::ROLE.into(), V::String(self.role.as_str().into()));
        m.insert(
            ctx_keys::ROLE_ID.into(),
            V::String(
                self.role
                    .legacy_id()
                    .map(|i| i.to_string())
                    .unwrap_or_default(),
            ),
        );
        m.insert(
            ctx_keys::SESSION_VERSION.into(),
            V::String(self.session_version.to_string()),
        );
        m.insert(ctx_keys::PLAN.into(), V::String(self.plan.as_str().into()));
        m.insert(ctx_keys::CELL.into(), V::String(self.cell.clone()));
        m.insert(ctx_keys::NAME.into(), V::String(self.name.clone()));
        m
    }

    pub fn can(&self, p: Permission) -> bool {
        role_has(self.role, p)
    }

    /// Falla con 403 si el rol no tiene el permiso.
    pub fn require(&self, p: Permission) -> Result<()> {
        if self.can(p) {
            Ok(())
        } else {
            Err(AppError::forbidden(p.denied_message())
                .with_internal(format!("rol {} sin permiso {:?}", self.role, p)))
        }
    }

    pub fn is_manager(&self) -> bool {
        self.role == Role::Manager
    }

    /// RLS de mesas: el mesero solo opera mesas asignadas a él. Gerente y caja operan todas.
    pub fn can_operate_table(&self, assigned_server_id: i64) -> bool {
        match self.role {
            Role::Manager | Role::Cashier => true,
            Role::Waiter => assigned_server_id == self.user_id.0,
            _ => false,
        }
    }

    pub fn require_table_access(&self, assigned_server_id: i64) -> Result<()> {
        if self.can_operate_table(assigned_server_id) {
            Ok(())
        } else {
            Err(AppError::forbidden(
                "No tienes permiso para operar esta mesa.",
            ))
        }
    }

    /// Filtro RLS para listados de mesas: `None` = todas, `Some(id)` = solo las del mesero.
    pub fn table_owner_filter(&self) -> Option<i64> {
        match self.role {
            Role::Manager | Role::Cashier | Role::Hostess => None,
            _ => Some(self.user_id.0),
        }
    }

    /// Área de producción que corresponde al rol (cocina/barra). El gerente puede elegir.
    pub fn station_area(&self, requested: Option<PreparationArea>) -> Result<PreparationArea> {
        match (self.role, requested) {
            (Role::Kitchen, None | Some(PreparationArea::Cocina)) => Ok(PreparationArea::Cocina),
            (Role::Bar, None | Some(PreparationArea::Barra)) => Ok(PreparationArea::Barra),
            (Role::Manager, Some(a)) => Ok(a),
            (Role::Manager, None) => Ok(PreparationArea::Cocina),
            _ => Err(AppError::forbidden("Acceso no autorizado.")),
        }
    }
}

/// Permisos de la aplicación. Cada endpoint declara el que necesita.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    MenuRead,
    TablesRead,
    TableOpen,
    TableLock,
    OrderSend,
    /// Mover/cancelar/cambiar mesero o mesa. El mesero lo hace con PIN de gerente (verify_manager).
    OrderAdvanced,
    PendingOrders,
    StationOperate,
    CashierOperate,
    ShiftManage,
    MenuManage,
    UsersManage,
    ReportsView,
    WasteManage,
    ReservationsManage,
    AttendanceView,
    FaceEnroll,
    BillingManage,
    AuditView,
    PlatformAdmin,
}

impl Permission {
    fn denied_message(self) -> &'static str {
        match self {
            Permission::OrderSend => {
                "Acceso denegado: solo meseros y gerentes pueden enviar órdenes."
            }
            Permission::StationOperate => "Acceso no autorizado.",
            _ => "Acceso denegado.",
        }
    }
}

/// Matriz rol → permisos. Documentada en docs/architecture/permisos.md.
pub fn role_has(role: Role, p: Permission) -> bool {
    use Permission::*;
    use Role::*;
    match role {
        SuperAdmin => matches!(p, PlatformAdmin | AuditView),
        Manager => !matches!(p, PlatformAdmin),
        Waiter => matches!(
            p,
            MenuRead
                | TablesRead
                | TableOpen
                | TableLock
                | OrderSend
                | OrderAdvanced
                | PendingOrders
        ),
        Kitchen | Bar => matches!(p, MenuRead | StationOperate),
        Cashier => matches!(p, MenuRead | TablesRead | CashierOperate | ShiftManage),
        Hostess => matches!(p, TablesRead | ReservationsManage),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn principal(role: Role, user: i64) -> Principal {
        Principal {
            tenant_id: if role == Role::SuperAdmin {
                TenantId::PLATFORM
            } else {
                TenantId::generate()
            },
            branch_id: BranchId(1),
            user_id: UserId(user),
            role,
            session_version: 1,
            plan: Plan::Pro,
            cell: "c1".into(),
            name: "Prueba".into(),
        }
    }

    #[test]
    fn context_roundtrip() {
        let p = principal(Role::Waiter, 12);
        let ctx = p.to_authorizer_context();
        let back = Principal::from_authorizer_context(&ctx).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn context_requires_tenant() {
        let mut ctx = principal(Role::Waiter, 12).to_authorizer_context();
        ctx.remove("tenant_id");
        assert_eq!(
            Principal::from_authorizer_context(&ctx)
                .unwrap_err()
                .http_status(),
            401
        );
    }

    #[test]
    fn context_accepts_numbers() {
        let mut ctx = principal(Role::Cashier, 3).to_authorizer_context();
        ctx.insert("user_id".into(), json!(3));
        ctx.insert("branch_id".into(), json!(1));
        assert_eq!(
            Principal::from_authorizer_context(&ctx).unwrap().user_id,
            UserId(3)
        );
    }

    #[test]
    fn superadmin_must_be_platform_tenant() {
        let mut ctx = principal(Role::SuperAdmin, 1).to_authorizer_context();
        ctx.insert("tenant_id".into(), json!(TenantId::generate().to_string()));
        assert!(Principal::from_authorizer_context(&ctx).is_err());
        let mut ctx = principal(Role::Manager, 1).to_authorizer_context();
        ctx.insert("tenant_id".into(), json!(TenantId::PLATFORM.to_string()));
        assert!(Principal::from_authorizer_context(&ctx).is_err());
    }

    #[test]
    fn waiter_rls() {
        let w = principal(Role::Waiter, 5);
        assert!(w.can_operate_table(5));
        assert!(!w.can_operate_table(6));
        assert_eq!(w.table_owner_filter(), Some(5));
        let m = principal(Role::Manager, 1);
        assert!(m.can_operate_table(99));
        assert_eq!(m.table_owner_filter(), None);
        let k = principal(Role::Kitchen, 2);
        assert!(!k.can_operate_table(2));
    }

    #[test]
    fn permission_matrix() {
        assert!(
            principal(Role::Waiter, 1)
                .require(Permission::OrderSend)
                .is_ok()
        );
        assert!(
            principal(Role::Kitchen, 1)
                .require(Permission::OrderSend)
                .is_err()
        );
        assert!(
            principal(Role::Cashier, 1)
                .require(Permission::MenuManage)
                .is_err()
        );
        assert!(
            principal(Role::Manager, 1)
                .require(Permission::PlatformAdmin)
                .is_err()
        );
        assert!(
            principal(Role::SuperAdmin, 1)
                .require(Permission::PlatformAdmin)
                .is_ok()
        );
        assert!(
            principal(Role::SuperAdmin, 1)
                .require(Permission::OrderSend)
                .is_err()
        );
        assert!(
            principal(Role::Hostess, 1)
                .require(Permission::ReservationsManage)
                .is_ok()
        );
    }

    #[test]
    fn station_area() {
        assert_eq!(
            principal(Role::Kitchen, 1).station_area(None).unwrap(),
            PreparationArea::Cocina
        );
        assert!(
            principal(Role::Kitchen, 1)
                .station_area(Some(PreparationArea::Barra))
                .is_err()
        );
        assert_eq!(
            principal(Role::Bar, 1).station_area(None).unwrap(),
            PreparationArea::Barra
        );
        assert_eq!(
            principal(Role::Manager, 1)
                .station_area(Some(PreparationArea::Barra))
                .unwrap(),
            PreparationArea::Barra
        );
        assert!(principal(Role::Waiter, 1).station_area(None).is_err());
    }
}
