# KitchenLink → SaaS en Rust/AWS — Fase 0: Descubrimiento

- Fecha: 2026-12-01
- Fuente: repo base `KitchenLink` (rama `main`, 238 commits). **Solo lectura**: no se modificó nada en el repo base.
- Destino: repo nuevo (pendiente de crear). Este documento va en `docs/fase-0/` del repo nuevo.

---

## 1. Inventario del sistema actual

### 1.1 Stack y despliegue
| Pieza | Estado actual |
|---|---|
| Backend | PHP 8.1, `mysqli` sin framework. Cada archivo es un endpoint; sesión PHP nativa (`$_SESSION`) |
| Web | nginx + php-fpm en un contenedor (`Dockerfile`, `docker/nginx.conf`, `docker/start.sh`) |
| BD | MySQL 8 (`docker/init.sql`, 21 tablas) + 3 migraciones sueltas (`migration_waste.sql`, `migration_facial_attendance.sql`, `migration_users_autoincrement.sql`) |
| Frontend | JS vanilla (`src/js/*`, 31 archivos), páginas PHP (`src/php/*.php`), `manifest.json` (PWA mínima) |
| Tiempo real | Polling con `setInterval` (ver 1.5) |
| CI/CD | GitLab: lint, PHPUnit (~133 pruebas con mocks), build Docker, despliegue por SSH a VM (staging automático, prod manual) y credenciales dinámicas de BD desde Vault |
| Pruebas | `KitchenLink-Tests/` (PHPUnit con conexión mock), `selenium-tests/` (pytest, sin versionar), `documentation/KitchenLink_Casos_de_Prueba.xlsx` |

### 1.2 Endpoints (83 archivos en `src/api`, más los handlers de `src/php`)
| Módulo | Endpoints | Archivos clave | Rol que lo usa |
|---|---|---|---|
| Órdenes / TPV mesero | 24 | `orders/tpv/send_order.php`, `orders/lock_table.php`, `renew_lock.php`, `unlock_table.php`, `create_table.php`, `get_tables.php`, `get_server_profile.php`, `pending_orders/*`, `advanced_options/*` (mover, cancelar, cambiar mesa, mesero o comensales, `verify_manager`) | mesero, gerente |
| Cocina | 3 | `kitchen/get_kitchen_orders.php`, `update_item_status.php`, `get_kitchen_history.php` | jefe de cocina |
| Barra | 3 | `bar/*` (espejo de cocina) | encargado de barra |
| Caja | 14 | `cashier/process_payment.php`, `set_prebill_requested.php`, `cancel_prebill.php`, `get_open_accounts.php`, `get_ticket_data.php`, `history_reports/*` (abrir o cerrar turno, reportes, búsqueda de tickets) | cajero, gerente |
| Gerente: menú | 11 | `manager/menu/*` (categorías, productos, modificadores, 85/86) | gerente |
| Gerente: usuarios | 5 | `manager/users/*` (incluye `save_face.php`) | gerente |
| Gerente: reportes y mermas | 2 | `manager/reports/reports_api.php`, `manager/waste/waste_api.php` (multiplexados por `action`) | gerente |
| Reservaciones, lista de espera y mesas físicas | 14 | `add_reservation.php`, `seat_client.php`, `*_waitlist.php`, `get_available_tables.php`, `cleanup_tables.php` | hostess |
| Checador | 3 (+3 duplicados en `src/attendance/`) | `attendance/*` | público (tablet) y gerente |
| Rostro | 2 | `face/get_descriptors.php`, `face/facial_login.php` | **público** |
| Auth y utilidades (`src/php`) | 7 | `login_handler.php`, `logout.php`, `register_handler.php`, `ajax_check_notifications.php`, `deploy_db.php`, `test_connection.php`, `generar_hash.php` | mixto |

Contrato típico: `POST` con JSON y respuesta `{success, message, ...}`. Los errores suelen devolver **HTTP 200 con `success:false`** (por ejemplo, `send_order.php`). Este comportamiento debe preservarse o versionarse en los contratos de oro.

