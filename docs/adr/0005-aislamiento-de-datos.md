# ADR 0005: Aislamiento de datos

## Contexto

Los restaurantes comparten tablas; toda consulta de negocio debe quedar limitada a tenant y sucursal.

## Decisión

Usar kl-db::ScopedQuery con SQL &'static str y marcadores :tenant/:branch enlazados automáticamente. El verificador exige predicados por cada tabla, también en JOIN, subconsultas e INSERT. Catálogo compartido roles y tablas de plataforma requieren PlatformToken.

## Alternativas descartadas

SQL libre en handlers; base por tenant desde el inicio.

## Consecuencias

Una consulta sin ámbito falla. Clientes enterprise, residencia de datos o volumen pueden justificar una célula dedicada y migración por tenant a esquema o BD aislada.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
