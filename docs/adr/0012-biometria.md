# ADR 0012: Biometria

## Contexto

El PHP exponía descriptores y aceptaba un user_id facial sin matching servidor (S1/S2).

## Decisión

Comparar en servidor; cifrar plantillas AES-256-GCM con llave por tenant mediante KMS envelope y AAD tenant+usuario. Registrar consentimiento versionado. Exigir PIN; nunca enviar plantillas al cliente.

## Alternativas descartadas

Matching en navegador; rostro como credencial única.

## Consecuencias

`services/auth/src/users.rs` fija `expires_at` a 30 días tras desactivar al empleado; `services/tenants/src/lib.rs` borra diariamente las plantillas vencidas mediante `purge_expired_biometrics`, programada en `infra/terraform/envs/*/main.tf`. El plazo es provisional y requiere revisión legal. Resolver derechos ARCO y transferencias antes de producción.

## Estado

Implementada en código y programación Terraform; sin despliegue en AWS y pendiente de revisión legal.
