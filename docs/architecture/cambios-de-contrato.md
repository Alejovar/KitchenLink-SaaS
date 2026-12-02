# Cambios deliberados frente al PHP

Los 56 casos de `tests/contract/cases` se comparan con oros capturados del PHP. Las seis excepciones declaradas en casos 24, 29, 31, 35, 48 y 50 requieren lectura de `expected_differences`; una exclusión de `body` no demuestra equivalencia semántica. Los alias conservan HTTP 200 con `success:false` cuando el PHP lo hacía; `/v1` responde 4xx.

| Área | Cambio deliberado | Confirmación |
|---|---|---|
| Login | Mensaje genérico para usuario o contraseña incorrectos; límite por usuario/IP | Seguridad |
| Mesas y órdenes | RLS por tenant, sucursal y mesero dueño; bloqueo atómico de 60 s; UTC para `get_active_order_id` | Caso 24 y 29 |
| Avanzadas | Grant de gerente obligatorio para mover, cancelar y cambios sensibles; mover conserva estado del ítem | Flujo operativo |
| Envío | Stock agregado por producto/modificador y descuento condicional; totales recalculados en servidor; consultas de menú escapan `%` y `_` | Casos 31 y 48 |
| Caja | Modificadores entran en el precio cobrado; pagos se validan frente al total; `sale_id` por AUTO_INCREMENT; turno por sucursal e historial conservado | **Requiere confirmación del negocio:** precio de modificadores y reglas de validación de pagos (caso 50) |
| Reservaciones | Nombres con acentos y ñ; fechas en zona de la sucursal y mesas del mismo tenant | Negocio |
| Checador | Rostro identificado solo en servidor, PIN en login y alias con `user_id` rechazado | Seguridad y legal |
| Tiempo | `server_time` en formato correcto; `get_active_order_id` usa UTC | Compatibilidad de clientes |
| Cocina/barra | Rol y área obligatorios, transiciones válidas e historial atómico | Negocio |

Los tickets impresos requieren comparación visual. La captura PHP es referencia de compatibilidad, no aprobación automática de reglas inseguras.
