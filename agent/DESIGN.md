# Diseño del agente local

## Límites y contrato

Una instancia representa exactamente un tenant y una sucursal. Las solicitudes cloud mantienen rutas y JSON del PHP y `/v1`: sobre `{success,message}`, `Idempotency-Key` UUID para operaciones versionadas, y los alias legados conservan HTTP 200 en errores de negocio. En la LAN, el agente expone salud, lecturas de menú y mesas, envío de comandas, listas de cocina y barra, cambios de estado, bloqueos y estáticos PWA. No abre rutas administrativas generales. Los clientes deben usar `config.local_agent_url` para llegar a la misma API local.

## Estados y datos

El monitor consulta `cloud_health_path` cada 5 s. Se declara offline tras 3 fallas seguidas y online tras 2 éxitos. Una solicitud fallida antes de superar el umbral recibe 503, evitando registrar dos veces una escritura incierta. SQLite usa WAL; `cache` contiene respuestas GET por ruta y usuario, `outbox` es append-only lógico con `id`, `idempotency_key`, `tenant_id`, `user_id`, `method`, `path`, `body`, `created_at`, `status`, `attempts`, `last_error`. `items` sirve la proyección de cocina/barra; `leases` vence a los 60 s. Las escrituras offline insertan outbox y actualizan proyección en una transacción.

Al reconectar se reenvía en orden `(created_at,id)` con el `Idempotency-Key` original. Los códigos 403/409/410/422 se guardan en `conflicts` para revisión, los 5xx y fallas de red se reintentan. El reintento debe respetar backoff exponencial. La reconciliación final debe refrescar las listas y la proyección desde la nube; los eventos WebSocket son avisos, no la fuente de verdad.

## Autenticación y seguridad

Se guarda el JWKS público de Cognito. En modo offline se aceptan solo tokens del emisor y cliente configurados, con tenant, sucursal y rol correspondientes, emitidos antes de la desconexión. La caducidad puede extenderse por `offline_auth_grace_hours` (8 h por defecto). Esto permite continuar el turno, pero una revocación de sesión o cambio de rol en la nube no se puede comprobar durante el corte. Limita físicamente el acceso a la LAN y reduce la gracia según la política del restaurante. Al volver la conexión, el servidor vuelve a decidir autorización y puede crear conflictos 403.

`allow_offline_payments=false` por defecto. Activarlo acepta el riesgo de cobros duplicados, pagos no capturados y discrepancias de caja: el agente no valida un procesador de pagos sin red. Requiere un proceso operativo y conciliación antes de usarse en producción.

## Trabajo de integración pendiente

El backend cloud debe proveer una credencial de sincronización renovable que permita reproducir la identidad original del usuario, sin almacenar el JWT de cada terminal en el outbox. El agente envía `X-KL-Tenant-Id`, `X-KL-Branch-Id` y `X-KL-Actor-User-Id` para esa futura integración; la nube solo debe confiar en ellos después de validar la credencial de sincronización. También deben cerrarse los contratos exactos de las listas de cocina/barra y la correspondencia entre IDs locales temporales y los IDs asignados por MySQL. Hasta entonces, la proyección local es provisional y una respuesta 403 de replay exige intervención. Los binarios musl y el flujo real PWA–agente–AWS requieren validación en un entorno con dependencias y targets instalados.
