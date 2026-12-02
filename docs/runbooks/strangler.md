# Strangler: convivencia PHP ↔ Rust

## Enrutamiento

- Las rutas de API Gateway se **generan** desde los routers de Rust:
  `cargo run -q -p kl-routes > infra/terraform/routes.generated.json`. El job `fmt_clippy` del CI
  falla si el archivo versionado no coincide con el generado.
  - `migrated_legacy_routes`: las rutas `/v1/...` exactas y los alias `ANY /src/api/...php` de cada
    Lambda. Usan el authorizer.
  - `extra_public_routes`: login, refresh, face-login, webhook de Stripe, `config.json` y health.
- La ruta `$default` (o el comportamiento por defecto de CloudFront) apunta al origen PHP. Todo lo
  que no se migró sigue yendo al PHP sin cambios.
- **Por olas:** una ruta pasa a Rust solo si `tests/contract` (PHP vs Rust) coincide. Para devolver
  una ruta al PHP, se quita su alias del router y se regenera el mapa.

## Sesión compartida

`legacy-bridge/` (ver su README) traduce el ID token a `$_SESSION` del PHP con
`auto_prepend_file`, sin tocar el código PHP. Respeta la sesión única con `kl_sv` y solo aplica al
tenant piloto.

## Protección del origen PHP

`$default` no pasa por el Lambda authorizer. El PHP sigue aplicando su propio `check_session.php`,
ahora alimentado por el puente. Además:

- El origen PHP solo es accesible desde CloudFront o API Gateway: un security group o un
  encabezado secreto de origen guardado en Secrets Manager (nunca en el código).
- Nunca se acepta `tenant_id` del cuerpo. El PHP es mono-tenant y el puente rechaza otros tenants.

## Verificado localmente (2026-12-01)

- Contratos PHP↔Rust: 55 casos, 0 diferencias no aceptadas.
- Puente: 10/10 casos contra el PHP 8.1 legado, más la conversión RS256 JWK→PEM.
- PWA contra kl-devserver: todas las pantallas por rol sin errores (`tests/e2e/pages_check.js`).

## Pendiente en AWS

- Probar `$default` hacia el origen PHP y el puente en modo `cognito`.
- Configurar `KL_LEGACY_BRIDGE_TENANT` en el entorno de `kl-directory` para el piloto: `infra/terraform/envs/*/main.tf` aún no la entrega, así que `config.json` devolvería `legacy_bridge: false`.
- Definir el orden de las olas con negocio. Al terminar, seguir `retiro-php.md`.
