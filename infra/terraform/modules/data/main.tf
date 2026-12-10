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
variable "min_acu" {
  type = number
}
variable "max_acu" {
  type = number
}
variable "enable_data_api" {
  description = "RDS Data API (HTTP) para cargar esquema/semilla sin bastión. Solo dev."
  type        = bool
  default     = false
}
variable "auto_pause_seconds" {
  description = "Con min_acu = 0, segundos sin conexiones antes de pausar Aurora (300–86400)."
  type        = number
  default     = 900
}
variable "enable_rds_proxy" {
  type = bool
}
variable "deletion_protection" {
  type = bool
}
variable "backup_retention_days" {
  description = "Días de respaldo continuo de Aurora (recuperación a un punto en el tiempo, 1 a 35)."
  type        = number
  default     = 7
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
# Auditoría externa inmutable (S3 Object Lock). GOVERNANCE permite que un rol con
# s3:BypassGovernanceRetention borre antes de tiempo; COMPLIANCE no lo permite a nadie (ni a root)
# y es IRREVERSIBLE durante la retención: decisión del dueño + revisión legal antes de cambiarlo.
variable "audit_lock_mode" {
  type    = string
  default = "GOVERNANCE"
  validation {
    condition     = contains(["GOVERNANCE", "COMPLIANCE"], var.audit_lock_mode)
    error_message = "audit_lock_mode debe ser GOVERNANCE o COMPLIANCE."
  }
}
# Plazo de retención: requisito legal/fiscal por confirmar (placeholder, no es asesoría legal).
variable "audit_retention_days" {
  type    = number
  default = 30
}
variable "tags" {
  type = map(string)
}

locals {
  name = "${var.prefix}-${var.cell}"
}

resource "aws_kms_key" "data" {
  description             = "${local.name} data"
  deletion_window_in_days = 7
  enable_key_rotation     = true
  tags                    = merge(var.tags, { "kl:component" = "data" })
}

resource "aws_kms_alias" "data" {
  name          = "alias/${local.name}-data"
  target_key_id = aws_kms_key.data.key_id
}

resource "aws_kms_key" "biometric" {
  description             = "${local.name} biometric descriptors"
  deletion_window_in_days = 7
  enable_key_rotation     = true
  policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      { Sid = "AccountAdministration", Effect = "Allow", Principal = { AWS = "arn:aws:iam::${var.account_id}:root" }, Action = "kms:*", Resource = "*" },
      { Sid = "AttendanceCrypto", Effect = "Allow", Principal = { AWS = "arn:aws:iam::${var.account_id}:root" }, Action = ["kms:Decrypt", "kms:GenerateDataKey", "kms:Encrypt", "kms:DescribeKey"], Resource = "*", Condition = { StringEquals = { "aws:PrincipalArn" = var.attendance_role_arn } } }
    ]
  })
  tags = merge(var.tags, { "kl:component" = "biometric" })
}

resource "aws_kms_alias" "biometric" {
  name          = "alias/${local.name}-biometric"
  target_key_id = aws_kms_key.biometric.key_id
}

resource "aws_security_group" "database" {
  name   = "${local.name}-aurora"
  vpc_id = var.vpc_id
  tags   = merge(var.tags, { "kl:component" = "database" })
}

resource "aws_vpc_security_group_ingress_rule" "database" {
  security_group_id = aws_security_group.database.id
  cidr_ipv4         = var.vpc_cidr
  from_port         = 3306
  to_port           = 3306
  ip_protocol       = "tcp"
}

resource "aws_db_subnet_group" "main" {
  name       = "${local.name}-db"
  subnet_ids = var.subnet_ids
  tags       = var.tags
}

# VERIFY IN REGION BEFORE APPLY: Aurora Serverless v2 engine minor and RDS Proxy.
resource "aws_rds_cluster" "main" {
  cluster_identifier          = "${local.name}-aurora"
  engine                      = "aurora-mysql"
  engine_mode                 = "provisioned"
  engine_version              = "8.0.mysql_aurora.3.08.0"
  database_name               = "kitchenlink"
  master_username             = "kladmin"
  manage_master_user_password = true
  enable_http_endpoint        = var.enable_data_api
  storage_encrypted           = true
  kms_key_id                  = aws_kms_key.data.arn
  db_subnet_group_name        = aws_db_subnet_group.main.name
  vpc_security_group_ids      = [aws_security_group.database.id]
  deletion_protection         = var.deletion_protection
  backup_retention_period     = var.backup_retention_days
  preferred_backup_window     = "08:00-09:00"
  skip_final_snapshot         = !var.deletion_protection
  final_snapshot_identifier   = var.deletion_protection ? "${local.name}-final" : null
  serverlessv2_scaling_configuration {
    min_capacity             = var.min_acu
    max_capacity             = var.max_acu
    seconds_until_auto_pause = var.min_acu == 0 ? var.auto_pause_seconds : null
  }
  tags = merge(var.tags, { "kl:component" = "database" })
}

