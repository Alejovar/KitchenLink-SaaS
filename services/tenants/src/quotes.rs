//! Cotizador de equipo (landing pública) y bandeja de solicitudes (consola de plataforma). ADR-0021.
//!
//! Los precios son **de referencia**: rangos observados en tiendas en línea de México y consultados
//! en la fecha `CHECKED_ON`, con IVA incluido. No son precios de venta de KitchenLink; la cotización
//! formal la responde una persona. El servidor recalcula siempre el estimado (no confía en el cliente).

use crate::{AppState, admin, client_ip, valid_email};
use async_trait::async_trait;
use kl_core::{AppError, Result};
use kl_http::{Reply, Req};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const CHECKED_ON: &str = "2026-12-08";

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Item {
    pub id: &'static str,
    pub name: &'static str,
    pub model: &'static str,
    pub purpose: &'static str,
    /// Precio de referencia por pieza, MXN con IVA.
    pub price_mxn: i64,
    /// Rango observado (mín., máx.) en las fuentes.
    pub range_mxn: (i64, i64),
    pub sources: &'static [&'static str],
}

pub const ITEMS: &[Item] = &[
    Item {
        id: "tablet_waiter",
        name: "Tablet para meseros",
        model: "Samsung Galaxy Tab A9 8.7\" (4 GB / 64 GB, Wi-Fi)",
        purpose: "Ligera para tomar comandas en mesa.",
        price_mxn: 2_500,
        range_mxn: (1_839, 3_199),
        sources: &["walmart.com.mx"],
    },
    Item {
        id: "tablet_station",
        name: "Tablet de 11\" para cocina, barra o caja",
        model: "Samsung Galaxy Tab A9+ 11\"",
        purpose: "Pantalla grande para ver órdenes o cobrar.",
        price_mxn: 3_500,
        range_mxn: (2_899, 5_650),
        sources: &[
            "walmart.com.mx",
            "officedepot.com.mx",
            "amazon.com.mx",
            "mercadolibre.com.mx",
        ],
    },
    Item {
        id: "printer_basic",
        name: "Impresora de tickets 80 mm",
        model: "3nStar RPT008 (USB / Ethernet, autocorte)",
        purpose: "Buena relación precio-calidad para volumen normal.",
        price_mxn: 2_100,
        range_mxn: (1_789, 2_835),
        sources: &[
            "cityshop.mx",
            "tecnowow.mx",
            "globaloffice.mx",
            "mercadolibre.com.mx",
        ],
    },
    Item {
        id: "printer_pro",
        name: "Impresora de tickets 80 mm (alto volumen)",
        model: "Epson TM-T20III",
        purpose: "Más rápida y duradera para cajas con mucho movimiento.",
        price_mxn: 4_900,
        range_mxn: (3_599, 5_940),
        sources: &[
            "zetpos.com.mx",
            "tiendaepson.com.mx",
            "nexocomputo.com.mx",
            "mercadolibre.com.mx",
        ],
    },
    Item {
        id: "cash_drawer",
        name: "Cajón de dinero",
        model: "3nStar CD350 (se abre desde la impresora)",
        purpose: "5 billetes / 8 monedas, con llave.",
        price_mxn: 1_100,
        range_mxn: (644, 1_380),
        sources: &["amazon.com.mx", "pcdigital.com.mx", "mercadolibre.com.mx"],
    },
    Item {
        id: "wall_mount",
        name: "Soporte de pared para tablet",
        model: "Brazo ajustable 7\"–11\"",
        purpose: "Para fijar la pantalla de cocina o barra.",
        price_mxn: 330,
        range_mxn: (277, 359),
        sources: &["mercadolibre.com.mx"],
    },
    Item {
        id: "counter_stand",
        name: "Base de mostrador para tablet",
        model: "Base metálica giratoria",
        purpose: "Para la tablet de caja.",
        price_mxn: 200,
        range_mxn: (99, 250),
        sources: &["mercadolibre.com.mx", "amazon.com.mx"],
    },
];

pub fn item(id: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.id == id)
}

