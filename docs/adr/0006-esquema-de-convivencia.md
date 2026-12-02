# ADR 0006: Esquema de convivencia

## Contexto

PHP y Rust deben compartir la BD durante el strangler.

## Decisión

Evolucionar el esquema PHP: InnoDB, utf8mb4_unicode_ci, tenant_id/branch_id, unicidad por tenant y version. DEFAULT del tenant piloto permite convivencia; paso 07 retira esa compatibilidad al apagar PHP. Ajustar KL_DB_SESSION_TZ explícitamente.

## Alternativas descartadas

Sustitución total de esquema en un corte.

## Consecuencias

El bug de sesión PHP en -05:00 exige comparar tiempos en UTC. Hacer snapshot y verificar ida/vuelta antes de migrar una base real.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