resource "aws_rds_cluster_instance" "writer" {
  identifier         = "${local.name}-writer"
  cluster_identifier = aws_rds_cluster.main.id
  instance_class     = "db.serverless"
  engine             = aws_rds_cluster.main.engine
  engine_version     = aws_rds_cluster.main.engine_version
  tags               = merge(var.tags, { "kl:component" = "database" })
}

resource "aws_iam_role" "proxy" {
  count              = var.enable_rds_proxy ? 1 : 0
  name               = "${local.name}-rds-proxy"
  assume_role_policy = jsonencode({ Version = "2012-10-17", Statement = [{ Effect = "Allow", Principal = { Service = "rds.amazonaws.com" }, Action = "sts:AssumeRole" }] })
  tags               = var.tags
}

resource "aws_iam_role_policy" "proxy" {
  count  = var.enable_rds_proxy ? 1 : 0
  role   = aws_iam_role.proxy[0].id
  name   = "${local.name}-rds-proxy"
  policy = jsonencode({ Version = "2012-10-17", Statement = [{ Effect = "Allow", Action = ["secretsmanager:GetSecretValue", "kms:Decrypt"], Resource = [aws_rds_cluster.main.master_user_secret[0].secret_arn, aws_kms_key.data.arn] }] })
}

resource "aws_db_proxy" "main" {
  count                  = var.enable_rds_proxy ? 1 : 0
  name                   = "${local.name}-proxy"
  engine_family          = "MYSQL"
  role_arn               = aws_iam_role.proxy[0].arn
  vpc_subnet_ids         = var.subnet_ids
  vpc_security_group_ids = [aws_security_group.database.id]
  require_tls            = true
  auth {
    auth_scheme = "SECRETS"
    secret_arn  = aws_rds_cluster.main.master_user_secret[0].secret_arn
    iam_auth    = "DISABLED"
  }
  tags = var.tags
}

resource "aws_db_proxy_default_target_group" "main" {
  count         = var.enable_rds_proxy ? 1 : 0
  db_proxy_name = aws_db_proxy.main[0].name
}

resource "aws_db_proxy_target" "main" {
  count                 = var.enable_rds_proxy ? 1 : 0
  db_proxy_name         = aws_db_proxy.main[0].name
  target_group_name     = aws_db_proxy_default_target_group.main[0].name
  db_cluster_identifier = aws_rds_cluster.main.id
}

resource "aws_dynamodb_table" "connections" {
  name             = "${local.name}-connections"
  billing_mode     = "PAY_PER_REQUEST"
  stream_enabled   = var.enable_secondary_region
  stream_view_type = var.enable_secondary_region ? "NEW_AND_OLD_IMAGES" : null
  hash_key         = "pk"
  attribute {
    name = "pk"
    type = "S"
  }
  attribute {
    name = "topic"
    type = "S"
  }
  global_secondary_index {
    name            = "topic-index"
    hash_key        = "topic"
    projection_type = "ALL"
  }
  ttl {
    attribute_name = "expires_at"
    enabled        = true
  }
  server_side_encryption {
    enabled = true
  }
  # VERIFY IN REGION BEFORE APPLY: DynamoDB global tables pairing.
  dynamic "replica" {
    for_each = var.enable_secondary_region ? [var.secondary_region] : []
    content {
      region_name    = replica.value
      propagate_tags = true
    }
  }
  tags = merge(var.tags, { "kl:component" = "connections" })
}

resource "aws_dynamodb_table" "sessions" {
  name             = "${local.name}-sessions"
  billing_mode     = "PAY_PER_REQUEST"
  stream_enabled   = var.enable_secondary_region
  stream_view_type = var.enable_secondary_region ? "NEW_AND_OLD_IMAGES" : null
  hash_key         = "pk"
  attribute {
    name = "pk"
    type = "S"
  }
  # VERIFY IN REGION BEFORE APPLY: DynamoDB global tables pairing.
  dynamic "replica" {
    for_each = var.enable_secondary_region ? [var.secondary_region] : []
    content {
      region_name    = replica.value
      propagate_tags = true
    }
  }
  tags = merge(var.tags, { "kl:component" = "sessions" })
}

