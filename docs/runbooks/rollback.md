# Rollback

1. Registrar incidente, entorno, hora UTC, versión Lambda, plan Terraform y snapshot. Detener promoción.
2. Si el cambio es solo código, consultar las versiones publicadas y el alias `live` de la función. Ejecutar manualmente `rollback_dev` o `rollback_prod` con `ROLLBACK_FUNCTION=kl-<servicio>` y, si se necesita una versión concreta, `ROLLBACK_VERSION=<versión>`. Sin esa variable, el job elige la versión publicada anterior a la actual y ejecuta `aws lambda update-alias`; probar la ruta. `infra/terraform/modules/compute/main.tf` dirige API Gateway, SQS, EventBridge y Cognito al alias; el siguiente despliegue vuelve a fijarlo en la versión nueva. Registrar la versión a la que se movió.
3. Si es infraestructura, restaurar el commit anterior y ejecutar `terraform plan -out=rollback.tfplan`; revisar recursos destructivos y `terraform apply rollback.tfplan` tras autorización.
4. Si una migración legada debe revertirse y PHP aún convive, usar snapshot y `MYSQL='mysql --defaults-extra-file=<ARCHIVO> -h <HOST> KitchenLink' db/legacy/migrate.sh status`, luego `... down <ULTIMO_PASO>`. `down` solo acepta el último paso. No ejecutar `down-all` sin validar pérdida de datos nuevos.
5. Frontend: restaurar la versión S3 anterior del objeto o artefacto de publicación y hacer invalidación CloudFront; comprobar `/config.json` y rutas críticas.
6. Repetir smoke, validar idempotencia, outbox y auditoría. Documentar RPO real y reconciliar escrituras durante la ventana.
