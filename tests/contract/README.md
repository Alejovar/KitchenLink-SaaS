# Contratos de oro

`run.py` usa solo la biblioteca estándar de Python 3. `capture` inicia sesión PHP por rol con `user` y `password` como formulario, conserva `PHPSESSID` y `device_id`, ejecuta los casos ordenados de `cases/` y escribe `golden/<id>.json` con estado HTTP y cuerpo. `compare` inicia sesión en `/v1/auth/login` por tenant y rol, o envía `X-KL-Dev-Principal` con `--dev-principal`; termina con código 1 si hay diferencias no declaradas. Los casos mutan datos: cada ejecución requiere una base recién sembrada. `--only PREFIJO` sirve para inspección individual, aunque los casos que usan `${order_id}` o `${kitchen_detail_id}` necesitan los anteriores.

Cada caso tiene `id`, `wave`, `role`, `method`, `path`, `query`, `body`, `setup`, `normalize` y, si aplica, `target_path`, `extract` y `expected_differences`. `ignore_paths` usa rutas punteadas como `body.server_time`; `types_only_paths` compara solo el tipo. Las diferencias intencionales se declaran por caso con motivo y campos excluidos. Una exclusión de `body` señala un cambio semántico que requiere revisión manual del oro, no prueba equivalencia del contenido. Los casos de caja y cocina aún necesitan confirmar las rutas `/v1` al integrarse sus Lambdas; por ahora usan alias PHP.

## Diferencias intencionales observadas en el código Rust

- `tables.rs`: bloqueo atómico y RLS del mesero; PHP permite carreras de bloqueo y respuestas HTTP 200 con errores de lock. Rust impide acceder a mesas ajenas, comprueba mesero asignado y usa llave única para duplicados.
- `send.rs`: transacción InnoDB real, demanda de stock agregada por producto y modificador, descuento condicional, `Idempotency-Key` y evento `order.sent`. PHP puede sobrescribir stock entre líneas. En `/v1` los errores de negocio son 4xx; el alias legado de `send_order` conserva HTTP 200 cuando PHP lo hacía.
- `current.rs`: RLS en lectura de la orden actual; PHP no filtra propietario.
- Menú: búsqueda Rust escapa `%` y `_`; el PHP interpreta estos comodines. El seed Rust contiene un subconjunto del catálogo PHP original.
- Opciones avanzadas, fuera de estas olas: Rust requiere autorización explícita de gerente para operaciones sensibles; PHP la exigía de forma desigual.
- Caja: el diseño Rust conserva historial auditable al cobrar; PHP borra `order_details`, `orders` y la ocupación. El turno y los datos quedan aislados por tenant y sucursal.

Los casos 24, 29, 31, 35, 48 y 50 documentan diferencias de bloqueo, RLS, 85/86, HTTP y pago. Los casos 27 y 52 comprueban la respuesta legada de `unlock_table` (`success:true` incluso si no cambió ninguna fila), que Rust conserva. Revisar exclusiones amplias al integrar caja/cocina/barra y reducirlas a campos concretos.
