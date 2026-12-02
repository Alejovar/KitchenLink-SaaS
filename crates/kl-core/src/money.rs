//! Dinero con `Decimal` (nunca `f64`). Redondeo bancario a 2 decimales para totales.

pub use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy;

/// Redondea a centavos (medio hacia arriba, como `ROUND()` de MySQL con DECIMAL).
pub fn round2(d: Decimal) -> Decimal {
    d.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

/// Total de una línea: `(precio + modificador) * cantidad`.
pub fn line_total(price: Decimal, modifier_price: Decimal, qty: i32) -> Decimal {
    round2((price + modifier_price) * Decimal::from(qty))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn rounding() {
        assert_eq!(round2(dec!(1.005)), dec!(1.01));
        assert_eq!(round2(dec!(2.344)), dec!(2.34));
    }

    #[test]
    fn line() {
        assert_eq!(line_total(dec!(116.00), dec!(0), 3), dec!(348.00));
        assert_eq!(line_total(dec!(10.50), dec!(4.25), 2), dec!(29.50));
    }
}
