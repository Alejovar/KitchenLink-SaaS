use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Roles operativos. Los `role_id` coinciden con la tabla `roles` del sistema PHP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Manager,
    Waiter,
    Kitchen,
    Hostess,
    Bar,
    Cashier,
    /// Operador de la plataforma SaaS (tenant de plataforma, `role_id` 99 en el catálogo).
    SuperAdmin,
}

impl Role {
    pub const ALL_TENANT_ROLES: [Role; 6] = [
        Role::Manager,
        Role::Waiter,
        Role::Kitchen,
        Role::Hostess,
        Role::Bar,
        Role::Cashier,
    ];

    pub fn legacy_id(self) -> Option<i32> {
        match self {
            Role::Manager => Some(1),
            Role::Waiter => Some(2),
            Role::Kitchen => Some(3),
            Role::Hostess => Some(4),
            Role::Bar => Some(5),
            Role::Cashier => Some(6),
            Role::SuperAdmin => Some(99),
        }
    }

    pub fn from_legacy_id(id: i32) -> Option<Role> {
        Some(match id {
            1 => Role::Manager,
            2 => Role::Waiter,
            3 => Role::Kitchen,
            4 => Role::Hostess,
            5 => Role::Bar,
            6 => Role::Cashier,
            99 => Role::SuperAdmin,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Manager => "manager",
            Role::Waiter => "waiter",
            Role::Kitchen => "kitchen",
            Role::Hostess => "hostess",
            Role::Bar => "bar",
            Role::Cashier => "cashier",
            Role::SuperAdmin => "superadmin",
        }
    }

    /// Ruta de inicio por rol (idéntica a `login_handler.php`).
    pub fn home_path(self) -> &'static str {
        match self {
            Role::Manager => "/src/php/manager_dashboard.php",
            Role::Waiter => "/src/php/orders.php",
            Role::Kitchen => "/src/php/kitchen_orders.php",
            Role::Hostess => "/src/php/reservations.php",
            Role::Bar => "/src/php/bar_orders.php",
            Role::Cashier => "/src/php/cashier.php",
            Role::SuperAdmin => "/admin/index.html",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = crate::AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "manager" | "gerente" => Role::Manager,
            "waiter" | "mesero" => Role::Waiter,
            "kitchen" | "jefe de cocina" => Role::Kitchen,
            "hostess" => Role::Hostess,
            "bar" | "encargado de barra" => Role::Bar,
            "cashier" | "cajero" => Role::Cashier,
            "superadmin" => Role::SuperAdmin,
            other => {
                // Aceptamos también el id legado como string ("2").
                if let Ok(id) = other.parse::<i32>()
                    && let Some(r) = Role::from_legacy_id(id)
                {
                    return Ok(r);
                }
                return Err(crate::AppError::bad_request("Rol desconocido."));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_ids_roundtrip() {
        for r in Role::ALL_TENANT_ROLES {
            assert_eq!(Role::from_legacy_id(r.legacy_id().unwrap()), Some(r));
        }
        assert_eq!(Role::SuperAdmin.legacy_id(), Some(99));
        assert_eq!(Role::from_legacy_id(99), Some(Role::SuperAdmin));
    }

    #[test]
    fn parse_spanish_and_numeric() {
        assert_eq!("mesero".parse::<Role>().unwrap(), Role::Waiter);
        assert_eq!("6".parse::<Role>().unwrap(), Role::Cashier);
        assert!("chef".parse::<Role>().is_err());
    }
}