resource "aws_dynamodb_table" "idempotency" {
  name             = "${local.name}-idempotency"
  billing_mode     = "PAY_PER_REQUEST"
  stream_enabled   = var.enable_secondary_region
  stream_view_type = var.enable_secondary_region ? "NEW_AND_OLD_IMAGES" : null
  hash_key         = "pk"
  attribute {
    name = "pk"
    type = "S"
  }
  ttl {
    attribute_name = "expires_at"
    enabled        = true
  }
  # VERIFY IN REGION BEFORE APPLY: DynamoDB global tables pairing.
  dynamic "replica" {
    for_each = var.enable_secondary_region ? [var.secondary_region] : []
    content {
      region_name    = replica.value
      propagate_tags = true
    }
  }
  tags = merge(var.tags, { "kl:component" = "idempotency" })
}

resource "aws_dynamodb_table" "directory" {
  name             = "${local.name}-directory"
  billing_mode     = "PAY_PER_REQUEST"
  stream_enabled   = var.enable_secondary_region
  stream_view_type = var.enable_secondary_region ? "NEW_AND_OLD_IMAGES" : null
  hash_key         = "pk"
  attribute {
    name = "pk"
    type = "S"
  }
  # VERIFY IN REGION BEFORE APPLY: DynamoDB global tables pairing.
  dynamic "replica" {
    for_each = var.enable_secondary_region ? [var.secondary_region] : []
    content {
      region_name    = replica.value
      propagate_tags = true
    }
  }
  tags = merge(var.tags, { "kl:component" = "directory" })
}

# Solicitudes de cotización de equipo desde la landing (ADR-0021). Una sola partición "QUOTE"
# con sk = "<fecha ISO>#<id>": la consola las lista en orden con un Query, sin Scan.
# Datos de prospectos (nombre, correo, teléfono): se borran solos al año por TTL.
resource "aws_dynamodb_table" "leads" {
  name         = "${local.name}-leads"
  billing_mode = "PAY_PER_REQUEST"
  hash_key     = "pk"
  range_key    = "sk"
  attribute {
    name = "pk"
    type = "S"
  }
  attribute {
    name = "sk"
    type = "S"
  }
  ttl {
    attribute_name = "expires_at"
    enabled        = true
  }
  point_in_time_recovery {
    enabled = false
  }
  server_side_encryption {
    enabled = true
  }
  tags = merge(var.tags, { "kl:component" = "leads" })
}

resource "aws_dynamodb_table" "usage" {
  name             = "${local.name}-usage"
  billing_mode     = "PAY_PER_REQUEST"
  stream_enabled   = var.enable_secondary_region
  stream_view_type = var.enable_secondary_region ? "NEW_AND_OLD_IMAGES" : null
  hash_key         = "pk"
  attribute {
    name = "pk"
    type = "S"
  }
  ttl {
    attribute_name = "expires_at"
    enabled        = true
  }
  # VERIFY IN REGION BEFORE APPLY: DynamoDB global tables pairing.
  dynamic "replica" {
    for_each = var.enable_secondary_region ? [var.secondary_region] : []
    content {
      region_name    = replica.value
      propagate_tags = true
    }
  }
  tags = merge(var.tags, { "kl:component" = "usage" })
}

resource "aws_s3_bucket" "audit" {
  bucket = "${var.prefix}-audit"
  # Object Lock solo puede activarse al crear el bucket y no se puede desactivar después.
  object_lock_enabled = true
  force_destroy       = false
  tags                = merge(var.tags, { "kl:component" = "audit" })
}
resource "aws_s3_bucket_public_access_block" "audit" {
  bucket                  = aws_s3_bucket.audit.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}
resource "aws_s3_bucket_versioning" "audit" {
  bucket = aws_s3_bucket.audit.id
  versioning_configuration {
    status = "Enabled"
  }
}
resource "aws_s3_bucket_server_side_encryption_configuration" "audit" {
  bucket = aws_s3_bucket.audit.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm     = "aws:kms"
      kms_master_key_id = aws_kms_key.data.arn
    }
    bucket_key_enabled = true
  }
}
resource "aws_s3_bucket_object_lock_configuration" "audit" {
  bucket = aws_s3_bucket.audit.id
  rule {
    default_retention {
      mode = var.audit_lock_mode
      days = var.audit_retention_days
    }
  }
  depends_on = [aws_s3_bucket_versioning.audit]
}

resource "aws_s3_bucket" "data" {
  bucket        = "${var.prefix}-data"
  force_destroy = var.force_destroy
  tags          = merge(var.tags, { "kl:component" = "data" })
}

resource "aws_s3_bucket_public_access_block" "data" {
  bucket                  = aws_s3_bucket.data.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_versioning" "data" {
  bucket = aws_s3_bucket.data.id
  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_server_side_encryption_configuration" "data" {
  bucket = aws_s3_bucket.data.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm     = "aws:kms"
      kms_master_key_id = aws_kms_key.data.arn
    }
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "data" {
  bucket = aws_s3_bucket.data.id
  rule {
    id     = "noncurrent-versions"
    status = "Enabled"
    filter {}
    noncurrent_version_expiration {
      noncurrent_days = 90
    }
  }
}

