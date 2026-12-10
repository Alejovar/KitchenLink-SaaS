provider "aws" {
  region = var.region
  default_tags {
    tags = local.tags
  }
}
provider "aws" {
  alias  = "secondary"
  region = var.secondary_region
  default_tags {
    tags = local.tags
  }
}
# Token en la variable de entorno CLOUDFLARE_API_TOKEN (permiso Zone → DNS → Edit, solo esta zona).
provider "cloudflare" {}
provider "aws" {
  alias  = "us_east_1"
  region = "us-east-1"
  default_tags {
    tags = local.tags
  }
}
data "aws_caller_identity" "current" {}
data "aws_partition" "current" {}

locals {
  generated_routes = jsondecode(file("${path.module}/../../routes.generated.json"))
  env              = "dev"
  prefix           = "kl-${local.env}"
  tags = {
    "kl:project"    = "kitchenlink"
    "kl:env"        = local.env
    "kl:component"  = "platform"
    "kl:managed-by" = "terraform"
  }
  account = data.aws_caller_identity.current.account_id
  lambda_names = toset([
    "kl-authorizer", "kl-auth", "kl-auth-triggers", "kl-tenants", "kl-orders", "kl-kitchen", "kl-cashier",
    "kl-inventory", "kl-reservations", "kl-attendance", "kl-billing", "kl-realtime-ws",
    "kl-realtime-fanout", "kl-outbox-sweeper", "kl-reports-api", "kl-reports-worker", "kl-directory",
    "kl-stripe-egress"
  ])
  lambda_arns   = { for name in local.lambda_names : name => "arn:${data.aws_partition.current.partition}:lambda:${var.region}:${local.account}:function:${local.prefix}-${trimprefix(name, "kl-")}:live" }
  vpc_lambdas   = toset(["kl-auth", "kl-auth-triggers", "kl-tenants", "kl-orders", "kl-kitchen", "kl-cashier", "kl-inventory", "kl-reservations", "kl-attendance", "kl-billing", "kl-outbox-sweeper", "kl-reports-api", "kl-reports-worker"])
  bus_arn       = "arn:${data.aws_partition.current.partition}:events:${var.region}:${local.account}:event-bus/${local.prefix}-bus"
  ws_manage_arn = "arn:${data.aws_partition.current.partition}:execute-api:${var.region}:${local.account}:*/*/POST/@connections/*"
  common_env = {
    KL_ENV                      = local.env
    KL_CELL_ID                  = var.cell
    KL_DOMAIN                   = var.domain
    KL_DB_SECRET_ARN            = module.cell.db_secret_arn
    KL_DB_HOST                  = module.cell.db_endpoint
    KL_DB_PORT                  = "3306"
    KL_DB_NAME                  = "kitchenlink"
    KL_DDB_CONNECTIONS          = module.cell.tables.connections
    KL_DDB_SESSIONS             = module.cell.tables.sessions
    KL_DDB_IDEMPOTENCY          = module.cell.tables.idempotency
    KL_DDB_DIRECTORY            = module.cell.tables.directory
    KL_DDB_USAGE                = module.cell.tables.usage
    KL_DDB_LEADS                = module.cell.tables.leads
    KL_EVENT_BUS                = "${local.prefix}-bus"
    KL_COGNITO_USER_POOL_ID     = module.cell.user_pool_id
    KL_COGNITO_CLIENT_ID        = module.cell.client_id
    KL_COGNITO_ISSUER           = "https://cognito-idp.${var.region}.amazonaws.com/${module.cell.user_pool_id}"
    KL_WS_ENDPOINT              = var.domain == "" ? var.ws_endpoint_override : "https://ws-${var.cell}.${var.domain}"
    KL_REPORTS_BUCKET           = module.cell.bucket
    KL_AUDIT_BUCKET             = module.cell.audit_bucket
    KL_REPORTS_QUEUE_URL        = module.cell.reports_queue_url
    KL_KMS_BIOMETRIC_KEY_ID     = module.cell.biometric_kms_arn
    KL_STRIPE_SECRET_ARN        = aws_secretsmanager_secret.stripe.arn
    KL_STRIPE_PRICES            = jsonencode(var.stripe_prices)
    KL_STRIPE_SETUP_PRICES      = jsonencode(var.stripe_setup_prices)
    KL_STRIPE_SETUP_COUPON      = var.stripe_setup_coupon
    KL_SETUP_FEE_SINCE          = var.setup_fee_since
    KL_PUBLIC_BASE_URL          = var.domain == "" ? "" : "https://${var.domain}"
    KL_STRIPE_EGRESS_FN         = "${local.prefix}-stripe-egress:live"
    KL_TENANT_PROVISION_SFN_ARN = module.cell.provision_arn
    KL_TENANT_OFFBOARD_SFN_ARN  = module.cell.offboard_arn
    RUST_LOG                    = "info"
  }
  logs_policy        = [{ Effect = "Allow", Action = ["logs:CreateLogStream", "logs:PutLogEvents"], Resource = "arn:${data.aws_partition.current.partition}:logs:${var.region}:${local.account}:log-group:/aws/lambda/${local.prefix}-*:log-stream:*" }]
  db_policy          = [{ Effect = "Allow", Action = "secretsmanager:GetSecretValue", Resource = module.cell.db_secret_arn }]
  event_policy       = [{ Effect = "Allow", Action = "events:PutEvents", Resource = local.bus_arn }]
  sessions_policy    = [{ Effect = "Allow", Action = ["dynamodb:GetItem", "dynamodb:PutItem", "dynamodb:UpdateItem", "dynamodb:DeleteItem"], Resource = module.cell.table_arns.sessions, Condition = { StringEqualsIfExists = { "aws:ResourceTag/kl:env" = local.env } } }]
  directory_read     = [{ Effect = "Allow", Action = "dynamodb:GetItem", Resource = module.cell.table_arns.directory, Condition = { StringEqualsIfExists = { "aws:ResourceTag/kl:env" = local.env } } }]
  connections_policy = [{ Effect = "Allow", Action = ["dynamodb:GetItem", "dynamodb:PutItem", "dynamodb:UpdateItem", "dynamodb:DeleteItem", "dynamodb:Query"], Resource = [module.cell.table_arns.connections, "${module.cell.table_arns.connections}/index/topic-index"], Condition = { StringEqualsIfExists = { "aws:ResourceTag/kl:env" = local.env } } }]
  ws_policy          = [{ Effect = "Allow", Action = "execute-api:ManageConnections", Resource = local.ws_manage_arn }]
  sqs_fanout         = [{ Effect = "Allow", Action = ["sqs:ReceiveMessage", "sqs:DeleteMessage", "sqs:GetQueueAttributes"], Resource = module.cell.fanout_queue_arn }]
  sqs_reports        = [{ Effect = "Allow", Action = ["sqs:ReceiveMessage", "sqs:DeleteMessage", "sqs:GetQueueAttributes"], Resource = module.cell.reports_queue_arn }]
  extra_policy = {
    kl-authorizer      = concat(local.directory_read, [{ Effect = "Allow", Action = "dynamodb:GetItem", Resource = module.cell.table_arns.sessions }, { Effect = "Allow", Action = ["dynamodb:GetItem", "dynamodb:UpdateItem"], Resource = module.cell.table_arns.usage }])
    kl-auth            = concat(local.db_policy, local.sessions_policy, local.directory_read, [{ Effect = "Allow", Action = ["cognito-idp:InitiateAuth", "cognito-idp:AdminInitiateAuth", "cognito-idp:AdminRespondToAuthChallenge", "cognito-idp:AdminGetUser", "cognito-idp:AdminCreateUser", "cognito-idp:AdminSetUserPassword", "cognito-idp:AdminUpdateUserAttributes", "cognito-idp:AdminDisableUser", "cognito-idp:AdminEnableUser", "cognito-idp:AdminUserGlobalSignOut"], Resource = module.cell.user_pool_arn }, { Effect = "Allow", Action = ["dynamodb:PutItem", "dynamodb:DeleteItem"], Resource = module.cell.table_arns.sessions }, { Effect = "Allow", Action = ["kms:Decrypt", "kms:GenerateDataKey"], Resource = module.cell.biometric_kms_arn }])
    kl-auth-triggers   = concat(local.db_policy, local.sessions_policy, local.directory_read, [{ Effect = "Allow", Action = ["dynamodb:DeleteItem"], Resource = module.cell.table_arns.sessions }])
    kl-tenants         = concat(local.db_policy, local.event_policy, [{ Effect = "Allow", Action = ["cognito-idp:AdminCreateUser", "cognito-idp:AdminUpdateUserAttributes", "cognito-idp:AdminGetUser", "cognito-idp:AdminDeleteUser", "cognito-idp:ListUsers"], Resource = module.cell.user_pool_arn }, { Effect = "Allow", Action = ["dynamodb:GetItem", "dynamodb:PutItem", "dynamodb:UpdateItem", "dynamodb:DeleteItem"], Resource = module.cell.table_arns.directory }, { Effect = "Allow", Action = "dynamodb:UpdateItem", Resource = module.cell.table_arns.usage }, { Effect = "Allow", Action = ["dynamodb:PutItem", "dynamodb:Query", "dynamodb:UpdateItem"], Resource = module.cell.table_arns.leads }, { Effect = "Allow", Action = ["s3:PutObject", "s3:GetObject", "s3:DeleteObject"], Resource = "${module.cell.bucket_arn}/*/exports/*" }, { Effect = "Allow", Action = "s3:PutObject", Resource = "${module.cell.audit_bucket_arn}/audit/*" }, { Effect = "Allow", Action = "kms:GenerateDataKey", Resource = module.cell.data_kms_arn }, { Effect = "Allow", Action = "states:StartExecution", Resource = [module.cell.provision_arn, module.cell.offboard_arn] }], var.enable_route53_tenant_records ? [{ Effect = "Allow", Action = "route53:ChangeResourceRecordSets", Resource = "arn:aws:route53:::hostedzone/${var.hosted_zone_id}" }] : [])
    kl-orders          = concat(local.db_policy, local.event_policy, local.sessions_policy, [{ Effect = "Allow", Action = "dynamodb:BatchGetItem", Resource = module.cell.table_arns.sessions }])
    kl-kitchen         = concat(local.db_policy, local.event_policy)
    kl-cashier         = concat(local.db_policy, local.event_policy)
    kl-inventory       = concat(local.db_policy, local.event_policy)
    kl-reservations    = concat(local.db_policy, local.event_policy)
    kl-attendance      = concat(local.db_policy, local.sessions_policy, local.directory_read, [{ Effect = "Allow", Action = ["kms:Decrypt", "kms:GenerateDataKey"], Resource = module.cell.biometric_kms_arn }, { Effect = "Allow", Action = "dynamodb:UpdateItem", Resource = module.cell.table_arns.usage }])
    kl-billing         = concat(local.db_policy, local.directory_read, [{ Effect = "Allow", Action = "dynamodb:PutItem", Resource = module.cell.table_arns.directory }, { Effect = "Allow", Action = "secretsmanager:GetSecretValue", Resource = aws_secretsmanager_secret.stripe.arn }, { Effect = "Allow", Action = "lambda:InvokeFunction", Resource = "arn:${data.aws_partition.current.partition}:lambda:${var.region}:${local.account}:function:${local.prefix}-stripe-egress:live" }, { Effect = "Allow", Action = ["dynamodb:GetItem", "dynamodb:PutItem", "dynamodb:UpdateItem"], Resource = module.cell.table_arns.idempotency }])
    kl-realtime-ws     = concat(local.connections_policy, local.sessions_policy, local.ws_policy)
    kl-realtime-fanout = concat(local.connections_policy, local.ws_policy, local.sqs_fanout)
    kl-outbox-sweeper  = concat(local.db_policy, local.event_policy)
    kl-reports-api     = concat(local.db_policy, [{ Effect = "Allow", Action = "sqs:SendMessage", Resource = module.cell.reports_queue_arn }])
    kl-reports-worker  = concat(local.db_policy, local.sqs_reports, local.event_policy, [{ Effect = "Allow", Action = ["s3:PutObject", "s3:GetObject"], Resource = "${module.cell.bucket_arn}/*/reports/*" }, { Effect = "Allow", Action = ["kms:GenerateDataKey", "kms:Decrypt"], Resource = module.cell.data_kms_arn }])
    kl-directory       = local.directory_read
    # Fuera de la VPC: única salida a api.stripe.com; solo lee el secreto de Stripe (ADR-0027).
    kl-stripe-egress = [{ Effect = "Allow", Action = "secretsmanager:GetSecretValue", Resource = aws_secretsmanager_secret.stripe.arn }]
  }
  functions = { for name in local.lambda_names : name => {
    memory_size          = contains(["kl-reports-worker", "kl-attendance"], name) ? 1024 : 512
    timeout              = contains(["kl-reports-worker", "kl-tenants", "kl-outbox-sweeper"], name) ? 120 : (name == "kl-stripe-egress" ? 15 : 30)
    environment          = local.common_env
    vpc_subnet_ids       = contains(local.vpc_lambdas, name) ? module.network.private_subnet_ids : []
    vpc_security_groups  = contains(local.vpc_lambdas, name) ? [aws_security_group.lambda.id] : []
    policy_json          = jsonencode({ Version = "2012-10-17", Statement = concat(local.logs_policy, [{ Effect = "Allow", Action = ["xray:PutTraceSegments", "xray:PutTelemetryRecords"], Resource = "*" }], local.extra_policy[name]) })
    reserved_concurrency = null # cuentas nuevas: límite de 10 ejecuciones y mínimo de 10 sin reservar
  } }
}

