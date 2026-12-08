# ADR-0024: Apartar stock limitado (85) al agregarlo a la comanda

- Estado: aceptada (2026-12-08)

## Contexto
El stock limitado ("Quedan N", 85) solo se descontaba al **enviar** la comanda. Con varios
meseros a la vez, dos podían tener la última pieza en su carrito. El segundo en enviar recibía
"Stock insuficiente" y perdía toda la comanda. Además, el TPV dejaba meter más piezas de las que
quedaban.

El usuario pidió que funcione en tiempo real y sin errores de concurrencia, y eligió **apartar
al agregar**.

## Decisión
- **`POST /v1/orders/holds`:** el TPV manda el estado completo de lo que tiene sin enviar
  (productos y modificadores).
  - El servidor aparta hasta lo que queda (`stock real - apartado por otros`) y responde lo
    concedido.
  - El TPV quita lo que no alcanzó y avisa: "no alcanzó, quedaron N" o "AGOTADO".
- **Almacenamiento:** tabla DynamoDB `sessions` (ya existente). **Sin cambio de esquema en MySQL.**
  - `HOLD#{tenant}#{P|M}#{id}`: un ítem por producto o modificador, con lo apartado por cada
    titular (mesero y mesa) y su caducidad.
  - `HOLDER#{tenant}#{titular}`: índice de lo que tiene cada titular.
- **Concurrencia:** cada ítem guarda una versión y la escritura es condicional sobre ella
  (concurrencia optimista con reintento). La suma de lo apartado nunca pasa del stock: probado con
  12 apartados simultáneos sobre 5 piezas.
- **"Quedan N":** los listados de productos y modificadores descuentan lo apartado por todos.
  Cada cambio publica `menu.stock_changed`, así que los demás TPV se actualizan al instante y, si
  llega a 0, aparece AGOTADO.
- **Al enviar:**
  - Se valida contra `stock - apartado por otros`. Lo propio sí se puede tomar.
  - El descuento real sigue siendo el `UPDATE … WHERE stock >= ?` atómico en MySQL.
  - Después del commit se libera lo apartado.
- **Se libera:**
  - al enviar;
  - al quitar el producto;
  - al entrar a la mesa, porque el carrito empieza vacío;
  - al salir (unlock con `keepalive`);
  - o a los 15 minutos sin renovación. El TPV renueva cada 4 minutos.
- **Tiempos:** se puede abrir un tiempo nuevo en cualquier momento, siempre que el tiempo actual
  ya tenga algún platillo, aunque esté enviado y bloqueado.

## Consecuencias
- **Una llamada al servidor por cada cambio** del carrito. Para no saturarlo, las llamadas se
  hacen una tras otra y solo cuando cambia algo.
- **Sin conexión no se aparta.** El servidor vuelve a validar al enviar.
- **Un TPV que se cierra sin avisar** retiene lo apartado hasta 15 minutos.
- **IAM:** `kl-orders` necesita `dynamodb:BatchGetItem` sobre `sessions`.