/// Lo que pide el cliente, por sucursal. La traducción a piezas está en [`lines`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub waiters: u32,
    pub kitchen: u32,
    pub bar: u32,
    pub registers: u32,
    /// "basic" | "pro"
    pub printer: Printer,
    pub cash_drawer: bool,
    pub branches: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Printer {
    #[default]
    Basic,
    Pro,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            waiters: 2,
            kitchen: 1,
            bar: 0,
            registers: 1,
            printer: Printer::Basic,
            cash_drawer: true,
            branches: 1,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        let ok = self.waiters <= 50
            && self.kitchen <= 10
            && self.bar <= 10
            && self.registers <= 10
            && (1..=50).contains(&self.branches)
            && self.waiters + self.kitchen + self.bar + self.registers > 0;
        if ok {
            Ok(())
        } else {
            Err(AppError::bad_request("Revisa las cantidades del equipo."))
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Kit {
    pub id: &'static str,
    pub name: &'static str,
    pub tagline: &'static str,
    pub config: Config,
}

pub const KITS: &[Kit] = &[
    Kit {
        id: "basico",
        name: "Básico",
        tagline: "Fondas, cafeterías y taquerías: 2 meseros, cocina y caja.",
        config: Config {
            waiters: 2,
            kitchen: 1,
            bar: 0,
            registers: 1,
            printer: Printer::Basic,
            cash_drawer: true,
            branches: 1,
        },
    },
    Kit {
        id: "completo",
        name: "Completo",
        tagline: "Restaurante con servicio completo: 4 meseros, cocina, barra y caja.",
        config: Config {
            waiters: 4,
            kitchen: 1,
            bar: 1,
            registers: 1,
            printer: Printer::Pro,
            cash_drawer: true,
            branches: 1,
        },
    },
    Kit {
        id: "cadena",
        name: "Cadena",
        tagline: "Por sucursal: 6 meseros, 2 pantallas de cocina, barra y caja.",
        config: Config {
            waiters: 6,
            kitchen: 2,
            bar: 1,
            registers: 1,
            printer: Printer::Pro,
            cash_drawer: true,
            branches: 2,
        },
    },
];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Line {
    pub item: &'static str,
    pub name: &'static str,
    pub model: &'static str,
    pub qty: u32,
    pub unit_mxn: i64,
    pub total_mxn: i64,
}

/// Piezas por sucursal × sucursales. Cocina y barra: tablet 11" + soporte de pared. Caja: tablet
/// 11" + base + impresora (+ cajón).
pub fn lines(c: &Config) -> Vec<Line> {
    let station = c.kitchen + c.bar + c.registers;
    let printer = match c.printer {
        Printer::Basic => "printer_basic",
        Printer::Pro => "printer_pro",
    };
    let per_branch = [
        ("tablet_waiter", c.waiters),
        ("tablet_station", station),
        ("wall_mount", c.kitchen + c.bar),
        ("counter_stand", c.registers),
        (printer, c.registers),
        ("cash_drawer", if c.cash_drawer { c.registers } else { 0 }),
    ];
    per_branch
        .into_iter()
        .filter(|(_, q)| *q > 0)
        .map(|(id, q)| {
            let it = item(id).expect("pieza del catálogo");
            let qty = q * c.branches;
            Line {
                item: it.id,
                name: it.name,
                model: it.model,
                qty,
                unit_mxn: it.price_mxn,
                total_mxn: it.price_mxn * qty as i64,
            }
        })
        .collect()
}

pub fn total(lines: &[Line]) -> i64 {
    lines.iter().map(|l| l.total_mxn).sum()
}

/// Rango del total usando los mínimos y máximos observados.
pub fn total_range(lines: &[Line]) -> (i64, i64) {
    lines.iter().fold((0, 0), |(lo, hi), l| {
        let it = item(l.item).expect("pieza del catálogo");
        (
            lo + it.range_mxn.0 * l.qty as i64,
            hi + it.range_mxn.1 * l.qty as i64,
        )
    })
}

// ---------- almacenamiento ----------

#[async_trait]
pub trait QuoteStore: Send + Sync {
    async fn save(&self, id: &str, doc: &Value) -> Result<()>;
    async fn list(&self, limit: i32) -> Result<Vec<Value>>;
    async fn set_status(&self, id: &str, status: &str, note: &str) -> Result<bool>;
}

/// En memoria (pruebas y servidor local).
#[derive(Default)]
pub struct MemoryQuotes(Mutex<Vec<Value>>);

#[async_trait]
impl QuoteStore for MemoryQuotes {
    async fn save(&self, id: &str, doc: &Value) -> Result<()> {
        let mut v = doc.clone();
        v["id"] = id.into();
        v["status"] = "NEW".into();
        v["note"] = "".into();
        self.0.lock().expect("lock").push(v);
        Ok(())
    }
    async fn list(&self, limit: i32) -> Result<Vec<Value>> {
        let all = self.0.lock().expect("lock");
        Ok(all
            .iter()
            .rev()
            .take(limit.max(0) as usize)
            .cloned()
            .collect())
    }
    async fn set_status(&self, id: &str, status: &str, note: &str) -> Result<bool> {
        let mut all = self.0.lock().expect("lock");
        match all.iter_mut().find(|q| q["id"] == id) {
            Some(q) => {
                q["status"] = status.into();
                q["note"] = note.into();
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

pub const STATUSES: &[&str] = &["NEW", "CONTACTED", "WON", "LOST"];

/// Id ordenable por fecha: milisegundos con 13 dígitos + sufijo aleatorio.
pub fn new_id(now_ms: i64) -> String {
    let rnd = uuid::Uuid::new_v4().simple().to_string();
    format!("{now_ms:013}-{}", &rnd[..8])
}

fn valid_id(id: &str) -> bool {
    id.len() == 22
        && id.as_bytes()[13] == b'-'
        && id[..13].bytes().all(|b| b.is_ascii_digit())
        && id[14..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn clean(r: &Req, field: &str, max: usize) -> String {
    r.str(field)
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(max)
        .collect()
}

// ---------- handlers ----------

/// Catálogo público: piezas, kits y nota de precios.
pub async fn catalog(_: Arc<AppState>, _: Req) -> Result<Reply> {
    let kits: Vec<Value> = KITS
        .iter()
        .map(|k| {
            let l = lines(&k.config);
            json!({"id": k.id, "name": k.name, "tagline": k.tagline, "config": k.config,
                   "lines": l, "total_mxn": total(&l), "range_mxn": total_range(&l)})
        })
        .collect();
    Ok(Reply::ok(json!({
        "currency": "MXN",
        "tax_included": true,
        "checked_on": CHECKED_ON,
        "items": ITEMS,
        "kits": kits,
        "note": "Precios de referencia de tiendas en línea en México, con IVA, consultados en la fecha indicada. Pueden variar; la cotización formal se confirma por correo.",
    }))
    .header("cache-control", "public, max-age=300"))
}

/// Solicitud pública de cotización.
pub async fn request(s: Arc<AppState>, r: Req) -> Result<Reply> {
    if !r.str("website").unwrap_or_default().is_empty() {
        return Err(AppError::bad_request("Solicitud inválida."));
    }
    if r.field("accept_privacy").and_then(Value::as_bool) != Some(true) {
        return Err(AppError::bad_request(
            "Debes aceptar el aviso de privacidad.",
        ));
    }
    let name = clean(&r, "name", 100);
    let business = clean(&r, "business", 150);
    let email = clean(&r, "email", 254);
    let phone: String = clean(&r, "phone", 30)
        .chars()
        .filter(|c| c.is_ascii_digit() || "+ -()".contains(*c))
        .collect();
    let city = clean(&r, "city", 80);
    let comments = clean(&r, "comments", 1000);
    if name.is_empty() || business.is_empty() {
        return Err(AppError::bad_request(
            "Escribe tu nombre y el de tu negocio.",
        ));
    }
    if !valid_email(&email) {
        return Err(AppError::bad_request("Correo inválido."));
    }
    let config: Config = match r.field("config") {
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| AppError::bad_request("Configuración de equipo inválida."))?,
        None => return Err(AppError::bad_request("Falta la configuración de equipo.")),
    };
    config.validate()?;
    let kit = r
        .str("kit")
        .filter(|k| KITS.iter().any(|x| x.id == k))
        .unwrap_or_else(|| "personalizado".into());
    s.signup_limiter.allow_quote(&client_ip(&r)).await?;

    let l = lines(&config);
    let now = chrono::Utc::now();
    let id = new_id(now.timestamp_millis());
    let doc = json!({
        "created_at": now.to_rfc3339(),
        "name": name, "business": business, "email": email, "phone": phone, "city": city,
        "comments": comments, "kit": kit, "config": config, "lines": l,
        "total_mxn": total(&l), "range_mxn": total_range(&l), "prices_checked_on": CHECKED_ON,
    });
    s.quotes.save(&id, &doc).await?;
    tracing::info!(quote = %id, kit = %kit, total = total(&l), "cotización recibida");
    Ok(Reply::ok(json!({"id": id, "lines": l, "total_mxn": total(&l)})).status(201))
}

/// Bandeja de la consola (superadmin).
pub async fn list(s: Arc<AppState>, r: Req) -> Result<Reply> {
    admin(&r)?;
    Ok(Reply::ok(json!({"quotes": s.quotes.list(200).await?})))
}

pub async fn set_status(s: Arc<AppState>, r: Req) -> Result<Reply> {
    admin(&r)?;
    let id = r.param("qid")?;
    if !valid_id(id) {
        return Err(AppError::not_found("Cotización no encontrada."));
    }
    let status = r.str("status").unwrap_or_default().to_ascii_uppercase();
    if !STATUSES.contains(&status.as_str()) {
        return Err(AppError::bad_request("Estado inválido."));
    }
    let note = clean(&r, "note", 500);
    if !s.quotes.set_status(id, &status, &note).await? {
        return Err(AppError::not_found("Cotización no encontrada."));
    }
    Ok(Reply::ok(json!({"id": id, "status": status})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kit_basico_suma_sus_piezas() {
        let l = lines(&KITS[0].config);
        // 2 tablets mesero, 2 de 11" (cocina + caja), 1 soporte, 1 base, 1 impresora, 1 cajón.
        let q = |id: &str| l.iter().find(|x| x.item == id).map_or(0, |x| x.qty);
        assert_eq!(
            (
                q("tablet_waiter"),
                q("tablet_station"),
                q("wall_mount"),
                q("counter_stand")
            ),
            (2, 2, 1, 1)
        );
        assert_eq!(
            (q("printer_basic"), q("printer_pro"), q("cash_drawer")),
            (1, 0, 1)
        );
        assert_eq!(total(&l), 2 * 2_500 + 2 * 3_500 + 330 + 200 + 2_100 + 1_100);
        let (lo, hi) = total_range(&l);
        assert!(lo < total(&l) && total(&l) < hi);
    }

    #[test]
    fn sucursales_multiplican_y_sin_cajon() {
        let c = Config {
            branches: 3,
            cash_drawer: false,
            printer: Printer::Pro,
            ..Config::default()
        };
        let l = lines(&c);
        assert!(l.iter().all(|x| x.item != "cash_drawer"));
        assert_eq!(l.iter().find(|x| x.item == "printer_pro").unwrap().qty, 3);
        assert_eq!(l.iter().find(|x| x.item == "tablet_waiter").unwrap().qty, 6);
    }

    #[test]
    fn validacion_de_cantidades() {
        assert!(Config::default().validate().is_ok());
        let zero = Config {
            waiters: 0,
            kitchen: 0,
            bar: 0,
            registers: 0,
            ..Config::default()
        };
        assert!(zero.validate().is_err());
        assert!(
            Config {
                branches: 0,
                ..Config::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            Config {
                waiters: 51,
                ..Config::default()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn ids_ordenables_y_validados() {
        let a = new_id(1_796_749_000_000);
        let b = new_id(1_796_749_000_001);
        assert!(a < b);
        assert!(valid_id(&a));
        assert!(!valid_id("../../x"));
        assert!(!valid_id("1796749000000-zzzzzzzz"));
    }

    #[test]
    fn catalogo_coherente() {
        for i in ITEMS {
            assert!(
                i.range_mxn.0 <= i.price_mxn && i.price_mxn <= i.range_mxn.1,
                "{}",
                i.id
            );
            assert!(!i.sources.is_empty());
        }
    }
}