module "budgets" {
  source             = "../../modules/budgets"
  prefix             = local.prefix
  monthly_limit_usd  = var.monthly_budget_usd
  notification_email = var.notification_email
  tags               = merge(local.tags, { "kl:component" = "budget" })
}
module "network" {
  source              = "../../modules/network"
  prefix              = local.prefix
  region              = var.region
  cidr                = var.vpc_cidr
  azs                 = var.availability_zones
  interface_endpoints = var.interface_endpoints
  endpoint_az_count   = var.endpoint_az_count
  tags                = merge(local.tags, { "kl:component" = "network" })
}
resource "aws_security_group" "lambda" {
  name   = "${local.prefix}-lambda-db"
  vpc_id = module.network.vpc_id
  tags   = merge(local.tags, { "kl:component" = "compute" })
}
resource "aws_vpc_security_group_egress_rule" "lambda" {
  security_group_id = aws_security_group.lambda.id
  cidr_ipv4         = "0.0.0.0/0"
  ip_protocol       = "-1"
}
module "secondary_network" {
  count               = var.enable_secondary_region ? 1 : 0
  source              = "../../modules/network"
  providers           = { aws = aws.secondary }
  prefix              = "${local.prefix}-secondary"
  region              = var.secondary_region
  cidr                = "10.30.0.0/16"
  azs                 = ["${var.secondary_region}a", "${var.secondary_region}b"]
  interface_endpoints = []
  tags                = merge(local.tags, { "kl:component" = "network-secondary" })
}
module "cell" {
  source                    = "../../modules/cell"
  audit_lock_mode           = var.audit_lock_mode
  audit_retention_days      = var.audit_retention_days
  region                    = var.region
  auth_lambda_arn           = local.lambda_arns["kl-auth-triggers"]
  tenants_lambda_arn        = local.lambda_arns["kl-tenants"]
  fanout_lambda_arn         = local.lambda_arns["kl-realtime-fanout"]
  reports_worker_lambda_arn = local.lambda_arns["kl-reports-worker"]
  sweeper_lambda_arn        = local.lambda_arns["kl-outbox-sweeper"]
  enable_cognito_triggers   = var.enable_cognito_triggers
  token_validity_hours      = var.token_validity_hours
  refresh_validity_days     = var.refresh_validity_days
  providers                 = { aws = aws, aws.secondary = aws.secondary }
  enable_secondary_region   = var.enable_secondary_region
  secondary_region          = var.secondary_region
  secondary_subnet_ids      = var.enable_secondary_region ? module.secondary_network[0].private_subnet_ids : []
  secondary_vpc_id          = var.enable_secondary_region ? module.secondary_network[0].vpc_id : ""
  secondary_vpc_cidr        = "10.30.0.0/16"
  prefix                    = local.prefix
  cell                      = var.cell
  account_id                = local.account
  vpc_id                    = module.network.vpc_id
  vpc_cidr                  = module.network.vpc_cidr
  subnet_ids                = module.network.private_subnet_ids
  min_acu                   = var.min_acu
  enable_data_api           = true
  max_acu                   = var.max_acu
  enable_rds_proxy          = var.enable_rds_proxy
  deletion_protection       = var.deletion_protection
  backup_retention_days     = var.backup_retention_days
  force_destroy             = local.env != "prod"
  attendance_role_arn       = "arn:${data.aws_partition.current.partition}:iam::${local.account}:role/${local.prefix}-attendance"
  tags                      = local.tags
}
resource "aws_secretsmanager_secret" "stripe" {
  name        = "${local.prefix}-stripe"
  description = "Establecer {api_key, webhook_secret} manualmente; Terraform no guarda el valor"
  tags        = merge(local.tags, { "kl:component" = "billing" })
}
module "compute" {
  source             = "../../modules/compute"
  prefix             = local.prefix
  artifact_dir       = var.lambda_artifacts_dir
  architectures      = var.lambda_architectures
  functions          = local.functions
  log_retention_days = var.lambda_log_retention_days
  tags               = local.tags
}
module "edge" {
  source            = "../../modules/edge"
  providers         = { aws = aws, aws.us_east_1 = aws.us_east_1 }
  prefix            = local.prefix
  cell              = var.cell
  region            = var.region
  account_id        = local.account
  lambda_arns       = module.compute.arns
  domain            = var.domain
  hosted_zone_id    = var.hosted_zone_id
  legacy_php_origin = var.legacy_php_origin
  # Mapa generado por `cargo run -p kl-routes` (no editar a mano) + extras opcionales.
  migrated_legacy_routes = merge(local.generated_routes.migrated_legacy_routes, var.migrated_legacy_routes)
  extra_public_routes    = local.generated_routes.extra_public_routes
  authorizer_ttl_seconds = var.authorizer_ttl_seconds
  http_rate_limit        = var.http_rate_limit
  http_burst_limit       = var.http_burst_limit
  route_throttles        = var.route_throttles
  enable_waf             = var.enable_waf
  waf_rate_limit         = var.waf_rate_limit
  force_destroy          = local.env != "prod"
  tags                   = local.tags
}
module "observability" {
  source              = "../../modules/observability"
  prefix              = local.prefix
  region              = var.region
  function_names      = module.compute.names
  http_api_id         = module.edge.http_api_id
  db_cluster_id       = module.cell.db_cluster_id
  table_names         = module.cell.tables
  dlq_arns            = module.cell.dlq_arns
  alarm_email         = var.notification_email
  enable_cost_anomaly = var.enable_cost_anomaly
  tags                = local.tags
}
module "ci_oidc" {
  count               = var.enable_ci_oidc && local.env == "dev" ? 1 : 0
  source              = "../../modules/ci_oidc"
  prefix              = "kl"
  gitlab_project_path = var.gitlab_project_path
  oidc_thumbprint     = var.gitlab_oidc_thumbprint
  # AWS solo permite condicionar aud/sub: los tres roles confían en `main` y la separación de
  # entornos la dan los "protected environments" de GitLab (aprobación manual en staging/prod).
  branch_by_env    = { dev = "main", staging = "main", prod = "main" }
  state_bucket_arn = var.state_bucket_arn
  account_id       = local.account
  tags             = local.tags
}

