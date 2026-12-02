# ADR 0001: Monorepo y lambdalith

## Contexto

Los dominios comparten tipos, contratos HTTP y despliegue, pero necesitan límites de propiedad claros.

## Decisión

Mantener un monorepo Rust, un crate común por responsabilidad y una Lambda con router interno por dominio.

## Alternativas descartadas

Una Lambda por endpoint: multiplicaría empaquetado, IAM y rutas operativas.

## Consecuencias

Un cambio transversal exige pruebas del workspace; cada dominio conserva su artefacto.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
