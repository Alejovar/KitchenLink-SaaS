//! Biometría del checador (datos personales sensibles — ver docs/architecture/privacidad-biometrica.md).
//!
//! Cambio de modelo respecto al PHP:
//! - Antes: la implementación anterior (público) enviaba TODOS los descriptores al navegador y el
//!   navegador decidía quién era; el inicio facial anterior creaba sesión para el `user_id` recibido.
//! - Ahora: el navegador calcula SOLO el descriptor de la cara que tiene enfrente y lo envía; el
//!   servidor compara contra las plantillas del tenant (cifradas en reposo) y nunca devuelve
//!   plantillas. El login facial exige además PIN.
//!
//! Este crate es puro (sin AWS): validación, distancia, decisión y cifrado con una llave dada.
//! La llave de datos por tenant se obtiene con KMS (envelope encryption) en `kl-attendance`.

pub mod store;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use kl_core::{AppError, Result};
use rand::RngCore;

/// Dimensión del descriptor de face-api.js (FaceRecognitionNet).
pub const DIM: usize = 128;
/// Umbral recomendado en el README original (0.4 estricto, 0.5 equilibrado, 0.6 permisivo).
pub const DEFAULT_THRESHOLD: f32 = 0.5;
/// Margen mínimo entre el mejor y el segundo mejor candidato para evitar confusiones.
pub const DEFAULT_MARGIN: f32 = 0.05;
/// Muestras por empleado (ángulos/luz distintos). 7 × 512 B + 16 B de etiqueta caben en
/// `face_templates.ciphertext varbinary(4096)`: no requiere cambio de esquema.
pub const MAX_SAMPLES: usize = 7;
/// Cuadros por intento de identificación (votación).
pub const MAX_FRAMES: usize = 5;
/// Las muestras de un enrolamiento deben parecerse entre sí (misma persona).
pub const ENROLL_CONSISTENCY: f32 = 0.6;

#[derive(Debug, Clone, PartialEq)]
pub struct Descriptor(pub [f32; DIM]);

impl Descriptor {
    /// Valida un descriptor recibido del cliente.
    pub fn from_slice(v: &[f64]) -> Result<Self> {
        if v.len() != DIM {
            return Err(AppError::bad_request("Descriptor facial inválido."));
        }
        let mut out = [0f32; DIM];
        for (i, x) in v.iter().enumerate() {
            if !x.is_finite() || x.abs() > 1.0 {
                return Err(AppError::bad_request("Descriptor facial inválido."));
            }
            out[i] = *x as f32;
        }
        // Un vector casi nulo no es una cara real (evita "comodines").
        let norm: f32 = out.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm < 0.1 {
            return Err(AppError::bad_request("Descriptor facial inválido."));
        }
        Ok(Self(out))
    }

    /// `descriptors: [[..], ..]` (nuevo) o `descriptor: [..]` (un solo cuadro, compatibilidad).
    pub fn many_from_request(
        descriptors: Option<&serde_json::Value>,
        descriptor: Option<&serde_json::Value>,
        max: usize,
    ) -> Result<Vec<Self>> {
        let out: Vec<Self> = match descriptors.and_then(|v| v.as_array()) {
            Some(list) => list.iter().map(Self::from_json).collect::<Result<_>>()?,
            None => vec![Self::from_json(
                descriptor.unwrap_or(&serde_json::Value::Null),
            )?],
        };
        if out.is_empty() || out.len() > max {
            return Err(AppError::bad_request("Descriptor facial inválido."));
        }
        Ok(out)
    }

    pub fn from_json(v: &serde_json::Value) -> Result<Self> {
        let arr = v
            .as_array()
            .ok_or_else(|| AppError::bad_request("Descriptor facial inválido."))?;
        let nums: Option<Vec<f64>> = arr.iter().map(|x| x.as_f64()).collect();
        Self::from_slice(&nums.ok_or_else(|| AppError::bad_request("Descriptor facial inválido."))?)
    }

