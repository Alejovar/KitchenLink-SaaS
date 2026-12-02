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