### 1.3 Datos: 21 tablas, más 1 tabla y 6 columnas añadidas por migraciones
| Dominio | Tablas | Motor | Notas |
|---|---|---|---|
| Operación viva | `restaurant_tables`, `orders`, `order_details` | **MyISAM** (`orders` es InnoDB) | `restaurant_tables` es la ocupación activa: la fila **se borra al cobrar**. `order_details` lleva el estado del ítem, la merma (columnas de la migración) y la bandera `notified_waiter` |
| Menú | `menu_categories`, `products`, `modifier_groups`, `modifiers` | **MyISAM** | `stock_quantity` NULL = infinito; `is_available`/`is_active` = 85/86 |
| Historial | `sales_history`, `sales_history_details`, `kitchen_production_history`, `bar_production_history` | InnoDB | Desnormalizado (copia nombres y precios). `sales_history.payment_methods` es JSON en `longtext` |
| Caja | `cash_shifts` | InnoDB | **Un solo turno OPEN global**: es el "interruptor" de toda la operación |
| Reservaciones | `tables` (mesas físicas), `reservations`, `reservation_tables`, `reservations_history`, `waiting_list`, `waiting_list_history` | Mixto (lista de espera en MyISAM) | `tables` ≠ `restaurant_tables`: son dos modelos de "mesa" que no se relacionan |
| Identidad | `users`, `roles`, `login_attempts` | InnoDB | `users.session_token` (sesión única) y `users.face_descriptor` (TEXT con JSON de 128 floats) |
| Checador | `attendance_records` (migración) | InnoDB | |

Charset mixto: `latin1_swedish_ci` (menú y órdenes) y `utf8mb4`. Hay muy pocas FK declaradas: casi toda la integridad la lleva la aplicación.

### 1.4 Reglas de negocio y dónde viven
| Regla | Implementación actual | Observación para Rust |
|---|---|---|
| Sesión única | `login_handler.php` genera `session_token`; `check_session.php` lo compara contra la BD **en cada request** | Pasa a Cognito más un `session_version` por usuario en DynamoDB, revisado en el authorizer (con caché corta) |
| RLS del mesero | `get_tables.php`: si `rol_id != 1`, filtra `assigned_server_id = user_id` | Hoy está **solo en algunos endpoints**: 33 endpoints con sesión no revisan el rol. Hay que reforzarlo en la capa de datos |
| Bloqueo por mesa | `lock_table.php`: lectura y luego `UPDATE` con un *lease* de 60 s y robo del bloqueo al caducar | Es una carrera (TOCTOU) sobre MyISAM. Se reemplaza por un `UPDATE ... WHERE version = ?` condicional, o por un lease en DynamoDB con escritura condicional |
| Estados de ítem | Enum `PENDIENTE → EN_PREPARACION → LISTO → COMPLETADO` (+`CANCELADO`), con `preparation_area` COCINA/BARRA según la categoría | Máquina de estados tipada en Rust |
| Inventario 85/86 | `send_order.php`: lee el stock y luego escribe `current - qty` | **Lost update** posible. Se reemplaza por `UPDATE ... SET stock = stock - ? WHERE stock >= ?` |
| Turno de caja como precondición | `cash_shifts WHERE status='OPEN'` en el login del mesero, en el bloqueo y en el envío de orden | Pasa a ser por tenant y sucursal |
| Pre-cuenta bloquea edición | `pre_bill_status = 'REQUESTED'` impide agregar | Se mantiene |
| Cierre de cuenta | `process_payment.php`: copia a `sales_history*` y **borra** `order_details`, `orders` y `restaurant_tables` | Hoy no es atómico (MyISAM). En el destino se cierra la orden con estado e historial, sin borrar en caliente |
| Zona horaria | Conexión `-05:00`, `send_order` en UTC, `cleanup_tables` en `America/Mexico_City` | Todo en UTC más la zona del tenant |

### 1.5 Tiempo real hoy (insumo para la Fase 8: polling contra WebSocket)
| Pantalla | Intervalo |
|---|---|
| Mesas del mesero (`orders.js`), pendientes, cocina, barra | 5 s |
| Notificaciones del mesero (`notifications.js`) | 7 s |
| Caja (`cashier.js`) | `POLLING_INTERVAL_MS` |
| TPV (`tpv.js`): productos y renovación del lock | variable |

Ejemplo: un restaurante con 10 terminales genera unas 7,200 requests/h de polling, cada una con una consulta de sesión a la BD.

---

## 2. Hallazgos críticos en el sistema actual (seguridad)

Los anoto porque **siguen activos en producción** y porque el diseño nuevo **no debe heredarlos**.

