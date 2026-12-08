//! `TenantCtx::system` y `PlatformToken::system` saltan la autorización por principal (actúan
//! sobre CUALQUIER tenant). Son necesarios en login, disparadores, tareas programadas y flujos de
//! superadmin ya autorizados, pero un uso nuevo en un handler es la forma más fácil de filtrar
//! datos entre tenants. Esta prueba falla si aparecen en un archivo que no está en la lista:
//! agregar uno exige justificarlo en revisión (y verificar la autorización previa).

use std::path::{Path, PathBuf};

const ALLOWED: &[&str] = &[
    // Login: el tenant sale del directorio (slug), aún no hay principal.
    "services/auth/src/lib.rs",
    "services/auth/src/face.rs",
    // Disparadores de Cognito (invocados por IAM).
    "services/auth/src/triggers.rs",
    // Catálogo global de roles (solo lectura).
    "services/auth/src/users.rs",
    // Worker de reportes: el tenant viene de la cola interna y se contrasta con la fila del trabajo.
    "services/reports/src/lib.rs",
    // Superadmin (admin() exige PlatformAdmin) y tareas programadas.
    "services/tenants/src/lib.rs",
    // Webhook de Stripe (firma verificada) y tarea de gracia.
    "services/billing/src/lib.rs",
    // Checador sin sesión (ADR-0022): el tenant sale del directorio (slug + contraseña bcrypt del
    // empleado) o de un token de kiosco emitido por un gerente; nunca del cuerpo de la petición.
    "services/attendance/src/kiosk.rs",
    // Barrido del outbox (sistema).
    "crates/kl-events/src/lib.rs",
];

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name != "tests" && name != "target" {
                rs_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn system_contexts_only_in_allowlisted_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![];
    for d in ["services", "crates", "agent/src", "tools"] {
        rs_files(&root.join(d), &mut files);
    }
    assert!(
        files.len() > 50,
        "no se encontraron fuentes ({})",
        files.len()
    );
    let mut offenders = vec![];
    for f in files {
        let rel = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel.starts_with("crates/kl-db/") || rel.starts_with("tools/") {
            continue; // definición y herramientas locales
        }
        let src = std::fs::read_to_string(&f).unwrap_or_default();
        // Ignora el código de pruebas unitarias al final del archivo.
        let prod = src.split("#[cfg(test)]").next().unwrap_or("");
        if (prod.contains("TenantCtx::system(") || prod.contains("PlatformToken::system("))
            && !ALLOWED.contains(&rel.as_str())
        {
            offenders.push(rel);
        }
    }
    assert!(
        offenders.is_empty(),
        "contexto de sistema fuera de la lista permitida: {offenders:?}"
    );
}