    pub fn distance(&self, other: &Descriptor) -> f32 {
        self.0
            .iter()
            .zip(other.0.iter())
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>()
            .sqrt()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self> {
        if b.len() != DIM * 4 {
            return Err(AppError::internal("plantilla corrupta"));
        }
        let mut out = [0f32; DIM];
        for (i, c) in b.chunks_exact(4).enumerate() {
            out[i] = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        }
        Ok(Self(out))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MatchResult {
    Match {
        user_id: i64,
        distance: f32,
    },
    NoMatch,
    /// Dos personas demasiado parecidas: no se decide (pedir PIN o reintentar).
    Ambiguous,
}

/// Mejor coincidencia bajo el umbral, con margen frente al segundo candidato.
pub fn best_match(
    probe: &Descriptor,
    gallery: &[(i64, Descriptor)],
    threshold: f32,
    margin: f32,
) -> MatchResult {
    let mut scored: Vec<(i64, f32)> = gallery
        .iter()
        .map(|(u, d)| (*u, probe.distance(d)))
        .collect();
    scored.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    match scored.as_slice() {
        [] => MatchResult::NoMatch,
        [(u, d), rest @ ..] => {
            if *d > threshold {
                return MatchResult::NoMatch;
            }
            if let Some((u2, d2)) = rest.first()
                && u2 != u
                && d2 - d < margin
            {
                return MatchResult::Ambiguous;
            }
            MatchResult::Match {
                user_id: *u,
                distance: *d,
            }
        }
    }
}

/// Varios cuadros del mismo intento: cada uno vota con `best_match` contra la galería (que puede
/// tener varias muestras por empleado). Se acepta solo si una mayoría estricta de cuadros elige al
/// mismo empleado y ningún cuadro elige a otro; si hay desacuerdo o empate se pide reintentar.
pub fn vote(
    probes: &[Descriptor],
    gallery: &[(i64, Descriptor)],
    threshold: f32,
    margin: f32,
) -> MatchResult {
    let results: Vec<MatchResult> = probes
        .iter()
        .map(|p| best_match(p, gallery, threshold, margin))
        .collect();
    let mut users: Vec<(i64, f32)> = results
        .iter()
        .filter_map(|r| match r {
            MatchResult::Match { user_id, distance } => Some((*user_id, *distance)),
            _ => None,
        })
        .collect();
    if users.is_empty() {
        return if results.contains(&MatchResult::Ambiguous) {
            MatchResult::Ambiguous
        } else {
            MatchResult::NoMatch
        };
    }
    let first = users[0].0;
    if users.iter().any(|(u, _)| *u != first) {
        return MatchResult::Ambiguous;
    }
    if users.len() * 2 <= probes.len() {
        return MatchResult::NoMatch;
    }
    users.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    MatchResult::Match {
        user_id: first,
        distance: users[users.len() / 2].1,
    }
}

/// ¿Las muestras de un enrolamiento son de la misma persona?
pub fn consistent(samples: &[Descriptor], max_distance: f32) -> bool {
    samples.iter().enumerate().all(|(i, a)| {
        samples[i + 1..]
            .iter()
            .all(|b| a.distance(b) <= max_distance)
    })
}

/// Plantilla cifrada.
#[derive(Debug, Clone, PartialEq)]
pub struct Sealed {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
}

/// Datos asociados: atan la plantilla a su tenant y usuario (no se puede copiar a otro usuario).
fn aad(tenant: &str, user_id: i64) -> Vec<u8> {
    format!("kl-face-v1|{tenant}|{user_id}").into_bytes()
}

pub fn seal(key: &[u8; 32], tenant: &str, user_id: i64, d: &Descriptor) -> Result<Sealed> {
    seal_many(key, tenant, user_id, std::slice::from_ref(d))
}

/// Cifra 1..=MAX_SAMPLES descriptores concatenados en una sola plantilla.
pub fn seal_many(
    key: &[u8; 32],
    tenant: &str,
    user_id: i64,
    samples: &[Descriptor],
) -> Result<Sealed> {
    if samples.is_empty() || samples.len() > MAX_SAMPLES {
        return Err(AppError::bad_request(
            "Número de muestras faciales inválido.",
        ));
    }
    let msg: Vec<u8> = samples.iter().flat_map(|d| d.to_bytes()).collect();
    let cipher =
        Aes256Gcm::new_from_slice(key).map_err(|_| AppError::internal("llave inválida"))?;
    let mut nonce = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: &msg,
                aad: &aad(tenant, user_id),
            },
        )
        .map_err(|_| AppError::internal("cifrado"))?;
    Ok(Sealed {
        ciphertext: ct,
        nonce: nonce.to_vec(),
    })
}

/// Descifra la plantilla: una o varias muestras (las antiguas tienen una).
pub fn open(key: &[u8; 32], tenant: &str, user_id: i64, s: &Sealed) -> Result<Vec<Descriptor>> {
    if s.nonce.len() != 12 {
        return Err(AppError::internal("nonce inválido"));
    }
    let cipher =
        Aes256Gcm::new_from_slice(key).map_err(|_| AppError::internal("llave inválida"))?;
    let mut n = [0u8; 12];
    n.copy_from_slice(&s.nonce);
    let pt = cipher
        .decrypt(
            &Nonce::from(n),
            Payload {
                msg: &s.ciphertext,
                aad: &aad(tenant, user_id),
            },
        )
        .map_err(|_| AppError::internal("plantilla no descifrable (llave o datos alterados)"))?;
    if pt.is_empty() || pt.len() % (DIM * 4) != 0 || pt.len() / (DIM * 4) > MAX_SAMPLES {
        return Err(AppError::internal("plantilla corrupta"));
    }
    pt.chunks_exact(DIM * 4)
        .map(Descriptor::from_bytes)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(seed: f64) -> Descriptor {
        let v: Vec<f64> = (0..DIM)
            .map(|i| ((i as f64 * 0.37 + seed).sin()) * 0.2)
            .collect();
        Descriptor::from_slice(&v).unwrap()
    }

    fn nudge(d: &Descriptor, eps: f32) -> Descriptor {
        let mut x = d.0;
        for v in x.iter_mut() {
            *v += eps;
        }
        Descriptor(x)
    }

    #[test]
    fn validation() {
        assert!(Descriptor::from_slice(&[0.1; 127]).is_err());
        assert!(Descriptor::from_slice(&[f64::NAN; 128]).is_err());
        assert!(Descriptor::from_slice(&[2.0; 128]).is_err());
        assert!(
            Descriptor::from_slice(&[0.0; 128]).is_err(),
            "vector nulo rechazado"
        );
        assert!(Descriptor::from_json(&serde_json::json!(vec![0.1; 128])).is_ok());
    }

    #[test]
    fn matching_threshold_and_margin() {
        let a = desc(1.0);
        let b = desc(5.0);
        let gallery = vec![(1, a.clone()), (2, b.clone())];
        match best_match(
            &nudge(&a, 0.01),
            &gallery,
            DEFAULT_THRESHOLD,
            DEFAULT_MARGIN,
        ) {
            MatchResult::Match { user_id, .. } => assert_eq!(user_id, 1),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            best_match(&desc(9.0), &gallery, 0.05, DEFAULT_MARGIN),
            MatchResult::NoMatch
        );
        // Gemelos: dos plantillas casi idénticas → ambiguo.
        let twins = vec![(1, a.clone()), (3, nudge(&a, 0.001))];
        assert_eq!(
            best_match(&a, &twins, DEFAULT_THRESHOLD, DEFAULT_MARGIN),
            MatchResult::Ambiguous
        );
        assert_eq!(
            best_match(&a, &[], DEFAULT_THRESHOLD, DEFAULT_MARGIN),
            MatchResult::NoMatch
        );
    }

    #[test]
    fn seal_open_roundtrip_and_binding() {
        let key = [7u8; 32];
        let d = desc(2.0);
        let s = seal(&key, "t1", 5, &d).unwrap();
        assert_eq!(open(&key, "t1", 5, &s).unwrap(), vec![d.clone()]);
        // Atada a tenant y usuario: no se puede reutilizar para otro.
        assert!(open(&key, "t1", 6, &s).is_err());
        assert!(open(&key, "t2", 5, &s).is_err());
        assert!(open(&[8u8; 32], "t1", 5, &s).is_err());
        // Nonce aleatorio: dos cifrados del mismo descriptor difieren.
        assert_ne!(seal(&key, "t1", 5, &d).unwrap().ciphertext, s.ciphertext);
    }

    #[test]
    fn multiple_samples_roundtrip() {
        let key = [9u8; 32];
        let samples = vec![desc(1.0), nudge(&desc(1.0), 0.01), nudge(&desc(1.0), -0.01)];
        let s = seal_many(&key, "t1", 5, &samples).unwrap();
        assert!(s.ciphertext.len() <= 4096);
        assert_eq!(open(&key, "t1", 5, &s).unwrap(), samples);
        let max = vec![desc(1.0); MAX_SAMPLES];
        assert!(seal_many(&key, "t1", 5, &max).unwrap().ciphertext.len() <= 4096);
        assert!(seal_many(&key, "t1", 5, &vec![desc(1.0); MAX_SAMPLES + 1]).is_err());
        assert!(seal_many(&key, "t1", 5, &[]).is_err());
    }

    #[test]
    fn voting_across_frames() {
        let a = desc(1.0);
        let b = desc(4.0);
        let gallery = vec![(1, a.clone()), (1, nudge(&a, 0.02)), (2, b.clone())];
        let t = DEFAULT_THRESHOLD;
        let m = DEFAULT_MARGIN;
        // 3 de 3 cuadros coinciden.
        let ok = vote(
            &[nudge(&a, 0.01), a.clone(), nudge(&a, -0.01)],
            &gallery,
            t,
            m,
        );
        assert!(matches!(ok, MatchResult::Match { user_id: 1, .. }));
        // 2 de 3 (uno sin cara reconocible) siguen siendo mayoría.
        let far = desc(9.0);
        assert!(matches!(
            vote(&[a.clone(), far.clone(), a.clone()], &gallery, t, m),
            MatchResult::Match { user_id: 1, .. }
        ));
        // 1 de 3 no alcanza.
        assert_eq!(
            vote(&[a.clone(), far.clone(), far.clone()], &gallery, t, m),
            MatchResult::NoMatch
        );
        // Cuadros que eligen personas distintas: no se decide.
        assert_eq!(
            vote(&[a.clone(), b.clone(), a.clone()], &gallery, t, m),
            MatchResult::Ambiguous
        );
        // Un cuadro equivale a best_match.
        assert!(matches!(
            vote(std::slice::from_ref(&b), &gallery, t, m),
            MatchResult::Match { user_id: 2, .. }
        ));
    }

    #[test]
    fn enrollment_consistency() {
        let a = desc(1.0);
        assert!(consistent(
            &[a.clone(), nudge(&a, 0.01)],
            ENROLL_CONSISTENCY
        ));
        assert!(!consistent(&[a.clone(), desc(4.0)], ENROLL_CONSISTENCY));
    }
}
