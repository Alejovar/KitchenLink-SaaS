# ADR 0014: Strangler

> **Superada por ADR-0026 (2026-12-08):** el sistema PHP se retiró por completo; ya no hay puente, alias `.php` ni rutas legadas.

## Contexto

El frontend legado necesita seguir usando rutas PHP mientras se migran dominios.

## Decisión

`tools/routes/src/main.rs` genera `infra/terraform/routes.generated.json` desde los routers. `infra/terraform/envs/*/main.tf` entrega las rutas `/v1` y los alias PHP exactos a Rust; `$default` apunta al PHP. `legacy-bridge/kl_bridge.php` traduce el ID token a sesión PHP para el tenant piloto; `services/directory/src/lib.rs` activa `legacy_bridge` en `config.json` según `KL_LEGACY_BRIDGE_TENANT` y `frontend/public/src/js/kl/auth.js` escribe la cookie solo en ese caso. Exigir contratos de oro por ola.

## Alternativas descartadas

Corte total; prefijos aproximados.

## Consecuencias

Proteger el origen PHP por separado y retirar ruta default solo tras verificar cada ola.

## Estado

Enrutamiento, puente y cookie implementados; puente probado localmente. Falta probar `$default` y el modo Cognito en AWS.
