# KitchenLink SaaS — Convenciones compartidas (contrato entre componentes)

Este archivo es la fuente de verdad que comparten backend (Rust), frontend, infraestructura, agente offline y pruebas.
Si cambias algo aquí, actualiza todos los consumidores en el mismo cambio.

## 1. Estructura del repo

```
Cargo.toml                 workspace de Rust (resolver 3, rust-version 1.94)
crates/                    crates comunes
  kl-core                  ids, roles, errores, dinero, eventos de dominio, planes
  kl-authz                 claims, Principal, permisos y RLS
  kl-db                    acceso a datos con tenant obligatorio (sqlx MySQL), bloqueo optimista, idempotencia
  kl-obs                   tracing JSON y métricas EMF con etiqueta de tenant
  kl-http                  router de Lambda, sobre {success,message}, extracción del Principal del authorizer
  kl-events                publicación de eventos (EventBridge) y destinos de prueba
services/<nombre>/         una Lambda por dominio (binario `kl-<nombre>`): authorizer, auth, tenants, orders,
                           kitchen, cashier, inventory, reservations, attendance, billing, realtime, reports, directory
agent/                     agente offline-first (binario estático `kl-agent`)
db/migrations/             esquema destino (SQL numerado, solo hacia adelante, idempotente)
db/legacy/                 migración del esquema PHP a multi-tenant (forward.sql / rollback.sql por paso)
frontend/                  estáticos + PWA (servidos desde S3/CloudFront)
infra/terraform/           módulos y entornos
tests/contract/            casos de oro PHP vs Rust
tests/load/                k6
docs/                      adr/, runbooks/, architecture/, fase-0/
local/                     docker-compose para desarrollo local
```

## 2. Entornos y nombres (UNA sola cuenta AWS)

- Entornos: `dev`, `staging`, `prod` en la misma cuenta, aislados por prefijo de nombre, etiquetas, estado de Terraform propio y políticas IAM con condición por etiqueta `kl:env` (ver ADR-0003).
- Prefijo de recursos: `kl-{env}` y, si son por célula, `kl-{env}-{cell}` (célula inicial `c1`).
- Etiquetas obligatorias: `kl:project=kitchenlink`, `kl:env`, `kl:cell` (si aplica), `kl:component`, `kl:managed-by=terraform`.
- Región primaria: `mx-central-1`. Secundaria (espejo): variable `secondary_region`, valor propuesto `us-east-2`, **pendiente de verificar** (ADR-0002).

## 3. Variables de entorno de las Lambdas