| # | Severidad | Hallazgo | Evidencia | Acción sugerida (en el repo base o en la infraestructura, a tu criterio) |
|---|---|---|---|---|
| S1 | **Crítica** | **Bypass de autenticación facial**: `facial_login.php` es público y crea una sesión completa para cualquier `user_id` que reciba. El matching ocurre solo en el navegador. Cualquiera puede entrar como gerente con un `curl` | `src/api/face/facial_login.php:15-70` | Desactivar el login facial ya o exigir un segundo factor (PIN) |
| S2 | **Crítica** | `get_descriptors.php` es público y devuelve nombre y descriptor biométrico de todos los usuarios activos | `src/api/face/get_descriptors.php` | Restringir de inmediato (biometría expuesta) |
| S3 | **Crítica** | Llave SSH privada `id_rsa_kitchen` versionada del 2026-03-10 al 2026-06-26; sigue en el historial de git (commit `357e8e8`) | `git show 357e8e8` | **Rotarla** y revocarla en las VMs. Borrarla del árbol no la quita del historial |
| S4 | Alta | `deploy_db.php` es accesible por HTTP (nginx sirve cualquier `.php`), tiene el token escrito en el código y ejecuta `multi_query` de migraciones | `src/php/deploy_db.php:10` | Eliminarlo del webroot y rotar |
| S5 | Alta | `init.sql` incluye hashes bcrypt reales y `session_token` vigentes de usuarios; `generar_hash.php` tiene una contraseña en claro | `docker/init.sql:527-542`, `src/php/generar_hash.php` | Cambiar esas contraseñas e invalidar tokens. No usar estos datos como semilla |
| S6 | Media | Vault se consulta por **HTTP en claro** a una IP pública | `.gitlab-ci.yml:106,217` | TLS en Vault |
| S7 | Media | `db_connection.php` devuelve el error de conexión y el usuario de BD al cliente | `src/php/db_connection.php:14-18` | |
| S8 | Media | `test_connection.php`, `register_handler.php` (acepta la contraseña de cualquier gerente como autorización) y `cleanup_tables.php` (cron que exige sesión, por lo que nunca corre como cron) quedan expuestos o rotos | | |
| S9 | Media | Las "transacciones" de `send_order` y `process_payment` no son atómicas: escriben en tablas MyISAM, así que un fallo a la mitad deja la orden o el cobro a medias | `init.sql` (ENGINE) | La migración a Aurora debe convertir todo a InnoDB |
| Q1 | Calidad | El `unit-test-job` de CI solo comprueba que existan archivos y escribe un `junit.xml` fijo con 0 fallas | `.gitlab-ci.yml:24-50` | Solo el job de PHPUnit es una prueba real |

> No toqué nada de esto porque el repo base es intocable. S1, S2 y S3 no dependen de la reingeniería: conviene atenderlos esta semana.

---

## 3. Riesgos de la migración

| Riesgo | Impacto | Mitigación |
|---|---|---|
| Dos modelos de mesa (`tables` y `restaurant_tables`) y borrado de filas vivas al cobrar | Al pasar a multi-tenant, sin historial de ocupación, se pierden auditoría y reportes | Modelo nuevo: `tables` (física), `table_sessions` (ocupación con `version`) y `orders` con estado. Requiere tu aprobación del esquema |
| MyISAM → InnoDB | Cambia semántica de locks y rendimiento | Convertir en la copia de migración y medir con los casos de oro |
| Contratos JSON implícitos (HTTP 200 con `success:false`, campos ad hoc) | Romper el frontend durante el strangler | Capturar casos de oro por endpoint **antes** de migrar cada módulo |
| Lógica en el cliente (matching facial, cálculos de cambio y propina en `cashier.js`/`tpv.js`) | La seguridad y los totales dependen del navegador | Recalcular totales siempre en el servidor; rediseñar el checador (sección 5) |
| `latin1` en menú y órdenes | Mojibake al migrar | Conversión explícita a utf8mb4 con verificación por checksum |
| Turno global de caja | Bloquea la operación multi-sucursal | `cash_shifts` por tenant y sucursal |
| Alcance total (9 fases, SaaS completo, offline-first, multi-región) | Es mucho más que un "port" | Ver la estimación honesta en la sección 6 |
| Cuotas de API Gateway WebSocket, disponibilidad de servicios en mx-central-1, precios | No verificados aún | Lista de verificación en la sección 7; nada se crea sin Budget y aprobación |

