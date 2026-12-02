use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// Área de preparación (`menu_categories.preparation_area`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PreparationArea {
    Cocina,
    Barra,
}

impl PreparationArea {
    pub fn as_db(self) -> &'static str {
        match self {
            PreparationArea::Cocina => "COCINA",
            PreparationArea::Barra => "BARRA",
        }
    }
    pub fn history_table(self) -> &'static str {
        match self {
            PreparationArea::Cocina => "kitchen_production_history",
            PreparationArea::Barra => "bar_production_history",
        }
    }
}

impl FromStr for PreparationArea {
    type Err = crate::AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "COCINA" => Ok(PreparationArea::Cocina),
            "BARRA" => Ok(PreparationArea::Barra),
            _ => Err(crate::AppError::bad_request(
                "Área de preparación inválida.",
            )),
        }
    }
}

/// Estado de un ítem de comanda (`order_details.item_status`).
///
/// Flujo: PENDIENTE → EN_PREPARACION → LISTO → COMPLETADO. CANCELADO desde PENDIENTE/EN_PREPARACION.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ItemStatus {
    Pendiente,
    EnPreparacion,
    Listo,
    Completado,
    Cancelado,
}

impl ItemStatus {
    pub fn as_db(self) -> &'static str {
        match self {
            ItemStatus::Pendiente => "PENDIENTE",
            ItemStatus::EnPreparacion => "EN_PREPARACION",
            ItemStatus::Listo => "LISTO",
            ItemStatus::Completado => "COMPLETADO",
            ItemStatus::Cancelado => "CANCELADO",
        }
    }

    /// Transiciones permitidas para la estación (cocina/barra).
    ///
    /// El PHP solo aceptaba `EN_PREPARACION` y `LISTO` como destino, sin validar el origen.
    /// Aquí además validamos el origen para impedir regresiones (LISTO → EN_PREPARACION).
    /// Se permite saltar de PENDIENTE a LISTO porque la UI original lo permite (botón "Listo").
    pub fn station_can_transition(self, to: ItemStatus) -> bool {
        matches!(
            (self, to),
            (ItemStatus::Pendiente, ItemStatus::EnPreparacion)
                | (ItemStatus::Pendiente, ItemStatus::Listo)
                | (ItemStatus::EnPreparacion, ItemStatus::Listo)
                // Idempotencia: repetir el mismo estado no es error.
                | (ItemStatus::EnPreparacion, ItemStatus::EnPreparacion)
                | (ItemStatus::Listo, ItemStatus::Listo)
        )
    }

    /// El mesero marca como entregado (pending_orders/mark_as_completed).
    pub fn waiter_can_complete(self) -> bool {
        matches!(self, ItemStatus::Listo | ItemStatus::Completado)
    }

    pub fn is_cancellable(self) -> bool {
        matches!(self, ItemStatus::Pendiente | ItemStatus::EnPreparacion)
    }

    /// Visible en la pantalla de producción.
    pub fn is_active_in_station(self) -> bool {
        matches!(self, ItemStatus::Pendiente | ItemStatus::EnPreparacion)
    }
}

impl FromStr for ItemStatus {
    type Err = crate::AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "PENDIENTE" => ItemStatus::Pendiente,
            "EN_PREPARACION" => ItemStatus::EnPreparacion,
            "LISTO" => ItemStatus::Listo,
            "COMPLETADO" => ItemStatus::Completado,
            "CANCELADO" => ItemStatus::Cancelado,
            _ => return Err(crate::AppError::bad_request("Estado no válido.")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::ItemStatus::*;
    use super::*;

    #[test]
    fn transitions() {
        assert!(Pendiente.station_can_transition(EnPreparacion));
        assert!(EnPreparacion.station_can_transition(Listo));
        assert!(Pendiente.station_can_transition(Listo));
        assert!(!Listo.station_can_transition(EnPreparacion));
        assert!(!Cancelado.station_can_transition(Listo));
        assert!(!Completado.station_can_transition(Listo));
        assert!(!Pendiente.station_can_transition(Completado));
    }

    #[test]
    fn parse() {
        assert_eq!("LISTO".parse::<ItemStatus>().unwrap(), Listo);
        assert!("listo".parse::<ItemStatus>().is_err());
        assert_eq!(
            PreparationArea::Barra.history_table(),
            "bar_production_history"
        );
    }
}
