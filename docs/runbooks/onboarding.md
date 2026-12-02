# Incorporación de desarrolladores

1. Leer `docs/CONVENTIONS.md`, ADR y `docs/architecture/arquitectura.md`. Mapa: `crates/` tipos y acceso común; `services/` Lambdas por dominio; `db/` esquema; `frontend/` PWA; `agent/` offline; `infra/` Terraform; `tests/` contratos, E2E, carga y caos.
2. Preparar entorno con `docs/runbooks/desarrollo-local.md`. No usar `.env` del PHP; el repo original es solo lectura.
3. Para un endpoint: definir permiso en `kl-authz`, registrar ruta `/v1` y alias PHP exacto en router del dominio, extraer `Principal` del authorizer y construir `TenantCtx`.
4. Toda SQL de negocio usa `ScopedQuery`/`scoped` con literal estático y marcadores `:tenant`, `:branch`; agregar prueba de RLS y caso de contrato con oro PHP. Para mutaciones sensibles, incluir `Idempotency-Key`, transacción, auditoría y outbox.
5. Ejecutar fmt, clippy, workspace tests, contrato y smoke. Documentar diferencias intencionales en `cambios-de-contrato.md` y revisar antes de cambiar un alias.
