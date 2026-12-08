# Despliegue

Ningún entorno se ha aplicado en AWS. Requiere aprobación humana del presupuesto, plan y ventanas de staging/prod; verificar disponibilidad regional, cuotas, precios y titularidad de DNS. Usar OIDC GitLab, sin claves permanentes.

1. Configurar correo y monto de Budget en una copia no versionada de `terraform.tfvars.example`. Crear estado: `cd infra/terraform/bootstrap && terraform init && terraform plan && terraform apply`; resguardar el estado local.
2. Para cada entorno: `cd infra/terraform/envs/dev` (luego staging/prod), `terraform init -backend-config="bucket=<BUCKET>" -backend-config="key=dev/terraform.tfstate" -backend-config="region=mx-central-1" -backend-config="use_lockfile=true"`.
3. Crear primero la alarma de costo: `terraform apply -target=module.budgets`; confirmar suscripción SNS. Revisar costo y políticas.
4. Desde la raíz: `cargo run -q -p kl-routes > infra/terraform/routes.generated.json` y comprobar el diff. `infra/terraform/envs/*/main.tf` consume ese mapa; `fmt_clippy` verifica la deriva. Ejecutar `cargo lambda build --release --arm64 --output-format zip` y verificar los `target/lambda/kl-*/bootstrap.zip`. En el directorio del entorno ejecutar `terraform plan -out=plan.tfplan` y revisar el plan; luego `terraform apply plan.tfplan` con aprobación. `infra/terraform/modules/compute/main.tf` publica versiones y apunta el alias `live` a la nueva versión.
5. Tras crear `kl-auth`, activar `enable_cognito_triggers=true` y aplicar otra vez. Configurar secreto Stripe por canal seguro. Si no hay dominio WS, establecer `ws_endpoint_override` según `infra/README.md` y reaplicar.
6. Ejecutar smoke E2E, contratos, métricas y alarmas; registrar artefactos y versión aplicada. Promover a staging/prod solo con sus gates manuales.

La primera aplicación exige `module.budgets` y revisión humana; el pipeline no crea bootstrap ni aprueba presupuestos. Confirmar que los zips arm64 corresponden a la arquitectura regional antes del apply.

Los tres roles OIDC definidos en `infra/terraform/envs/dev/main.tf` confían en `main`; la separación de entornos depende de los protected environments de GitLab. **Discrepancia pendiente:** `.gitlab-ci.yml` activa `plan_staging` y `deploy_staging` desde `staging`, por lo que el rol OIDC actual no admite esos jobs. Resolverla en CI o Terraform antes de usar staging. Revisar además permisos IAM de creación por etiquetas y proteger entornos y variables en GitLab.

## Dev en una sola cuenta (proyecto universitario, ADR-0019)

Sin bastión ni NAT: el esquema y la semilla se cargan con la RDS Data API (`enable_data_api = true`
solo en dev) y el DNS lo gestiona Cloudflare (`CLOUDFLARE_API_TOKEN` en el entorno).

```sh
cd infra/terraform/envs/dev   # tras terraform apply
AWS_PROFILE=kitchenlink python3 ../../../../infra/scripts/seed_aws.py \
  --cluster-arn "$(terraform output -raw db_cluster_arn)" \
  --secret-arn "$(terraform output -raw db_secret_arn)" \
  --directory-table "$(terraform output -raw directory_table)"
```

El script es idempotente (no vuelve a cargar si existe `tenants`). Genera contraseñas aleatorias,
porque la semilla del repo usa una pública, y las guarda en `~/.config/kitchenlink/demo-credentials.txt`
con permisos 600, sin imprimirlas. Después: `enable_cognito_triggers = true`, aplicar de nuevo y
publicar el frontend (`.publish_frontend` de `.gitlab-ci.yml`). Al terminar la demo,
`terraform destroy` en dev y luego en bootstrap.

## Cambiar el subdominio o el nombre de un restaurante

`infra/scripts/rename_tenant.py <viejo> <nuevo> "<Nombre>"` actualiza Aurora y el directorio, y
borra los usuarios `<viejo>#*` de Cognito. En su siguiente login, el trigger de migración los recrea
con la misma contraseña. Primero ejecútalo con `--dry-run`.

En dev, la semilla local conserva `demo` y `otro` porque son datos fijos de las pruebas. En AWS se
renombraron el 2026-12-08 a `jacaranda` (Maison Jacaranda) y `casaambar` (Casa Ámbar).