output "db_endpoint" {
  value = var.enable_rds_proxy ? aws_db_proxy.main[0].endpoint : aws_rds_cluster.main.endpoint
}
output "db_secret_arn" {
  value = aws_rds_cluster.main.master_user_secret[0].secret_arn
}
output "db_cluster_id" {
  value = aws_rds_cluster.main.id
}
output "db_cluster_arn" {
  value = aws_rds_cluster.main.arn
}
output "tables" {
  value = {
    connections = aws_dynamodb_table.connections.name
    sessions    = aws_dynamodb_table.sessions.name
    idempotency = aws_dynamodb_table.idempotency.name
    directory   = aws_dynamodb_table.directory.name
    usage       = aws_dynamodb_table.usage.name
    leads       = aws_dynamodb_table.leads.name
  }
}
output "table_arns" {
  value = {
    connections = aws_dynamodb_table.connections.arn
    sessions    = aws_dynamodb_table.sessions.arn
    idempotency = aws_dynamodb_table.idempotency.arn
    directory   = aws_dynamodb_table.directory.arn
    usage       = aws_dynamodb_table.usage.arn
    leads       = aws_dynamodb_table.leads.arn
  }
}
output "bucket" {
  value = aws_s3_bucket.data.bucket
}
output "bucket_arn" {
  value = aws_s3_bucket.data.arn
}
output "audit_bucket" {
  value = aws_s3_bucket.audit.bucket
}
output "audit_bucket_arn" {
  value = aws_s3_bucket.audit.arn
}
output "data_kms_arn" {
  value = aws_kms_key.data.arn
}
output "biometric_kms_arn" {
  value = aws_kms_key.biometric.arn
}

# VERIFY IN REGION BEFORE APPLY: Aurora Global Database secondary pairing and engine support.
resource "aws_rds_global_cluster" "main" {
  count                        = var.enable_secondary_region ? 1 : 0
  global_cluster_identifier    = "${local.name}-global"
  source_db_cluster_identifier = aws_rds_cluster.main.arn
  deletion_protection          = var.deletion_protection
  force_destroy                = !var.deletion_protection
}
resource "aws_security_group" "secondary_database" {
  count    = var.enable_secondary_region ? 1 : 0
  provider = aws.secondary
  name     = "${local.name}-secondary-aurora"
  vpc_id   = var.secondary_vpc_id
  tags     = merge(var.tags, { "kl:component" = "database-secondary" })
}
resource "aws_vpc_security_group_ingress_rule" "secondary_database" {
  count             = var.enable_secondary_region ? 1 : 0
  provider          = aws.secondary
  security_group_id = aws_security_group.secondary_database[0].id
  cidr_ipv4         = var.secondary_vpc_cidr
  from_port         = 3306
  to_port           = 3306
  ip_protocol       = "tcp"
}
resource "aws_db_subnet_group" "secondary" {
  count      = var.enable_secondary_region ? 1 : 0
  provider   = aws.secondary
  name       = "${local.name}-secondary-db"
  subnet_ids = var.secondary_subnet_ids
  tags       = var.tags
}
resource "aws_rds_cluster" "secondary" {
  count                     = var.enable_secondary_region ? 1 : 0
  provider                  = aws.secondary
  cluster_identifier        = "${local.name}-secondary"
  global_cluster_identifier = aws_rds_global_cluster.main[0].id
  engine                    = "aurora-mysql"
  engine_version            = aws_rds_cluster.main.engine_version
  db_subnet_group_name      = aws_db_subnet_group.secondary[0].name
  vpc_security_group_ids    = [aws_security_group.secondary_database[0].id]
  storage_encrypted         = true
  deletion_protection       = var.deletion_protection
  skip_final_snapshot       = !var.deletion_protection
  final_snapshot_identifier = var.deletion_protection ? "${local.name}-secondary-final" : null
  engine_mode               = "provisioned"
  serverlessv2_scaling_configuration {
    min_capacity = var.min_acu
    max_capacity = var.max_acu
  }
  tags = merge(var.tags, { "kl:component" = "database-secondary" })
}
resource "aws_rds_cluster_instance" "secondary" {
  count              = var.enable_secondary_region ? 1 : 0
  provider           = aws.secondary
  identifier         = "${local.name}-secondary-reader"
  cluster_identifier = aws_rds_cluster.secondary[0].id
  instance_class     = "db.serverless"
  engine             = aws_rds_cluster.secondary[0].engine
  engine_version     = aws_rds_cluster.secondary[0].engine_version
  tags               = var.tags
}
