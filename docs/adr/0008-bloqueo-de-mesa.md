# ADR 0008: Bloqueo de mesa

## Contexto

El PHP tenía una carrera entre lectura y UPDATE; el caso de contrato 24 demuestra que el desfase -05:00 hacía que el bloqueo no bloqueara.

## Decisión

Usar UPDATE condicional atómico con lease de 60 s, version y columnas locked_by/locked_at compatibles con PHP.

## Alternativas descartadas

Lectura seguida de escritura; lock solo en cliente.

## Consecuencias

Un cliente puede recibir conflicto y reconsultar; medir contención en la misma mesa.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