---

## 4. Plan de migración por módulo (strangler)

El orden se eligió por dependencia y riesgo. Mientras dure la migración, API Gateway enruta por prefijo de ruta al Rust nuevo o al PHP actual.

| Ola | Módulo | Depende de | Por qué en este orden | Contratos de oro |
|---|---|---|---|---|
| 0 | Plataforma: tenant, Cognito, authorizer, capa de datos con tenant obligatorio | — | Todo lo demás la usa | — |
| 1 | Auth y sesión única (`login_handler`, `logout`, `check_session`) | 0 | Lo valida todo y da puente de sesión con el PHP (cookie y JWT conviviendo) | 4 |
| 2 | Menú de lectura (`tpv/get_*`, `search_products`, `MenuModel`) | 1 | Solo lectura, de bajo riesgo; prueba el pipeline completo | 5 |
| 3 | Mesas y lock (`get_tables`, `create_table`, `lock/renew/unlock`) | 1 | Introduce `version`, RLS y la ocupación nueva | 6 |
| 4 | **Envío de comanda** (`send_order`) + cocina y barra (`kitchen/*`, `bar/*`, `pending_orders/*`) | 2, 3 | Es el núcleo transaccional y el primer productor de eventos de tiempo real | 10 |
| 5 | Tiempo real: WebSocket que reemplaza el polling de 4 pantallas | 4 | Necesita eventos de dominio de la ola 4 | — |
| 6 | Opciones avanzadas (mover, cancelar, cambiar mesero o mesa, `verify_manager`) | 3, 4 | Reglas finas con permisos de gerente | 9 |
| 7 | Caja y turnos (`cashier/*`, `history_reports/*`, tickets) | 4 | Dinero: es la ola con más pruebas | 14 |
| 8 | Gerente: menú y usuarios (CRUD, 85/86) | 1 | CRUD simple; los usuarios pasan a Cognito | 16 |
| 9 | Reservaciones y lista de espera | 1 | Independiente; buen candidato para delegar | 14 |
| 10 | Mermas y reportes (asíncronos: SQS, Step Functions, S3) | 7 | Salen de la ruta síncrona | 2 (multi-action) |
| 11 | Checador y rostro (con rediseño de privacidad) | 1 | Requiere revisión legal (sección 5) | 5 |
| 12 | Retiro del PHP | todas | | |

---

## 5. Checador facial: propuesta preliminar (para revisión legal)

- **Datos**: el descriptor facial es un **dato personal sensible** (biométrico). Bajo la LFPDPPP de México requiere consentimiento expreso y por escrito.
- **Propuesta técnica**:
  1. Consentimiento explícito por empleado, versionado y revocable, con fecha y versión del aviso guardados.
  2. Matching **en el servidor** (Lambda), contra los descriptores **solo del tenant y la sucursal**. El cliente envía un descriptor recién calculado y nunca recibe los de otros.
  3. Descriptores cifrados con una KMS CMK por tenant (cifrado a nivel de campo), sin imágenes.
  4. Login facial **solo como segundo factor** (rostro + PIN) o solo para el checador, nunca como credencial única. Prueba de vida mínima.
  5. Retención: borrado automático al dar de baja al empleado más N días (a definir con el abogado); exportación y borrado a petición.
  6. Auditoría inmutable de cada alta, uso y borrado.
- **Para el abogado**: base legal y aviso de privacidad; si se requiere el consentimiento por escrito o basta uno electrónico; plazo de retención; transferencia a AWS (encargado) y a la región secundaria (¿fuera de México?); responsabilidades entre el SaaS (encargado) y el restaurante (responsable); uso de la asistencia con fines laborales (LFT).

---

## 6. Estimación honesta de esfuerzo

Supuestos: 1 desarrollador senior con asistencia de IA (Claude + Codex) a tiempo completo, sin equipo de QA ni DevOps aparte. Rango en semanas efectivas.

