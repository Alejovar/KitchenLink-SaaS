//! Cálculos de dinero de caja (puros, con `Decimal`).
//!
//! Diferencias deliberadas con el PHP (requieren confirmación del negocio, ver
//! docs/architecture/cambios-de-contrato.md §Caja):
//! - El subtotal INCLUYE el precio de los modificadores (el PHP lo omitía al cobrar aunque sí lo
//!   sumaba en `orders.total`).
//! - Se valida que los pagos cubran el total (el PHP no lo validaba).

use kl_core::money::{Decimal, round2};
use kl_core::{AppError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// IVA (16 %). Por tenant en el futuro (`feature_flags`/configuración fiscal).
pub fn tax_rate() -> Decimal {
    Decimal::new(16, 2)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub quantity: i64,
    pub price: Decimal,
    pub modifier_price: Decimal,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Totals {
    pub subtotal: Decimal,
    pub tax: Decimal,
    pub discount: Decimal,
    pub tip_card: Decimal,
    pub grand_total: Decimal,
}

pub fn subtotal(lines: &[Line]) -> Decimal {
    round2(
        lines
            .iter()
            .filter(|l| !l.cancelled)
            .map(|l| (l.price + l.modifier_price) * Decimal::from(l.quantity))
            .sum(),
    )
}

pub fn totals(lines: &[Line], discount: Decimal, tip_card: Decimal) -> Result<Totals> {
    if discount < Decimal::ZERO || tip_card < Decimal::ZERO {
        return Err(AppError::bad_request(
            "Descuento y propina no pueden ser negativos.",
        ));
    }
    let sub = subtotal(lines);
    let tax = round2(sub * tax_rate());
    if discount > sub + tax {
        return Err(AppError::bad_request(
            "El descuento excede el total de la cuenta.",
        ));
    }
    let grand = round2(sub + tax - discount + tip_card);
    Ok(Totals {
        subtotal: sub,
        tax,
        discount: round2(discount),
        tip_card: round2(tip_card),
        grand_total: grand,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payment {
    pub method: String,
    #[serde(deserialize_with = "de_decimal")]
    pub amount: Decimal,
}

/// Acepta número o string ("116.00") como hacía PHP.
fn de_decimal<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Decimal, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    match v {
        serde_json::Value::Number(n) => n.to_string().parse().map_err(serde::de::Error::custom),
        serde_json::Value::String(s) => s.trim().parse().map_err(serde::de::Error::custom),
        _ => Err(serde::de::Error::custom("monto inválido")),
    }
}

/// Valida pagos: métodos conocidos o texto corto, montos ≥ 0, y que cubran el total
/// (tolerancia de 1 centavo). Una cortesía no requiere cubrir el total.
pub fn validate_payments(
    payments: &[Payment],
    grand_total: Decimal,
    is_courtesy: bool,
) -> Result<()> {
    if payments.is_empty() {
        return Err(AppError::bad_request("Missing required payment data."));
    }
    for p in payments {
        let m = p.method.trim();
        if m.is_empty() || m.chars().count() > 30 {
            return Err(AppError::bad_request("Método de pago inválido."));
        }
        if p.amount < Decimal::ZERO {
            return Err(AppError::bad_request("Monto de pago inválido."));
        }
    }
    let paid: Decimal = payments.iter().map(|p| p.amount).sum();
    if !is_courtesy && paid + Decimal::new(1, 2) < grand_total {
        return Err(AppError::bad_request(format!(
            "Los pagos ({}) no cubren el total ({}).",
            round2(paid),
            grand_total
        )));
    }
    Ok(())
}

/// Resumen de ventas de un turno (mismo formato que close_shift/get_current_shift_report).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShiftSummary {
    pub sales_count: i64,
    pub subtotal: Decimal,
    pub discount: Decimal,
    pub tax: Decimal,
    pub grand_total: Decimal,
    pub card_tips: Decimal,
    pub payments: BTreeMap<String, Decimal>,
    pub cash_sales: Decimal,
}

pub const CASH_METHOD: &str = "Efectivo";

impl ShiftSummary {
    pub fn add_sale(
        &mut self,
        subtotal: Decimal,
        discount: Decimal,
        tax: Decimal,
        grand: Decimal,
        tip: Decimal,
        methods_json: &str,
    ) {
        self.sales_count += 1;
        self.subtotal += subtotal;
        self.discount += discount;
        self.tax += tax;
        self.grand_total += grand;
        self.card_tips += tip;
        if let Ok(serde_json::Value::Array(items)) =
            serde_json::from_str::<serde_json::Value>(methods_json)
        {
            for it in items {
                let name = it["method"].as_str().unwrap_or("Desconocido").to_string();
                let amount = match &it["amount"] {
                    serde_json::Value::Number(n) => {
                        n.to_string().parse::<Decimal>().unwrap_or_default()
                    }
                    serde_json::Value::String(s) => s.parse::<Decimal>().unwrap_or_default(),
                    _ => Decimal::ZERO,
                };
                if name == CASH_METHOD {
                    self.cash_sales += amount;
                }
                *self.payments.entry(name).or_default() += amount;
            }
        }
    }

    pub fn totals_json(&self) -> serde_json::Value {
        serde_json::json!({
            "sales_count": self.sales_count,
            "subtotal": f(self.subtotal), "discount": f(self.discount), "tax": f(self.tax),
            "grand_total": f(self.grand_total), "card_tips": f(self.card_tips),
        })
    }

    pub fn payments_json(&self) -> serde_json::Value {
        serde_json::Value::Object(
            self.payments
                .iter()
                .map(|(k, v)| (k.clone(), serde_json::json!(f(*v))))
                .collect(),
        )
    }
}

/// Decimal → f64 para JSON (el PHP devolvía floats en estos campos).
pub fn f(d: Decimal) -> f64 {
    d.to_string().parse().unwrap_or(0.0)
}

/// `number_format($x, 2, '.', '')`.
pub fn fmt2(d: Decimal) -> String {
    format!("{:.2}", round2(d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn l(q: i64, p: Decimal, m: Decimal, c: bool) -> Line {
        Line {
            quantity: q,
            price: p,
            modifier_price: m,
            cancelled: c,
        }
    }

    #[test]
    fn subtotal_includes_modifiers_and_skips_cancelled() {
        let lines = [
            l(2, dec!(116.00), dec!(15.00), false),
            l(1, dec!(87.00), dec!(0), false),
            l(3, dec!(50), dec!(0), true),
        ];
        assert_eq!(subtotal(&lines), dec!(349.00));
    }

    #[test]
    fn totals_tax_discount_tip() {
        let t = totals(
            &[l(1, dec!(100.00), dec!(0), false)],
            dec!(10.00),
            dec!(20.00),
        )
        .unwrap();
        assert_eq!(t.tax, dec!(16.00));
        assert_eq!(t.grand_total, dec!(126.00));
        assert!(totals(&[l(1, dec!(100), dec!(0), false)], dec!(200), dec!(0)).is_err());
        assert!(totals(&[l(1, dec!(100), dec!(0), false)], dec!(-1), dec!(0)).is_err());
    }

    #[test]
    fn rounding_half_up_on_tax() {
        // 0.16 * 10.03 = 1.6048 → 1.60
        let t = totals(&[l(1, dec!(10.03), dec!(0), false)], dec!(0), dec!(0)).unwrap();
        assert_eq!(t.tax, dec!(1.60));
    }

    #[test]
    fn payment_validation() {
        let p = |m: &str, a: Decimal| Payment {
            method: m.into(),
            amount: a,
        };
        assert!(validate_payments(&[p("Efectivo", dec!(100))], dec!(116), false).is_err());
        assert!(
            validate_payments(
                &[p("Efectivo", dec!(100)), p("Tarjeta", dec!(16))],
                dec!(116),
                false
            )
            .is_ok()
        );
        assert!(
            validate_payments(&[p("Efectivo", dec!(115.995))], dec!(116), false).is_ok(),
            "tolerancia de 1 centavo"
        );
        assert!(validate_payments(&[p("Cortesía", dec!(0))], dec!(116), true).is_ok());
        assert!(validate_payments(&[], dec!(1), false).is_err());
        assert!(validate_payments(&[p("Efectivo", dec!(-5))], dec!(0), true).is_err());
    }

    #[test]
    fn shift_summary_breakdown() {
        let mut s = ShiftSummary::default();
        s.add_sale(
            dec!(100),
            dec!(0),
            dec!(16),
            dec!(116),
            dec!(0),
            r#"[{"method":"Efectivo","amount":116}]"#,
        );
        s.add_sale(
            dec!(50),
            dec!(5),
            dec!(8),
            dec!(63),
            dec!(10),
            r#"[{"method":"Tarjeta","amount":"63"}]"#,
        );
        s.add_sale(dec!(10), dec!(0), dec!(1.6), dec!(11.6), dec!(0), "no-json");
        assert_eq!(s.sales_count, 3);
        assert_eq!(s.cash_sales, dec!(116));
        assert_eq!(s.payments.get("Tarjeta"), Some(&dec!(63)));
        assert_eq!(s.card_tips, dec!(10));
        assert_eq!(fmt2(dec!(3.5)), "3.50");
    }
}
