//! Tipos de dominio compartidos por todos los servicios de KitchenLink.
//!
//! Este crate no depende de AWS ni de la base de datos: solo describe el dominio
//! (identificadores, roles, errores, dinero, estados, eventos y planes).

pub mod error;
pub mod events;
pub mod ids;
pub mod money;
pub mod plan;
pub mod role;
pub mod status;

pub use error::{AppError, ErrorKind, Result};
pub use events::{DomainEvent, EventType, Station};
pub use ids::{BranchId, TenantId, UserId};
pub use plan::{Plan, PlanLimits};
pub use role::Role;
pub use status::{ItemStatus, PreparationArea};
