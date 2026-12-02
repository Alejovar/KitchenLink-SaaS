# Seguridad: hallazgos del PHP y respuesta del diseño

| Hallazgo | Respuesta en SaaS |
|---|---|
| S1: login facial aceptaba user_id | Matching en servidor, PIN, nonce único y CUSTOM_AUTH. |
| S2: endpoint público exponía descriptores | Plantillas cifradas, aisladas y nunca enviadas al cliente. |
| S3: llave SSH privada en historial | **Rotar y revocar la llave en el repo base y VMs**; borrarla del árbol no basta. |
| S4: migrador HTTP y token en código | Migraciones solo por operador/CI restringido; secretos en Secrets Manager. |
| S5: hashes y tokens reales en SQL | Seeds sintéticos; invalidar credenciales y sesiones antiguas. |
| S6: Vault por HTTP | OIDC GitLab→AWS y Secrets Manager; ningún secreto permanente de CI. |
| S7: error de BD expuesto | Error público genérico y detalle redacted en logs. |
| S8: herramientas expuestas o rotas | Rutas administrativas con autorización; tareas por scheduler. |
| S9: MyISAM y cobros parciales | InnoDB, transacciones, idempotencia y outbox. |

La ruta `$default` al PHP conserva la superficie antigua mientras exista: proteger su origen y verificar cada alias antes de retirarlo. Una sola cuenta AWS comparte cuotas y radio de error; revisar políticas IAM OIDC y etiquetas. La revocación Cognito puede tardar hasta el TTL de caché del authorizer (60 s). Auditoría: exportación diaria a S3 Object Lock (GOVERNANCE por defecto; COMPLIANCE y el plazo legal están pendientes de aprobación).

## Revisión de seguridad 2026-12-02

Herramientas: Semgrep OSS (`--metrics=off`, 17 rulesets; `p/yaml` falló y `p/python` no cubrió archivos), `cargo audit` (RustSec), revisión manual y dos sondas dinámicas nuevas en `tests/security/`.

| Hallazgo | Corrección | Verificación |
|---|---|---|
| XSS almacenado sistémico (246 interpolaciones en `innerHTML`): un nombre de producto robaba el token, incluido el del superadmin | `esc()` en todo el frontend; scripts inline movidos a archivos; CSP sin `unsafe-inline` en scripts; SRI en CDNs | `xss_probe.js`: 42 elementos inyectados antes → 0 después, 0 violaciones CSP |
| Alta de usuario con rol 99 (superadmin) por un gerente | `users.rs` rechaza `SuperAdmin` | prueba unitaria |
| Webhook Stripe con secreto vacío | `verify_signature` rechaza secreto vacío | `empty_secret_never_verifies` |
| `dev_principal` dependía de una sola variable | exige `KL_ENV=local` **y** `KL_DEV_INSECURE_AUTH=1` | `dev_auth_requires_local_env_and_flag` |
| Frontend y API en orígenes distintos, sin CORS | mismo origen: CloudFront enruta `/v1/*`, `/src/api/*` y `/config.json` al HTTP API; `x-forwarded-host` lo fija una CloudFront Function | Terraform validate (3 envs) |
| Sin encabezados de seguridad | política CloudFront: CSP, HSTS 1 año, DENY, nosniff, Referrer-Policy, Permissions-Policy (el devserver envía la misma CSP) | browser/pages/xss checks |
| Sin logs de acceso de API | logs HTTP/WS con formato explícito sin query string ni encabezados (el token WS va en `?token=`) | Terraform validate |
| Dependencias: hyper 0.14 / rustls 0.21 del SDK AWS, rusqlite viejo | `default-https-client` (rustls 0.23), rusqlite 0.43; job `dependency_audit` en CI | `cargo audit`: 0 vulnerabilidades |
| Puente PHP: `include` con ruta derivada de `DOCUMENT_ROOT` y md5 | `realpath` + verificación de raíz; sha256 | `bridge_test.py` 10/10 |

Controles permanentes: `crates/kl-db/tests/system_ctx_allowlist.rs` (los contextos de sistema solo en archivos aprobados) y `tests/security/cross_tenant_probe.py` (4 roles del tenant B, 187 rutas, 6432 llamadas con ids de A: 0 fugas, 0 filas de A modificadas, con control positivo).

Riesgos aceptados o pendientes de decisión: DynamoDB con cifrado propiedad de AWS (CMK = costo); `chrono`/`chrono-tz` y `pin-utils` sin mantenimiento y `lru` (unsound, interno de aws-sdk-s3); CloudFront con certificado por defecto (TLS 1.0 mínimo hasta usar dominio + ACM con `TLSv1.2_2021`); `style-src 'unsafe-inline'` (estilos inline del frontend heredado); enrutamiento multi-célula en una sola distribución.
