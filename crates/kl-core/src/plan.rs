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
    fn plans_are_monotonic() {
        let order = [Plan::Trial, Plan::Starter, Plan::Pro, Plan::Enterprise];
        for w in order.windows(2) {
            assert!(w[0].limits().rps <= w[1].limits().rps);
        }
    }
}