resource "aws_lambda_event_source_mapping" "fanout" {
  event_source_arn        = module.cell.fanout_queue_arn
  function_name           = module.compute.arns["kl-realtime-fanout"]
  batch_size              = 10
  function_response_types = ["ReportBatchItemFailures"]
}
resource "aws_lambda_event_source_mapping" "reports" {
  event_source_arn        = module.cell.reports_queue_arn
  function_name           = module.compute.arns["kl-reports-worker"]
  batch_size              = 10
  function_response_types = ["ReportBatchItemFailures"]
}

resource "aws_cloudwatch_event_target" "sweeper" {
  rule = module.cell.sweeper_rule_name
  arn  = module.compute.arns["kl-outbox-sweeper"]
}
resource "aws_lambda_permission" "sweeper" {
  statement_id  = "EventBridgeOutbox"
  action        = "lambda:InvokeFunction"
  function_name = trimsuffix(module.compute.arns["kl-outbox-sweeper"], ":live")
  qualifier     = "live"
  principal     = "events.amazonaws.com"
  source_arn    = module.cell.sweeper_rule_arn
}

# Tareas programadas (EventBridge, horario UTC). Los disparadores de Cognito usan
# kl-auth-triggers y su permiso vive en modules/saas.
locals {
  scheduled_tasks = {
    billing-grace   = { lambda = "kl-billing", schedule = "rate(1 hour)", input = { task = "enforce_grace" } }
    biometric-purge = { lambda = "kl-tenants", schedule = "cron(15 9 * * ? *)", input = { task = "purge_expired_biometrics" } }
    audit-export    = { lambda = "kl-tenants", schedule = "cron(30 9 * * ? *)", input = { task = "export_audit" } }
  }
}
resource "aws_cloudwatch_event_rule" "scheduled" {
  for_each            = local.scheduled_tasks
  name                = "${local.prefix}-${each.key}"
  schedule_expression = each.value.schedule
  tags                = local.tags
}
resource "aws_cloudwatch_event_target" "scheduled" {
  for_each = local.scheduled_tasks
  rule     = aws_cloudwatch_event_rule.scheduled[each.key].name
  arn      = module.compute.arns[each.value.lambda]
  input    = jsonencode(each.value.input)
}
resource "aws_lambda_permission" "scheduled" {
  for_each      = local.scheduled_tasks
  statement_id  = "EventBridge-${each.key}"
  action        = "lambda:InvokeFunction"
  function_name = trimsuffix(module.compute.arns[each.value.lambda], ":live")
  qualifier     = "live"
  principal     = "events.amazonaws.com"
  source_arn    = aws_cloudwatch_event_rule.scheduled[each.key].arn
}

