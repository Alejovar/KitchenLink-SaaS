# ADR 0013: Tiempo real

## Contexto

La operación requiere avisos de cocina y caja; IoT Core no existe en la región primaria.

## Decisión

API Gateway WebSocket con topics tenant/sucursal/estación y RLS por rol. Ping cada 30 s; reconexión exponencial con jitter; polling tras tres fallos.

## Alternativas descartadas

IoT Core MQTT; polling permanente.

## Consecuencias

Tras reconectar, reconsultar REST; eventos son avisos, no estado autoritativo.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
