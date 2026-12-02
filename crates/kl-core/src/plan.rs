//! Planes del SaaS y sus límites. Los valores son una propuesta comercial (ADR-0009),
//! no límites de AWS; se ajustan en un solo lugar.

use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Plan {
    Trial,
    Starter,
    Pro,
    Enterprise,
}

/// Límites por plan. `None` = ilimitado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanLimits {
    pub max_active_tables: Option<u32>,
    pub max_users: Option<u32>,
    pub max_branches: Option<u32>,
    pub max_exports_per_month: Option<u32>,
    /// Solicitudes por segundo sostenidas por tenant (rate limit en el authorizer).
    pub rps: u32,
    /// Ráfaga permitida (token bucket).
    pub burst: u32,
    pub facial_attendance: bool,
    pub offline_agent: bool,
}

impl Plan {
    pub fn limits(self) -> PlanLimits {
        match self {
            Plan::Trial => PlanLimits {
                max_active_tables: Some(10),
                max_users: Some(5),
                max_branches: Some(1),
                max_exports_per_month: Some(1),
                rps: 5,
                burst: 20,
                facial_attendance: false,
                offline_agent: false,
            },
            Plan::Starter => PlanLimits {
                max_active_tables: Some(30),
                max_users: Some(15),
                max_branches: Some(1),
                max_exports_per_month: Some(4),
                rps: 15,
                burst: 60,
                facial_attendance: false,
                offline_agent: false,
            },
            Plan::Pro => PlanLimits {
                max_active_tables: Some(100),
                max_users: Some(60),
                max_branches: Some(3),
                max_exports_per_month: Some(30),
                rps: 40,
                burst: 160,
                facial_attendance: true,
                offline_agent: true,
            },
            Plan::Enterprise => PlanLimits {
                max_active_tables: None,
                max_users: None,
                max_branches: None,
                max_exports_per_month: None,
                rps: 150,
                burst: 600,
                facial_attendance: true,
                offline_agent: true,
            },
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Plan::Trial => "trial",
            Plan::Starter => "starter",
            Plan::Pro => "pro",
            Plan::Enterprise => "enterprise",
        }
    }
}

impl FromStr for Plan {
    type Err = crate::AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "trial" => Plan::Trial,
            "starter" => Plan::Starter,
            "pro" => Plan::Pro,
            "enterprise" => Plan::Enterprise,
            _ => return Err(crate::AppError::bad_request("Plan desconocido.")),
        })
    }
}

/// Precio de lista mensual en MXN, antes de IVA (propuesta comercial, ADR-0018). Se cobra por
/// sucursal activa: `min_branches` es el mínimo facturable y `max_branches` el tope del plan.
/// `negotiable` = precio "desde" (Cadena se cotiza por contrato).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanPrice {
    pub per_branch_mxn: u32,
    pub min_branches: u32,
    pub max_branches: Option<u32>,
    pub negotiable: bool,
    /// Meses pagados en el plan anual (12 meses de servicio).
    pub annual_months_paid: u32,
}

impl Plan {
    pub const ALL: [Plan; 4] = [Plan::Trial, Plan::Starter, Plan::Pro, Plan::Enterprise];

    pub fn price(self) -> PlanPrice {
        let (per_branch_mxn, min_branches, max_branches, negotiable) = match self {
            Plan::Trial => (0, 1, Some(1), false),
            Plan::Starter => (699, 1, Some(1), false),
            Plan::Pro => (1_499, 1, Some(3), false),
            Plan::Enterprise => (1_199, 4, None, true),
        };
        PlanPrice {
            per_branch_mxn,
            min_branches,
            max_branches,
            negotiable,
            annual_months_paid: 10,
        }
    }

    /// Mensualidad de lista (MXN sin IVA) para un número de sucursales activas.
    pub fn monthly_mxn(self, branches: u32) -> u32 {
        let p = self.price();
        let b = branches.max(p.min_branches);
        let b = p.max_branches.map_or(b, |m| b.min(m));
        p.per_branch_mxn * b
    }
}

/// Recurso limitado por plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitedResource {
    ActiveTables,
    Users,
    Branches,
    ExportsPerMonth,
}

impl PlanLimits {
    pub fn limit_for(&self, r: LimitedResource) -> Option<u32> {
        match r {
            LimitedResource::ActiveTables => self.max_active_tables,
            LimitedResource::Users => self.max_users,
            LimitedResource::Branches => self.max_branches,
            LimitedResource::ExportsPerMonth => self.max_exports_per_month,
        }
    }

    /// Verifica si se puede crear uno más dado el uso actual.
    pub fn check(&self, r: LimitedResource, current: u32) -> crate::Result<()> {
        match self.limit_for(r) {
            Some(max) if current >= max => Err(crate::AppError::plan_limit(format!(
                "Tu plan permite un máximo de {max} ({}). Mejora tu plan para continuar.",
                match r {
                    LimitedResource::ActiveTables => "mesas activas",
                    LimitedResource::Users => "usuarios",
                    LimitedResource::Branches => "sucursales",
                    LimitedResource::ExportsPerMonth => "exportaciones al mes",
                }
            ))),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_enforced() {
        let l = Plan::Starter.limits();
        assert!(l.check(LimitedResource::ActiveTables, 29).is_ok());
        let e = l.check(LimitedResource::ActiveTables, 30).unwrap_err();
        assert_eq!(e.http_status(), 402);
        assert!(
            Plan::Enterprise
                .limits()
                .check(LimitedResource::Users, 10_000)
                .is_ok()
        );
    }

    #[test]
    fn pricing_per_branch() {
        assert_eq!(Plan::Trial.monthly_mxn(1), 0);
        assert_eq!(Plan::Starter.monthly_mxn(3), 699, "Esencial: una sucursal");
        assert_eq!(Plan::Pro.monthly_mxn(0), 1_499, "mínimo una sucursal");
        assert_eq!(Plan::Pro.monthly_mxn(2), 2_998);
        assert_eq!(Plan::Pro.monthly_mxn(9), 4_497, "tope de 3 sucursales");
        assert_eq!(
            Plan::Enterprise.monthly_mxn(1),
            4_796,
            "Cadena: mínimo 4 sucursales"
        );
        assert_eq!(Plan::Enterprise.monthly_mxn(10), 11_990);
        // Precio por sucursal: el plan superior nunca cuesta menos con las mismas sucursales.
        for b in 1..=3 {
            assert!(Plan::Starter.monthly_mxn(b) <= Plan::Pro.monthly_mxn(b));
            assert!(Plan::Pro.monthly_mxn(b) <= Plan::Enterprise.monthly_mxn(b));
        }
    }

    #[test]
    fn plans_are_monotonic() {
        let order = [Plan::Trial, Plan::Starter, Plan::Pro, Plan::Enterprise];
        for w in order.windows(2) {
            assert!(w[0].limits().rps <= w[1].limits().rps);
        }
    }
}