module "dns_validation" {
  count   = var.domain != "" && var.cloudflare_zone_id != "" ? 1 : 0
  source  = "../../modules/dns_cloudflare"
  zone_id = var.cloudflare_zone_id
  records = module.edge.dns_validation_records
}
module "dns_cloudflare" {
  count   = var.domain != "" && var.cloudflare_zone_id != "" ? 1 : 0
  source  = "../../modules/dns_cloudflare"
  zone_id = var.cloudflare_zone_id
  # El dominio raíz puede tener ya otro sitio (p. ej. el PHP actual): solo se toca si se pide.
  records = { for k, v in module.edge.dns_records : k => v if k != "frontend_apex" || var.dns_manage_apex }
}

# API Gateway necesita un rol de CloudWatch a nivel de CUENTA para los logs de la etapa WebSocket.
# Es un ajuste único por cuenta y región; destruir dev no lo revierte (no tiene costo).
resource "aws_iam_role" "apigw_cloudwatch" {
  name               = "${local.prefix}-apigw-cloudwatch"
  assume_role_policy = jsonencode({ Version = "2012-10-17", Statement = [{ Effect = "Allow", Principal = { Service = "apigateway.amazonaws.com" }, Action = "sts:AssumeRole", Condition = { StringEquals = { "aws:SourceAccount" = local.account } } }] })
}
resource "aws_iam_role_policy_attachment" "apigw_cloudwatch" {
  role       = aws_iam_role.apigw_cloudwatch.name
  policy_arn = "arn:${data.aws_partition.current.partition}:iam::aws:policy/service-role/AmazonAPIGatewayPushToCloudWatchLogs"
}
resource "aws_api_gateway_account" "this" {
  cloudwatch_role_arn = aws_iam_role.apigw_cloudwatch.arn
  depends_on          = [aws_iam_role_policy_attachment.apigw_cloudwatch]
}
