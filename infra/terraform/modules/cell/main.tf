terraform {
  required_providers {
    aws = { source = "hashicorp/aws", configuration_aliases = [aws.secondary] }
  }
}
variable "prefix" {
  type = string
}
variable "cell" {
  type = string
}
variable "account_id" {
  type = string
}
variable "vpc_id" {
  type = string
}
variable "vpc_cidr" {
  type = string
}
variable "subnet_ids" {
  type = list(string)
}
variable "enable_data_api" {
  type    = bool
  default = false
}
variable "min_acu" {
  type = number
}
variable "max_acu" {
  type = number
}
variable "enable_rds_proxy" {
  type = bool
}
variable "deletion_protection" {
  type = bool
}
variable "backup_retention_days" {
  type    = number
  default = 7
}
variable "force_destroy" {
  type = bool
}
variable "enable_secondary_region" {
  type = bool
}
variable "secondary_region" {
  type = string
}
variable "secondary_subnet_ids" {
  type = list(string)
}
variable "secondary_vpc_id" {
  type = string
}
variable "secondary_vpc_cidr" {
  type = string
}
variable "attendance_role_arn" {
  type = string
}
variable "audit_lock_mode" {
  type    = string
  default = "GOVERNANCE"
}
variable "audit_retention_days" {
  type    = number
  default = 30
}
variable "region" {
  type = string
}
variable "auth_lambda_arn" {
  type = string
}
variable "tenants_lambda_arn" {
  type = string
}
variable "fanout_lambda_arn" {
  type = string
}
variable "reports_worker_lambda_arn" {
  type = string
}
variable "sweeper_lambda_arn" {
  type = string
}
variable "enable_cognito_triggers" {
  type = bool
}
variable "token_validity_hours" {
  type = number
}
variable "refresh_validity_days" {
  type = number
}
variable "tags" {
  type = map(string)
}
module "data" {
  source                  = "../data"
  providers               = { aws = aws, aws.secondary = aws.secondary }
  enable_secondary_region = var.enable_secondary_region
  secondary_region        = var.secondary_region
  secondary_subnet_ids    = var.secondary_subnet_ids
  secondary_vpc_id        = var.secondary_vpc_id
  secondary_vpc_cidr      = var.secondary_vpc_cidr
  prefix                  = var.prefix
  cell                    = var.cell
  account_id              = var.account_id
  vpc_id                  = var.vpc_id
  vpc_cidr                = var.vpc_cidr
  subnet_ids              = var.subnet_ids
  min_acu                 = var.min_acu
  enable_data_api         = var.enable_data_api
  max_acu                 = var.max_acu
  enable_rds_proxy        = var.enable_rds_proxy
  deletion_protection     = var.deletion_protection
  backup_retention_days   = var.backup_retention_days
  force_destroy           = var.force_destroy
  attendance_role_arn     = var.attendance_role_arn
  audit_lock_mode         = var.audit_lock_mode
  audit_retention_days    = var.audit_retention_days
  tags                    = merge(var.tags, { "kl:cell" = var.cell })
}
output "db_endpoint" {
  value = module.data.db_endpoint
}
output "db_secret_arn" {
  value = module.data.db_secret_arn
}
output "db_cluster_arn" {
  value = module.data.db_cluster_arn
}
output "db_cluster_id" {
  value = module.data.db_cluster_id
}
output "tables" {
  value = module.data.tables
}
output "table_arns" {
  value = module.data.table_arns
}
output "bucket" {
  value = module.data.bucket
}
output "bucket_arn" {
  value = module.data.bucket_arn
}
output "audit_bucket" {
  value = module.data.audit_bucket
}
output "audit_bucket_arn" {
  value = module.data.audit_bucket_arn
}
output "data_kms_arn" {
  value = module.data.data_kms_arn
}
output "biometric_kms_arn" {
  value = module.data.biometric_kms_arn
}

module "saas" {
  source                    = "../saas"
  prefix                    = var.prefix
  region                    = var.region
  account_id                = var.account_id
  auth_lambda_arn           = var.auth_lambda_arn
  tenants_lambda_arn        = var.tenants_lambda_arn
  fanout_lambda_arn         = var.fanout_lambda_arn
  reports_worker_lambda_arn = var.reports_worker_lambda_arn
  sweeper_lambda_arn        = var.sweeper_lambda_arn
  enable_cognito_triggers   = var.enable_cognito_triggers
  token_validity_hours      = var.token_validity_hours
  refresh_validity_days     = var.refresh_validity_days
  tags                      = merge(var.tags, { "kl:cell" = var.cell })
}
output "user_pool_id" {
  value = module.saas.user_pool_id
}
output "user_pool_arn" {
  value = module.saas.user_pool_arn
}
output "client_id" {
  value = module.saas.client_id
}
output "bus_name" {
  value = module.saas.bus_name
}
output "bus_arn" {
  value = module.saas.bus_arn
}
output "fanout_queue_arn" {
  value = module.saas.fanout_queue_arn
}
output "reports_queue_arn" {
  value = module.saas.reports_queue_arn
}
output "reports_queue_url" {
  value = module.saas.reports_queue_url
}
output "dlq_arns" {
  value = module.saas.dlq_arns
}
output "provision_arn" {
  value = module.saas.provision_arn
}
output "offboard_arn" {
  value = module.saas.offboard_arn
}
output "sweeper_rule_name" {
  value = module.saas.sweeper_rule_name
}
output "sweeper_rule_arn" {
  value = module.saas.sweeper_rule_arn
}
