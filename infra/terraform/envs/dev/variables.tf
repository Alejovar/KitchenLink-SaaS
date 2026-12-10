variable "region" {
  type    = string
  default = "mx-central-1"
}
variable "secondary_region" {
  type    = string
  default = "us-east-2"
}
variable "enable_secondary_region" {
  type    = bool
  default = false
}
variable "cell" {
  type    = string
  default = "c1"
}
variable "availability_zones" {
  type = list(string)
}
variable "vpc_cidr" {
  type    = string
  default = "10.20.0.0/16"
}
variable "monthly_budget_usd" {
  type = number
}
variable "notification_email" {
  type = string
}
variable "min_acu" {
  description = "0 = Aurora se pausa sin uso (dev). La primera conexión tras la pausa tarda ~15 s."
  type        = number
  default     = 0
}
variable "endpoint_az_count" {
  description = "Zonas con endpoints de interfaz; dev usa 1 para reducir costo."
  type        = number
  default     = 1
}
variable "max_acu" {
  type    = number
  default = 4
}
variable "enable_rds_proxy" {
  type    = bool
  default = false
}
variable "interface_endpoints" {
  type = set(string)
  # Servicios que llaman las Lambdas dentro de la VPC (no hay NAT): secretos/KMS (kl-db, biometría),
  # EventBridge (outbox), SQS (reportes), Cognito (auth/tenants) y Step Functions (tenants).
  default = ["secretsmanager", "kms", "events", "sqs", "cognito-idp", "states", "lambda"]
}
variable "lambda_artifacts_dir" {
  type    = string
  default = "../../../../target/lambda"
}
variable "lambda_architectures" {
  type    = list(string)
  default = ["arm64"]
}
variable "lambda_log_retention_days" {
  type    = number
  default = 14
}
variable "authorizer_ttl_seconds" {
  type    = number
  default = 60
}
variable "http_rate_limit" {
  type    = number
  default = 1000
}
variable "http_burst_limit" {
  type    = number
  default = 500
}
variable "route_throttles" {
  type    = map(object({ rate = number, burst = number }))
  default = {}
}
variable "domain" {
  type    = string
  default = ""
}
variable "hosted_zone_id" {
  type    = string
  default = ""
}
variable "legacy_php_origin" {
  type    = string
  default = ""
}
variable "migrated_legacy_routes" {
  type    = map(string)
  default = {}
}
variable "enable_waf" {
  type    = bool
  default = false
}
variable "waf_rate_limit" {
  type    = number
  default = 2000
}
variable "token_validity_hours" {
  type    = number
  default = 1
}
variable "refresh_validity_days" {
  type    = number
  default = 30
}
variable "enable_cost_anomaly" {
  type    = bool
  default = false
}
variable "gitlab_project_path" {
  type    = string
  default = ""
}
variable "gitlab_oidc_thumbprint" {
  type    = string
  default = ""
}
variable "state_bucket_arn" {
  type    = string
  default = ""
}
variable "enable_ci_oidc" {
  type    = bool
  default = false
}
variable "enable_route53_tenant_records" {
  type    = bool
  default = false
}
variable "ws_endpoint_override" {
  type    = string
  default = ""
}
variable "enable_cognito_triggers" {
  type    = bool
  default = false
}
variable "deletion_protection" {
  type    = bool
  default = false
}

variable "audit_lock_mode" {
  description = "GOVERNANCE (por defecto) o COMPLIANCE (irreversible durante la retención; requiere aprobación)."
  type        = string
  default     = "GOVERNANCE"
}
variable "audit_retention_days" {
  description = "Retención Object Lock de la auditoría. Placeholder: confirmar plazo legal/fiscal."
  type        = number
  default     = 30
}
variable "cloudflare_zone_id" {
  description = "Zone ID de Cloudflare (no es secreto). Vacío = sin registros DNS gestionados."
  type        = string
  default     = ""
}
variable "dns_manage_apex" {
  description = "true = el dominio raíz apunta a CloudFront (reemplaza lo que haya ahí)."
  type        = bool
  default     = false
}
variable "stripe_prices" {
  description = "Precios de Stripe por plan y periodo: {starter_monthly, starter_annual, pro_monthly, pro_annual, enterprise_monthly, enterprise_annual} → price_… (por sucursal). No son secretos."
  type        = map(string)
  default     = {}
}

variable "stripe_setup_prices" {
  description = "Implementación (pago único con el primer cobro): {starter, pro, branch} → price_… de Stripe. branch = cada sucursal adicional de Pro. No son secretos."
  type        = map(string)
  default     = {}
}

variable "stripe_setup_coupon" {
  description = "Cupón de Stripe (50 %, una vez, solo productos de implementación) que se aplica al contratar el plan anual. Vacío = sin descuento."
  type        = string
  default     = ""
}

variable "setup_fee_since" {
  description = "Los restaurantes dados de alta antes de esta fecha (AAAA-MM-DD) no pagan implementación. Vacío = todos los nuevos pagan."
  type        = string
  default     = ""
}

variable "backup_retention_days" {
  description = "Días de respaldo continuo de Aurora (recuperación a un punto en el tiempo)."
  type        = number
  default     = 7
}
