# Infraestructura de KitchenLink SaaS

Terraform >= 1.10 y proveedor AWS ~> 6.0. La región primaria es \`mx-central-1\`; \`us-east-1\` se usa solo para el certificado y WAF de CloudFront. La célula inicial es \`c1\`. Todos los ejemplos usan valores ficticios.

## Orden de despliegue

1. Verificar la lista regional de abajo y completar la estimación de costo con fecha, región y volumen. Configurar un correo real para Budget antes de crear recursos.
2. En \`infra/terraform/bootstrap\`, copiar \`terraform.tfvars.example\`, elegir un nombre de bucket S3 globalmente único y ejecutar \`terraform init && terraform apply\`. Este bootstrap tiene estado local; resguardar su archivo de estado fuera del repositorio.
3. En \`infra/terraform/envs/<env>\`, copiar \`terraform.tfvars.example\`. Inicializar el estado remoto con \`terraform init -backend-config="bucket=<bucket>" -backend-config="key=<env>/terraform.tfstate" -backend-config="region=mx-central-1" -backend-config="use_lockfile=true"\`. Cada entorno usa una clave distinta.
4. Ejecutar \`terraform apply -target=module.budgets\` **antes** de la aplicación completa. Confirmar por correo la suscripción de SNS para alarmas cuando se cree.
5. Generar el mapa con \`cargo run -q -p kl-routes > infra/terraform/routes.generated.json\`; \`fmt_clippy\` de \`.gitlab-ci.yml\` verifica que no haya deriva. Compilar los 17 binarios con \`cargo lambda build --release --arm64 --output-format zip\` y verificar cada \`bootstrap.zip\` en \`target/lambda/<binario>/\`. Ejecutar \`terraform plan\`, revisar el costo y aplicar el plan. No se debe aplicar desde este sandbox.
6. Tras crear la Lambda `kl-auth`, establecer `enable_cognito_triggers=true` y aplicar de nuevo para activar Pre Token Generation V2 y User Migration. El valor predeterminado `false` evita que Cognito valide un ARN Lambda que todavía no existe durante el primer despliegue.
7. Establecer manualmente el valor del secreto vacío \`kl-<env>-stripe\` como JSON \`{"api_key":"...","webhook_secret":"..."}\` mediante un canal seguro. Nunca escribirlo en Terraform o en el repositorio. Confirmar que el correo de alarmas recibió su invitación.
8. Sin dominio personalizado, tomar el endpoint WebSocket de \`terraform output ws_url\`, cambiar \`wss://\` por \`https://\` y establecer \`ws_endpoint_override\` en variables; aplicar de nuevo para poblar \`KL_WS_ENDPOINT\`. Con dominio, se usa automáticamente \`https://ws-<cell>.<dominio>\`.

**Validación previa requerida:** \`terraform init -backend=false && terraform validate\` en bootstrap y en cada entorno. También ejecutar \`terraform fmt -check -recursive\` en \`infra/terraform\`. Revisar \`terraform plan\` con artefactos reales, credenciales y cuotas después de verificar la región. Los disparadores Cognito se activan en el segundo apply del paso 6.

## Aislamiento en una cuenta

`infra/terraform/modules/compute/main.tf` publica cada Lambda y crea el alias `live`; API Gateway, SQS, EventBridge y Cognito invocan ARN de ese alias. `infra/terraform/envs/*/main.tf` consume las rutas generadas y programa `billing-grace` cada hora, `biometric-purge` a las 09:15 UTC y `audit-export` a las 09:30 UTC. El bucket `${prefix}-audit` de `infra/terraform/modules/data/main.tf` usa S3 Object Lock en GOVERNANCE por 30 días por defecto; COMPLIANCE y el plazo legal requieren aprobación del dueño.

Los recursos tienen prefijo \`kl-<env>\`, etiqueta \`kl:env\`, estado remoto por clave y roles Lambda separados. Las tablas, bucket de datos, bus de eventos, pool de Cognito, APIs y cola se crean por entorno. \`kl:cell=c1\` marca recursos de célula. Las políticas Lambda usan ARN de recursos específicos; \`execute-api:ManageConnections\` requiere comodín de API ID durante la creación porque el ID se asigna al crear API Gateway. Los roles OIDC de CI requieren revisión adicional de acciones de creación no cubiertas por etiquetas de recurso. Una sola cuenta mantiene cuotas compartidas; verificar las cuotas vigentes de HTTP API en la cuenta y región antes de fijar límites por entorno y ruta.

HTTP API no ofrece usage plans. El límite por tenant se implementa como ventana fija en \`kl-authorizer\` sobre la tabla DynamoDB \`usage\`, además de throttling por ruta en API Gateway. \`Idempotency-Key\` es responsabilidad de los servicios Rust y de la tabla \`idempotency\`; Terraform no lo valida.

La red evita NAT. Tiene endpoints gateway para S3 y DynamoDB y endpoints interface configurables. El ejemplo mínimo de dev activa solo Secrets Manager y KMS; **antes de probar flujos que publiquen eventos, usen SQS, Step Functions, logs privados o la API de conexiones, activar los endpoints interface correspondientes**. En staging/prod el ejemplo ya los incluye. Los binarios con acceso a Aurora van en subredes privadas; authorizer, directorio y WebSocket/fanout quedan fuera de VPC.

El secreto maestro de RDS lo administra Aurora. Si se activa RDS Proxy, \`KL_DB_SECRET_ARN\` sigue apuntando al secreto administrado, cuyo campo \`host\` puede ser el cluster; confirmar que \`kl-db\` usa el endpoint del proxy antes de habilitarlo en producción. El bucket de datos usa SSE-KMS, versión y expiración de versiones anteriores. El bucket frontend usa OAC y SSE-S3. El WAF de CloudFront está en \`us-east-1\`.

## VERIFICAR EN LA REGIÓN ANTES DE APLICAR

- Lambda arm64 con \`provided.al2023\` en \`mx-central-1\`.
- RDS Proxy y las versiones Aurora MySQL Serverless v2 3.04.3+/3.08.0+.
- EventBridge (bus/reglas), Step Functions y sus cuotas en \`mx-central-1\`.
- Tablas globales DynamoDB y emparejamiento Aurora Global Database \`mx-central-1\` → \`us-east-2\`; \`enable_secondary_region=false\` hasta verificarlo. La réplica se implementa detrás de esa bandera.
- Endpoints interface de cada servicio requerido en la región, especialmente \`execute-api\` y \`states\`.
- Cuotas de WebSocket, Cognito y API Gateway por cuenta y región.
- Precios para \`mx-central-1\` y \`us-east-2\` con fecha de consulta. IoT Core no se usa.
- Validar que los certificados, las zonas DNS y el origen PHP legado sean propiedad del proyecto. La ruta \`$default\` al PHP no tiene el authorizer Rust: proteger el origen legado por separado.
- La regla EventBridge de fanout enumera emisores de dominio conocidos y excluye \`kitchenlink.tenants\`; ampliar la lista al agregar un dominio.
- Confirmar el esquema del secreto RDS y la salida de Cognito V2 con los binarios reales.

## Plantilla de estimación mensual

Completar una copia **por entorno** (dev, staging, prod) y, si se activa, por región secundaria. Las columnas de supuesto y precio se dejan vacías hasta verificar la página oficial y la fecha. No hay cifras de USD precargadas.

| Recurso facturable | Dimensión de precio | Supuesto de volumen/capacidad | Precio regional y fecha | Fuente oficial |
|---|---|---|---|---|
| AWS Budgets | Presupuestos y notificaciones | | | https://aws.amazon.com/aws-cost-management/aws-budgets/pricing/ |
| Aurora Serverless v2 (writer/reader) | ACU-hora, almacenamiento, I/O, backup | | | https://aws.amazon.com/rds/aurora/pricing/ |
| RDS Proxy opcional | vCPU-hora/ACU-hora aplicable | | | https://aws.amazon.com/rds/proxy/pricing/ |
| DynamoDB, cinco tablas y GSI | Lectura/escritura bajo demanda, almacenamiento, streams/replicas | | | https://aws.amazon.com/dynamodb/pricing/ |
| S3 datos, frontend, estado | GB-mes, solicitudes, versiones, replicación y transferencia | | | https://aws.amazon.com/s3/pricing/ |
| KMS, dos CMK | Clave-mes y solicitudes criptográficas | | | https://aws.amazon.com/kms/pricing/ |
| Secrets Manager, RDS y Stripe | Secreto-mes y llamadas API | | | https://aws.amazon.com/secrets-manager/pricing/ |
| VPC endpoints interface | Endpoint-hora por AZ y GB procesados | | | https://aws.amazon.com/privatelink/pricing/ |
| VPC endpoints gateway | Consultar cargos de servicio/tráfico asociados | | | https://aws.amazon.com/vpc/pricing/ |
| Lambda, 16 funciones | Invocaciones, GB-segundo, arquitectura y logs | | | https://aws.amazon.com/lambda/pricing/ |
| API Gateway HTTP API | Solicitudes y transferencia | | | https://aws.amazon.com/api-gateway/pricing/ |
| API Gateway WebSocket | Mensajes y minutos de conexión | | | https://aws.amazon.com/api-gateway/pricing/ |
| Cognito User Pool | Usuarios activos mensuales y características activadas | | | https://aws.amazon.com/cognito/pricing/ |
| EventBridge bus, reglas y schedule | Eventos personalizados, entregas y scheduler/reglas | | | https://aws.amazon.com/eventbridge/pricing/ |
| SQS: fanout, reportes y DLQ | Solicitudes y transferencia | | | https://aws.amazon.com/sqs/pricing/ |
| Step Functions, dos máquinas | Transiciones de estado | | | https://aws.amazon.com/step-functions/pricing/ |
| CloudFront + OAC | Solicitudes, GB de salida e invalidaciones | | | https://aws.amazon.com/cloudfront/pricing/ |
| WAF CloudFront opcional | Web ACL, reglas y solicitudes | | | https://aws.amazon.com/waf/pricing/ |
| ACM públicos | Verificar costo de certificado/tipo | | | https://aws.amazon.com/certificate-manager/pricing/ |
| Route 53 | Zona, consultas y registros específicos | | | https://aws.amazon.com/route53/pricing/ |
| CloudWatch logs, métricas EMF, tablero y alarmas | GB de logs, métricas personalizadas, tablero, alarmas | | | https://aws.amazon.com/cloudwatch/pricing/ |
| SNS alarmas | Publicaciones/entregas y correo | | | https://aws.amazon.com/sns/pricing/ |
| Cost Anomaly Detection opcional | Monitor y notificaciones | | | https://aws.amazon.com/aws-cost-management/aws-cost-anomaly-detection/ |
| Transferencia entre regiones / Internet | GB por dirección y región | | | https://aws.amazon.com/ec2/pricing/on-demand/ |

## CI con GitLab OIDC

Activar \`enable_ci_oidc\` **solo en dev** porque el proveedor OIDC de \`gitlab.com\` es único por cuenta. Establecer \`gitlab_project_path=<grupo>/<proyecto>\`, la huella raíz verificada de GitLab y el ARN del bucket de estado. \`infra/terraform/envs/dev/main.tf\` crea tres roles, todos con confianza en \`main\`; la separación por entorno depende de los protected environments de GitLab. El módulo exige \`aud=sts.amazonaws.com\` y \`sub=project_path:<grupo>/<proyecto>:ref_type:branch:ref:main\`. GitLab solicita un ID token y llama \`sts:AssumeRoleWithWebIdentity\` al rol correspondiente. \`.gitlab-ci.yml\` aún ejecuta staging desde la rama \`staging\`, que ese rol no admite: resolverlo en CI o Terraform antes de usar staging. Revisar la política de despliegue en IAM; no copiar claves permanentes a GitLab.

## Destrucción

Guardar exportaciones y confirmar la baja de tenants. Quitar dominio y registros personalizados, desactivar protección de borrado de prod de forma deliberada, vaciar buckets/versiones y ejecutar \`terraform destroy\` por entorno. Destruir el bootstrap **al final**, tras borrar todos los estados remotos, y eliminar el estado local resguardado conforme a la política de retención. La destrucción de prod genera snapshot final de Aurora; confirmar su retención y eliminación por separado. Revisar también secretos programados para borrado, logs y réplicas secundarias.
