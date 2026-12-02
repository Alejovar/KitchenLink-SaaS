# ADR 0015: Celulas y regiones

## Contexto

El crecimiento y la recuperación requieren ubicar tenants fuera de una célula inicial.

## Decisión

Directorio DynamoDB slug→célula; kl-directory devuelve /config.json con la célula y su WS; el API REST es del mismo origen (CloudFront → HTTP API, sin CORS). Con varias células, la selección de origen por tenant en CloudFront queda pendiente. Mover tenant con copia, validación y cambio atómico del directorio. Réplica Aurora Global, DynamoDB global y S3 bajo bandera.

## Alternativas descartadas

Resolver célula en el navegador o codificarla en el tenant.

## Consecuencias

Célula c2 y región secundaria requieren ensayos; no habilitar espejo hasta verificar disponibilidad y convergencia.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
