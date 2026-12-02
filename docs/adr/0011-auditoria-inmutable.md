# ADR 0011: Auditoria inmutable

## Contexto

Operaciones de caja, biometría y administración requieren traza verificable.

## Decisión

audit_log encadena hashes; triggers impiden UPDATE/DELETE y el usuario de app carece de esos privilegios. audit_chain_heads usa INSERT…ON DUPLICATE KEY para evitar un deadlock observado en concurrencia. Verificar en /v1/tenants/{id}/audit.

## Alternativas descartadas

Logs editables de aplicación.

## Consecuencias

Exportación diaria (`kl-tenants`, tarea `export_audit`, 09:30 UTC) a un bucket S3 con Object Lock: NDJSON más un manifiesto por tenant y día (`first_prev_hash`, `last_hash`, SHA-256, `chain_ok`), que se encadenan entre días. Por defecto, modo GOVERNANCE con 30 días de retención (placeholder). Pasar a COMPLIANCE y fijar el plazo legal requiere aprobación del dueño, porque es irreversible.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
