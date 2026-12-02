# ADR 0017: Offline first

## Contexto

Una caída WAN no debe perder comandas de sucursal.

## Decisión

kl-agent mantiene SQLite, outbox y proyección local; reproduce con Idempotency-Key. PWA usa IndexedDB outbox. Pagos offline deshabilitados por defecto.

## Alternativas descartadas

Guardar escrituras solo en navegador; aceptar cobros offline por defecto.

## Consecuencias

La credencial renovable de sincronización del agente sigue pendiente; resolver conflictos al reconectar.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