| Fase | Contenido | Semanas |
|---|---|---|
| 1 Fundaciones | Workspace, crates comunes, Terraform base (red, datos, cómputo, borde, observabilidad), OIDC GitLab→AWS, hello-world con authorizer | 3–5 |
| 2 Plataforma multi-tenant | Tenant, Cognito, capa de datos con tenant obligatorio y pruebas, alta por Step Functions, límites por plan | 4–6 |
| 3 Núcleo transaccional | Olas 1–4 + 6, con contratos de oro | 6–9 |
| 4 Tiempo real | WebSocket, cliente JS, retiro del polling | 2–4 |
| 5 Resto de módulos | Olas 7–11 | 6–10 |
| 6 Negocio SaaS | Stripe, medición, superadmin, auditoría | 4–6 |
| 7 Resiliencia y offline | Células, región espejo, failover, agente Rust y PWA offline | 6–10 (el offline-first con resolución de conflictos es lo más incierto) |
| 8 Calidad y costos | k6, caos, costo por tenant | 2–3 |
| 9 Cierre | Retiro del PHP, runbooks | 1–2 |
| **Total** | | **34–55 semanas (~8–13 meses)** |

Lo más caro e incierto: el offline-first (sincronización bidireccional de órdenes y cobros con conflictos), la región espejo y el Stripe con periodos de gracia. **Recomendación**: un MVP SaaS con las fases 1–5 y lo mínimo de la 6 (Stripe básico) antes de invertir en la 7.

---

## 7. Lo que hay que verificar en documentación oficial antes de la Fase 1

Nada de esto lo afirmo sin verificar. Debe revisarse en la documentación de AWS y anotar la fecha de consulta en la ADR correspondiente.

1. **AWS Regional Services List** para `mx-central-1` (México Central): Lambda arm64 con `provided.al2023`, API Gateway HTTP y WebSocket, Cognito User Pools, Aurora MySQL Serverless v2, RDS Proxy, DynamoDB (incluidas tablas globales), EventBridge, SQS, Step Functions, IoT Core, WAF, KMS y Secrets Manager. Si falta alguno, decidir: región alterna (`us-east-2` o `us-west-2`) o sustituto.
2. **Aurora Global Database**: qué regiones pueden ser secundarias de `mx-central-1`.
3. **Cuotas de API Gateway WebSocket** (conexiones nuevas por segundo, duración máxima de conexión, timeout por inactividad, tamaño de mensaje) en *Service Quotas* para esa región, y **cuotas de IoT Core** como alternativa.
4. **Cuotas de Cognito** (usuarios por pool, solicitudes por segundo en `InitiateAuth`) para decidir entre un pool por plataforma o por célula.
5. **Precios** (AWS Pricing Calculator, región elegida): Lambda arm64, API GW HTTP y WebSocket (mensajes y minutos de conexión), Aurora Serverless v2 (ACU mínima), RDS Proxy, DynamoDB on-demand, CloudFront y WAF, NAT (para justificar los VPC endpoints) y los propios VPC endpoints (cuestan por hora y por AZ).
6. Versiones actuales de `cargo-lambda`, `lambda_http`, `lambda_runtime`, `aws-sdk-rust` y `sqlx` (con modo offline, para no necesitar una BD viva al compilar).

---

## 8. Decisiones que necesito de ti (punto de control de la Fase 0)

1. **Repo nuevo**: ¿nombre, ruta local y remoto (GitLab)? Ahí van este documento, las ADR y la Fase 1.
2. **Hallazgos S1–S3**: ¿los atiendes tú en el sistema actual? Yo no toco el repo base.
3. **Esquema destino**: ¿apruebas el principio general (InnoDB, utf8mb4, UTC, `tenant_id` + `branch_id` en todas las tablas, `table_sessions` con `version`, órdenes que no se borran al cobrar)? El DDL concreto se presentará en la Fase 2 para aprobación aparte.
4. **Alcance**: ¿MVP primero (fases 1–5 + Stripe básico) o el plan completo de 9 fases en orden?
5. **Región**: ¿confirmas `mx-central-1` como preferida, sujeta a la verificación del punto 7.1?
6. **Delegación a Codex**: propuesta. Yo diseño, escribo las ADR, la capa de datos con tenant y la autorización, y reviso todo. Codex toma tareas acotadas y verificables: esqueletos de crates, módulos de Terraform, endpoints CRUD (menú, reservaciones, lista de espera), captura de casos de oro y scripts k6.
7. **Cuenta AWS**: ¿ya existe una organización o cuentas dev, staging y prod? En la Fase 1 lo primero que se crea es **AWS Budgets con alarma**, y solo con tu aprobación y un estimado.
