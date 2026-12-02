# ADR 0010: Idempotencia

## Contexto

Reintentos de comandos y pagos pueden duplicar efectos.

## Decisión

Guardar Idempotency-Key UUID v4 en idempotency_keys dentro de la misma transacción; obligatoria en /v1 para operaciones mutantes sensibles y opcional en alias legados.

## Alternativas descartadas

Deduplicar solo en memoria o después del commit.

## Consecuencias

Persistir respuesta/estado de la clave y definir caducidad operativa; el cliente debe reutilizar la misma clave al reintentar.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
