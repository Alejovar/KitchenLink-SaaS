//! Conversión de filas MySQL a JSON con los mismos tipos que devolvía PHP (mysqlnd + prepared):
//! enteros como número, DECIMAL como string, fechas como `Y-m-d H:i:s`, NULL como null.

use rust_decimal::Decimal;
use serde_json::{Map, Value};
use sqlx::mysql::MySqlRow;
use sqlx::{Column, Row, TypeInfo, ValueRef};

pub fn row_to_json(row: &MySqlRow) -> Value {
    let mut obj = Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        obj.insert(col.name().to_string(), cell(row, i, col.type_info().name()));
    }
    Value::Object(obj)
}

fn cell(row: &MySqlRow, i: usize, ty: &str) -> Value {
    if row.try_get_raw(i).map(|v| v.is_null()).unwrap_or(true) {
        return Value::Null;
    }
    let ty = ty.to_ascii_uppercase();
    let unsigned = ty.contains("UNSIGNED");
    match ty.split_whitespace().next().unwrap_or("") {
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "BIGINT" | "BOOLEAN" | "YEAR" => {
            if unsigned && let Ok(v) = row.try_get::<u64, _>(i) {
                return Value::from(v);
            }
            if let Ok(v) = row.try_get::<i64, _>(i) {
                return Value::from(v);
            }
            if let Ok(v) = row.try_get::<bool, _>(i) {
                return Value::from(v as i64);
            }
            Value::Null
        }
        "DECIMAL" => row
            .try_get::<Decimal, _>(i)
            .map(|d| Value::String(d.to_string()))
            .unwrap_or(Value::Null),
        "FLOAT" | "DOUBLE" => row
            .try_get::<f64, _>(i)
            .map(Value::from)
            .unwrap_or(Value::Null),
        "DATETIME" => row
            .try_get::<chrono::NaiveDateTime, _>(i)
            .map(|d| Value::String(d.format("%Y-%m-%d %H:%M:%S").to_string()))
            .unwrap_or(Value::Null),
        "TIMESTAMP" => row
            .try_get::<chrono::DateTime<chrono::Utc>, _>(i)
            .map(|d| Value::String(d.format("%Y-%m-%d %H:%M:%S").to_string()))
            .unwrap_or(Value::Null),
        "DATE" => row
            .try_get::<chrono::NaiveDate, _>(i)
            .map(|d| Value::String(d.format("%Y-%m-%d").to_string()))
            .unwrap_or(Value::Null),
        "TIME" => row
            .try_get::<chrono::NaiveTime, _>(i)
            .map(|d| Value::String(d.format("%H:%M:%S").to_string()))
            .unwrap_or(Value::Null),
        "JSON" => row.try_get::<Value, _>(i).unwrap_or(Value::Null),
        _ => {
            if let Ok(s) = row.try_get::<String, _>(i) {
                return Value::String(s);
            }
            if let Ok(b) = row.try_get::<Vec<u8>, _>(i) {
                return Value::String(String::from_utf8_lossy(&b).into_owned());
            }
            Value::Null
        }
    }
}

/// Fila cruda (para columnas binarias que no se representan bien en JSON).
pub type MySqlRowRef = MySqlRow;

pub fn get_i64(r: &MySqlRow, col: &str) -> Option<i64> {
    r.try_get::<i64, _>(col)
        .ok()
        .or_else(|| r.try_get::<i32, _>(col).ok().map(i64::from))
}

pub fn get_bytes(r: &MySqlRow, col: &str) -> Option<Vec<u8>> {
    r.try_get::<Vec<u8>, _>(col).ok()
}
