# Frontend estático de KitchenLink

## Estructura y despliegue

`public/` es el origen de S3/CloudFront. Conserva `src/js`, `src/css`, `src/images` y `src/face-models` del sistema PHP. Las páginas convertidas viven en `public/src/php/*.html`. `public/src/js/kl/` contiene configuración, sesión, cliente HTTP, WebSocket, outbox y tickets. `cloudfront/rewrite.js` es una CloudFront Function de **viewer-request**; transforma las rutas PHP de páginas a HTML y deja intacto `/src/api/*`. `_redirects.json` enumera los alias para la infraestructura. El origen API debe atender `/src/api/*` y `/v1/*`; el origen estático atiende el resto.

En el despliegue se genera `public/config.json` a partir de `config.json.example`, con `tenant_slug`, `api_base`, `ws_url`, `cell`, `env` y, si aplica, `local_agent_url`. No incluir secretos. Para desarrollo local:

```sh
cp public/config.json.example public/config.json
# Editar URL y tenant de prueba
npx serve public
# o
cd public && python3 -m http.server 8000
```

Los servidores estáticos locales simples no ejecutan la CloudFront Function: visitar directamente las rutas `.html`. En producción, `/src/php/orders.php` y las demás rutas legadas se reescriben al HTML correspondiente. El JWT se guarda solo en memoria y `sessionStorage`; `api.js` agrega `Authorization: Bearer` e `Idempotency-Key` a los POST indicados en el contrato. El outbox guarda únicamente envío de órdenes y cambios de estado de cocina/barra. Los cobros requieren conexión, salvo cuando `local_agent_url` dirige las API al agente local. El indicador fijo muestra el estado WebSocket y los pendientes.

La PWA precarga HTML, CSS, JS e imágenes, y guarda los modelos faciales al primer uso. `config.json` siempre va a red; menú y catálogos GET admiten caché si falla la red. Auth, pagos y biometría no se cachean. La instalación requiere HTTPS o localhost.

## Páginas convertidas

Raíz: `index.html`, `login.html`, `dashboard.html`. En `src/php/`: `orders`, `order_interface`, `kitchen_orders`, `bar_orders`, `cashier`, `pending_orders`, `reservations`, `waiting_list`, `manager_dashboard`, `manager_menu`, `manager_users`, `manager_reports`, `manager_waste`, `manager_checador`, `sales_history`, `kitchen_history`, `bar_history` (todas con extensión `.html`). `admin/index.html` es el panel de plataforma. Los modales PHP usados por mesas y gerente se incorporaron al HTML. La categoría del TPV ahora se carga desde `/v1/orders/menu/categories`.

## Sitios de sondeo sustituidos

La columna izquierda es la línea en el original PHP; la derecha es la línea tras la conversión. `realtime.js` activa el sondeo de respaldo tras tres fallos consecutivos del WebSocket y lo detiene al reconectar.

| Archivo | Antes | Después | Eventos |
|---|---:|---:|---|
| `orders.js` | 285 | 285 | `table.*`, `item.status_changed`, `prebill.*`, `payment.completed`, `shift.*` |
| `kitchen_logic.js` | 193 | 193 | `order.sent`, `item.cancelled`, `item.moved`, `item.status_changed` |
| `bar_logic.js` | 193 | 193 | Igual que cocina |
| `pending_orders.js` | 268 | 268 | `item.status_changed`, `order.sent` |
| `cashier.js` | 548 | 548 | `prebill.*`, `payment.completed`, `table.*`, `shift.*` |
| `notifications.js` | 57 | 57 | `item.status_changed` |
| `tpv.js` | 165 | 165 | `menu.stock_changed` |
| `reservations.js` | 497 | 495 | `reservation.changed`, `waitlist.changed`, `table.*` |
| `waiting_list.js` | Sin sondeo previo | 335 | `reservation.changed`, `waitlist.changed` |

Los intervalos del reloj, escaneo facial y renovación del bloqueo de mesa siguen activos porque no son sondeo de datos. `ModalAdvancedOptions.js` conserva la llamada a `verify_manager.php` antes de las opciones avanzadas; el backend crea el grant de cinco minutos.

## Integración pendiente de validación

Los tickets de venta, precuenta, asistencia y reportes usan `ticket.html` o el renderizador JSON. El formato final de impresión requiere comparar visualmente con los tickets PHP originales. El TPV carga los ítems actuales mediante los alias `get_active_order_id.php` y `get_current_order.php`; el estado de precuenta del primer render usa `ACTIVE` y debe confirmarse mediante el backend antes de habilitar edición. El checador facial requiere una sesión de gerente o kiosco; en un dispositivo autenticado se puede abrir `/login.html?checador=1` para conservar el widget de checador. El backend debe admitir la identidad de kiosco. El alta facial presenta un aviso versión `v0-draft`, pendiente de revisión legal.

Los handlers PHP de servidor (`src/api`, `login_handler.php`, `logout.php`, herramientas de despliegue y otros scripts de `src/php` no enumerados arriba) no se copiaron ni convirtieron a HTML. Los endpoints legados los atiende API Gateway. La navegación de tickets de reportes requiere datos reales para verificar el diseño y la compatibilidad de campos. Tampoco se comprobó el comportamiento de la CloudFront Function, la PWA instalada, WebSocket, IndexedDB ni el backend porque este entorno no dispone de infraestructura ni navegador de integración.

## Consola de plataforma (`/admin/`)

Panel del superadmin para administrar clientes (tenants). Módulos ES sin dependencias: `admin/admin.js` (vistas y enrutado por hash), `admin/ui.js` (DOM seguro, iconos, diálogos, formato) y `admin/admin.css`. Todo el contenido variable se inserta como texto; no hay `innerHTML` ni scripts inline (compatible con la CSP de CloudFront).

| Vista | Contenido |
|---|---|
| Resumen | KPIs (clientes, activos, en gracia, suspendidos, ventas 24 h), altas de 30 días, estado de cuentas, clientes por plan, más activos y actividad reciente |
| Clientes | Búsqueda, filtros por estado y plan, orden por columna, paginación, exportación CSV (protegida contra fórmulas) y menú de acciones; los eliminados se ocultan salvo filtro |
| Ficha | Datos y suscripción, uso contra límites del plan, funciones (interruptores con guardado), auditoría con verificación de la cadena e historial de plataforma |
| Actividad | Acciones recientes de operadores |

Acciones: alta (contraseña inicial generada), cambio de plan, suspender (motivo obligatorio), reactivar, exportar y baja (exige escribir el subdominio). El tenant de plataforma no aparece y el API rechaza operar sobre él. Prueba: `tests/e2e/admin_check.js`. Acceso local: `/admin/` con `ops` / `test1234`.
