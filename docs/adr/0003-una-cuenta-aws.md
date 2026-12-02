# ADR 0003: Una cuenta aws

## Contexto

Los tres entornos comparten una cuenta AWS en la etapa inicial.

## Decisión

Aislar dev, staging y prod mediante prefijos kl-{env}, etiquetas obligatorias, estados separados e IAM acotado por recurso y kl:env.

## Alternativas descartadas

Tres cuentas y Organizations desde el primer día.

## Consecuencias

Persisten cuotas compartidas y riesgo de permisos cruzados. Migrar a Organizations cuando el volumen, las exigencias de auditoría o el radio de fallo lo requieran; planear transferencia de estado y recursos.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
