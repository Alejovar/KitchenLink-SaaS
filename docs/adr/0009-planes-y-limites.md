# ADR 0009: Planes y limites

## Contexto

Se necesitan límites comerciales y protección por tenant.

## Decisión

Usar trial/starter/pro/enterprise de kl-core::plan; authorizer aplica ventana fija de 10 s en DynamoDB con fail-open; medir uso por consulta salvo exportes.

## Alternativas descartadas

Contador caliente por comanda; bloqueo total si falla el contador de rate limit.

## Consecuencias

Los valores son propuesta comercial y requieren aprobación; fail-open exige alarmas y controles globales de API Gateway.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
