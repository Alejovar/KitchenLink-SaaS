# KitchenLink SaaS

Reescritura multi-tenant del ERP de restaurante PHP: Rust 1.94, Lambdas por dominio, Aurora MySQL, Cognito, DynamoDB y API Gateway WebSocket; frontend PWA y agente local offline. El PHP original es referencia de solo lectura.

## Estado al 2026-12-02

Verificado localmente (nada de esto se ha ejecutado en AWS):

- `cargo test --workspace`: 147 pruebas, todas en verde. Incluye las de integración, que corren
  contra MySQL 8 y DynamoDB Local. `cargo clippy -D warnings` y `cargo fmt --check`, limpios.
- Contratos PHP↔Rust: 55 casos, 0 diferencias no aceptadas (`tests/contract`).
- E2E: el smoke con JWT y WebSocket pasa sus 7 pasos. En Playwright (`tests/e2e`), comanda en
  tiempo real del mesero a la cocina, y todas las pantallas por rol sin errores de consola.
- Puente PHP (`legacy-bridge/`): 10/10 casos contra el PHP 8.1 original, más la conversión RS256 (JWK→PEM).
- Build `cargo lambda --arm64`: 17 Lambdas, todas ELF AArch64, cada zip de 5 a 7 MB.
- Terraform 1.12: `fmt` y `validate` pasan en dev, staging y prod. `.gitlab-ci.yml` es YAML válido.
- Migración legada 01–07: idempotente y reversible, con el mismo esquema después del rollback.
- k6 local, polling vs WebSocket: `tests/load/RESULTS-local.md`.

**Nada se ha desplegado en AWS y no se aplicó ninguna migración a una BD real.**

## Mapa

`crates/` contiene tipos, permisos, datos, HTTP, eventos, observabilidad, JWT y biometría; `services/` las Lambdas; `tools/devserver/` la API local; `tools/routes/` genera el mapa de rutas para Terraform; `agent/` el proxy offline; `frontend/` la PWA; `legacy-bridge/` la sesión compartida con PHP; `db/` esquema y migración; `infra/` Terraform; `tests/` contratos, E2E, carga y caos. Las decisiones están en [ADR](docs/adr/) y la [arquitectura](docs/architecture/arquitectura.md). [CONVENTIONS](docs/CONVENTIONS.md) es el contrato común.

## Inicio rápido local

```sh
docker compose -f local/docker-compose.yml up -d
cp local/devserver.env.example .env.local
set -a; . ./.env.local; set +a
export KL_TEST_DATABASE_URL="$DATABASE_URL" KL_TEST_DDB_ENDPOINT="$KL_DDB_ENDPOINT"
cargo test --workspace
cargo run -p kl-devserver
```

En otra terminal, con semilla recién cargada: `python3 tests/contract/run.py compare --base-url http://127.0.0.1:3000 --dev-principal`. Ver [desarrollo local](docs/runbooks/desarrollo-local.md) para E2E, Playwright, fixtures y reinicio de la BD. La cabecera de principal inseguro solo existe para `KL_ENV=local`.

## Pruebas y despliegue

`cargo clippy --workspace --all-targets -- -D warnings`, `node --check` sobre JS, contratos y `tests/e2e/smoke.mjs`. `fmt_clippy` comprueba que `infra/terraform/routes.generated.json` coincida con `tools/routes/`. Hay [resultados locales de k6](tests/load/RESULTS-local.md) y un [modelo de volúmenes](docs/architecture/costos.md); carga y caos no se ejecutaron en AWS. El orden y gates de AWS están en [despliegue](docs/runbooks/despliegue.md); CI usa OIDC y requiere variables/roles previamente configurados.

## Pendientes

- Antes de crear recursos: AWS Budgets con alarma y estimado de costo aprobado. Luego aplicar en AWS y verificar en mx-central-1: arm64 en Lambda, RDS Proxy, EventBridge, Step Functions, tablas globales DynamoDB y emparejamiento Aurora Global con región secundaria; verificar precios y cuotas reales.
- Integrar credencial renovable de sincronización del agente offline.
- Revisar legalmente biometría, consentimiento, retención y transferencia internacional.
- Confirmar con negocio precio de modificadores y validación de pagos en caja; contratar proveedor PAC para CFDI.
- Comparar visualmente tickets impresos contra PHP.
- Probar en AWS la ruta `$default` y el modo Cognito del puente ya implementado y probado localmente en `legacy-bridge/`.
- Ejecutar carga y caos en AWS.
- Rotar o revocar la llave SSH que quedó en el historial del repo base, y corregir en el PHP de producción el bypass del login facial y los descriptores públicos.
- Terraform: migrar `hash_key` (deprecado en el proveedor AWS 6.x) a `key_schema` en las tablas DynamoDB.
- Verificar en AWS la exportación diaria de auditoría a S3 Object Lock; aprobar con el dueño el plazo legal y cualquier cambio a COMPLIANCE. Configurar en GitLab los *protected environments* de staging y prod: los tres roles OIDC confían en `main`.

**Consola de plataforma:** `/admin/` (superadmin) para dar de alta, cambiar de plan, suspender, exportar y dar de baja clientes; ver `frontend/README.md`.
