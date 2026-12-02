# kl-agent

Agente local para una sucursal. Atiende terminales en la LAN, conserva lecturas recientes en SQLite y registra escrituras durante una interrupción. Configura `config.local_agent_url` de cada terminal con `http://<ip-del-agente>:8787`. El equipo debe tener acceso restringido a la LAN y un volumen persistente para `data_dir`.

## Compilación

El paquete usa `rustls` en reqwest y `rusqlite` con SQLite integrado (`bundled`); no requiere OpenSSL de sistema. Para producir binarios estáticos, instala los targets `x86_64-unknown-linux-musl` y `aarch64-unknown-linux-musl` y compila con `cargo build --release -p kl-agent --target <target>`. En ARM puede hacer falta un compilador C cruzado para SQLite integrado. Verifica el binario con `file` y `ldd` en el entorno de construcción.

## Configuración

Crea `agent/config.toml` a partir de este ejemplo con valores propios del entorno; no guardes tokens en el archivo:

```toml
tenant_id = "00000000-0000-0000-0000-000000000001"
branch_id = 1
cloud_api_base = "https://api.example.invalid"
listen_addr = "0.0.0.0:8787"
data_dir = "/var/lib/kl-agent"
static_dir = "/opt/kitchenlink/pwa"
cognito_issuer = "https://cognito-idp.mx-central-1.amazonaws.com/example-pool"
cognito_client_id = "example-client"
cloud_health_path = "/health"
allow_offline_payments = false
offline_auth_grace_hours = 8
```

`KL_AGENT_CONFIG` elige el archivo. Cada campo se puede sobrescribir con `KL_AGENT_<NOMBRE>` en mayúsculas, por ejemplo `KL_AGENT_DATA_DIR` o `KL_AGENT_TENANT_ID`. El token de servicio para reenviar escrituras se entrega en tiempo de ejecución con `KL_AGENT_SYNC_BEARER_TOKEN`; nunca se escribe en SQLite. Debe ser una credencial renovable y autorizada por la API para actuar con el `tenant_id`, `branch_id` y `user_id` originales del outbox. Sin esa integración de identidad, la nube rechazará la reproducción y las respuestas 403 quedarán en `conflicts`.

## Operación

`GET /health` devuelve el estado de conectividad y el número de entradas pendientes. El agente comprueba la salud de la nube cada 5 s: tres fallas consecutivas lo ponen offline y dos éxitos consecutivos lo devuelven online. Mientras está online, reenvía solicitudes y sus headers `Authorization` e `Idempotency-Key` a la API. Cuando está offline, valida el JWT contra JWKS guardadas y sirve las lecturas disponibles; las escrituras aceptadas se guardan en `outbox` y se reflejan en `items` o `leases`.

El WebSocket local es `/ws?token=<id_token>`. Usa `subscribe` y `ping` con el formato de `docs/CONVENTIONS.md` §7. El navegador debe volver a consultar REST tras reconectar. La ruta raíz sirve la PWA desde `static_dir` con protección contra rutas que salgan del directorio.

Consulta `GET /agent/conflicts` con un token de gerente después de cada recuperación y revisa `conflicts`: códigos 403, 409, 410 y 422 requieren resolución de un gerente. Antes de borrar una entrada, conserva la comanda y su clave de idempotencia para auditoría. Haz copia de seguridad de `agent.sqlite3` junto con sus archivos WAL. La gracia de autenticación y los pagos offline se explican en [DESIGN.md](DESIGN.md).