| Variable | Uso |
|---|---|
| `KL_ENV` | dev/staging/prod |
| `KL_CELL_ID` | célula (`c1`) |
| `DATABASE_URL` | solo local (mysql://...) |
| `KL_DB_SECRET_ARN` | en AWS: secreto con `{host,port,username,password,dbname}`; host = endpoint de RDS Proxy |
| `KL_DDB_CONNECTIONS` | tabla de conexiones WebSocket |
| `KL_DDB_SESSIONS` | tabla de sesión única (`session_version` por usuario) |
| `KL_DDB_IDEMPOTENCY` | tabla de idempotencia |
| `KL_DDB_DIRECTORY` | directorio de tenants (slug → tenant, célula, estado, plan) |
| `KL_DDB_USAGE` | contadores de uso y rate limit por tenant |
| `KL_EVENT_BUS` | nombre del bus de EventBridge |
| `KL_COGNITO_USER_POOL_ID`, `KL_COGNITO_CLIENT_ID`, `KL_COGNITO_ISSUER` | autenticación |
| `KL_WS_ENDPOINT` | endpoint https de administración del WebSocket (para `PostToConnection`) |
| `KL_REPORTS_BUCKET`, `KL_REPORTS_QUEUE_URL` | reportes asíncronos |
| `KL_KMS_BIOMETRIC_KEY_ID` | clave KMS para descriptores faciales |
| `KL_STRIPE_SECRET_ARN` | secreto con `{api_key, webhook_secret}` |
| `KL_TENANT_PROVISION_SFN_ARN` | máquina de estados de alta de tenant |
| `RUST_LOG` | nivel de log |

Ninguna Lambda lee secretos de variables de entorno en texto plano: solo ARNs.

## 4. Identidad y claims

- Cognito User Pool por entorno. Username = `{tenant_slug}#{user}` (el usuario corto es único por tenant).
- Atributos personalizados: `custom:tenant_id` (UUID), `custom:branch_id` (int), `custom:role` (ver tabla), `custom:legacy_user_id` (int, id en tabla `users`).
- Grupos de Cognito = rol. Rol `superadmin` solo en el pool de plataforma (`tenant_id` = `00000000-0000-0000-0000-000000000000`).
- El authorizer devuelve en `requestContext.authorizer.lambda`:
  `tenant_id, branch_id, user_id, role, role_id, session_version, cell, plan`.

| role (string) | role_id legado | Descripción |
|---|---|---|
| `manager` | 1 | gerente |
| `waiter` | 2 | mesero |
| `kitchen` | 3 | jefe de cocina |
| `hostess` | 4 | hostess |
| `bar` | 5 | encargado de barra |
| `cashier` | 6 | cajero |
| `superadmin` | — | plataforma |

Sesión única: tabla `KL_DDB_SESSIONS` con `pk = USER#{tenant_id}#{user_id}`, atributo `session_version` (número). Cada login la incrementa y la incluye en el token emitido por `/v1/auth/login` (claim `kl_sv` vía Pre Token Generation). El authorizer rechaza si el token trae `kl_sv` distinto.

## 5. HTTP

- Base: `https://api.{dominio}` (por célula: `https://api-c1.{dominio}`); el frontend obtiene la URL de `/config.json`.
- Autenticación: `Authorization: Bearer <id_token>`.
- Idempotencia: header `Idempotency-Key` (UUID v4) obligatorio en operaciones que crean o cobran (`send_order`, `process_payment`, `open_shift`, `close_shift`, alta de tenant, webhooks).
- Sobre de respuesta compatible con PHP: `{"success": bool, "message": string, ...campos}`.
  En Rust: errores de negocio = HTTP 4xx con `success:false`; donde el PHP devolvía HTTP 200 + `success:false`, la ruta legada conserva ese comportamiento (ver `tests/contract`).
- Rutas: `/v1/{dominio}/...`. Cada ruta migrada expone además el alias legado exacto del PHP (por ejemplo, `POST /src/api/orders/lock_table.php`), para que el frontend existente funcione sin cambios durante el strangler.
- Errores con código: `{"success":false,"message":"...","code":"TABLE_LOCKED"}`.

## 6. Eventos de dominio (EventBridge)

- Bus: `kl-{env}-bus`. `source = "kitchenlink.{dominio}"`. `detail-type` = nombre del evento.
- `detail` siempre: `{"tenant_id","branch_id","event_id"(uuid),"occurred_at"(RFC3339),"actor_user_id","data":{...}}`.

| detail-type | Emisor | Estaciones destino |
|---|---|---|
| `table.opened`, `table.updated`, `table.closed` | orders/cashier | waiter (dueño), manager, cashier, hostess |
| `table.locked`, `table.unlocked` | orders | waiter, manager |
| `order.sent` | orders | kitchen y/o bar (según área), waiter dueño |
| `item.status_changed` | kitchen | waiter dueño, kitchen o bar, manager |
| `item.cancelled`, `item.moved` | orders | kitchen, bar, waiter |
| `prebill.requested`, `prebill.cancelled` | cashier/orders | cashier, waiter |
| `payment.completed` | cashier | cashier, waiter, manager |
| `shift.opened`, `shift.closed` | cashier | todos |
| `menu.stock_changed` | inventory/orders | waiter, manager |
| `reservation.changed`, `waitlist.changed` | reservations | hostess, manager |
| `tenant.provisioned`, `tenant.suspended`, `tenant.deleted` | tenants | — (plataforma) |
| `report.ready` | reports | solicitante |

## 7. WebSocket (tiempo real)

- URL: `wss://ws.{dominio}` (por célula). Autenticación en `$connect` con query `?token=<id_token>` (el navegador no permite headers en WebSocket).
- Mensajes del cliente:
  - `{"action":"subscribe","stations":["kitchen"]}`. Estaciones válidas: `waiter`, `kitchen`, `bar`, `cashier`, `manager`, `hostess`. `waiter` se resuelve a `waiter:{user_id}` en el servidor (RLS).
  - `{"action":"ping"}` → el servidor responde `{"type":"pong","ts":<ms>}`.
- Mensajes del servidor: `{"type":"event","event":"<detail-type>","topic":"<station>","data":{...},"event_id":"...","ts":<ms>}`.
- Topic interno: `t#{tenant_id}#b#{branch_id}#s#{station}`. Tabla de conexiones: `pk = connectionId`, GSI `topic-index` (pk `topic`), TTL `expires_at` = conexión + 2 h.
- El cliente: ping cada 30 s, reconexión con backoff exponencial y jitter (1 s → 30 s) y, **tras cada reconexión, reconsulta por REST** (la BD es la fuente de verdad; los eventos solo invalidan).

## 8. Datos

- MySQL 8 / Aurora MySQL 3, InnoDB, utf8mb4, timestamps en UTC.
- Todas las tablas de negocio llevan `tenant_id CHAR(36) NOT NULL` y `branch_id INT NOT NULL`; las llaves únicas incluyen `tenant_id`.
- Acceso a datos solo vía `kl-db::TenantScoped`: el SQL debe contener `tenant_id = ?` y el tenant se enlaza automáticamente (ver ADR-0005).
- Bloqueo optimista: columna `version INT NOT NULL DEFAULT 0`; actualización `... WHERE id=? AND tenant_id=? AND version=?`.
- S3: `s3://kl-{env}-data/{tenant_id}/{reports|exports|photos}/...`, cifrado SSE-KMS.

## 9. Construcción

- Lambdas: `cargo lambda build --release --arm64 --output-format zip -p <crate>` → `target/lambda/kl-<servicio>/bootstrap.zip`.
- Terraform consume esos zips desde la variable `lambda_artifacts_dir` (por defecto `../../target/lambda`).
