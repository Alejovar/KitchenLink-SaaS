# ADR 0007: Outbox transaccional

## Contexto

El commit SQL y la publicación a EventBridge no son una transacción distribuida.

## Decisión

Insertar en event_outbox con la operación; publicar tras commit y barrer pendientes en forma programada.

## Alternativas descartadas

Publicar solo en línea; transacción distribuida.

## Consecuencias

Entrega al menos una vez. Consumidores deduplican por event_id y clientes reconsultan REST; la BD es fuente de verdad.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
