variable "prefix" {
  type = string
}
variable "region" {
  type = string
}
variable "account_id" {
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

resource "aws_cognito_user_pool" "main" {
  name = "${var.prefix}-users"
  username_configuration {
    case_sensitive = false
  }
  admin_create_user_config {
    allow_admin_create_user_only = true
  }
  dynamic "schema" {
    for_each = { tenant_id = 36, branch_id = 20, role = 32, legacy_user_id = 20 }
    content {
      name                = schema.key
      attribute_data_type = "String"
      mutable             = true
      required            = false
      string_attribute_constraints {
        min_length = "0"
        max_length = tostring(schema.value)
      }
    }
  }
  # VERIFY IN REGION BEFORE APPLY: Cognito V2 trigger support and Lambda arm64.
  dynamic "lambda_config" {
    for_each = var.enable_cognito_triggers ? [1] : []
    content {
      pre_token_generation_config {
        lambda_arn     = var.auth_lambda_arn
        lambda_version = "V2_0"
      }
      user_migration                 = var.auth_lambda_arn
      define_auth_challenge          = var.auth_lambda_arn
      create_auth_challenge          = var.auth_lambda_arn
      verify_auth_challenge_response = var.auth_lambda_arn
    }
  }
  tags = merge(var.tags, { "kl:component" = "identity" })
}

resource "aws_cognito_user_pool_client" "app" {
  name                   = "${var.prefix}-app"
  user_pool_id           = aws_cognito_user_pool.main.id
  generate_secret        = false
  explicit_auth_flows    = ["ALLOW_USER_PASSWORD_AUTH", "ALLOW_REFRESH_TOKEN_AUTH", "ALLOW_USER_SRP_AUTH"]
  access_token_validity  = var.token_validity_hours
  id_token_validity      = var.token_validity_hours
  refresh_token_validity = var.refresh_validity_days
  token_validity_units {
    access_token  = "hours"
    id_token      = "hours"
    refresh_token = "days"
  }
  prevent_user_existence_errors = "ENABLED"
}

resource "aws_cognito_user_group" "roles" {
  for_each     = toset(["manager", "waiter", "kitchen", "hostess", "bar", "cashier", "superadmin"])
  name         = each.key
  user_pool_id = aws_cognito_user_pool.main.id
}

# VERIFY IN REGION BEFORE APPLY: EventBridge, Step Functions and scheduler availability.
resource "aws_cloudwatch_event_bus" "main" {
  name = "${var.prefix}-bus"
  tags = merge(var.tags, { "kl:component" = "events" })
}

resource "aws_sqs_queue" "fanout_dlq" {
  name = "${var.prefix}-fanout-dlq"
  tags = var.tags
}
resource "aws_sqs_queue" "fanout" {
  name                       = "${var.prefix}-fanout"
  visibility_timeout_seconds = 180
  redrive_policy             = jsonencode({ deadLetterTargetArn = aws_sqs_queue.fanout_dlq.arn, maxReceiveCount = 5 })
  tags                       = var.tags
}
resource "aws_sqs_queue" "reports_dlq" {
  name = "${var.prefix}-reports-dlq"
  tags = var.tags
}
resource "aws_sqs_queue" "reports" {
  name                       = "${var.prefix}-reports"
  visibility_timeout_seconds = 720
  redrive_policy             = jsonencode({ deadLetterTargetArn = aws_sqs_queue.reports_dlq.arn, maxReceiveCount = 5 })
  tags                       = var.tags
}

resource "aws_cloudwatch_event_rule" "domain" {
  name           = "${var.prefix}-domain-fanout"
  event_bus_name = aws_cloudwatch_event_bus.main.name
  event_pattern  = jsonencode({ source = ["kitchenlink.orders", "kitchenlink.kitchen", "kitchenlink.cashier", "kitchenlink.inventory", "kitchenlink.reservations", "kitchenlink.reports", "kitchenlink.billing", "kitchenlink.attendance"] })
  tags           = var.tags
}

resource "aws_cloudwatch_event_target" "fanout" {
  rule           = aws_cloudwatch_event_rule.domain.name
  event_bus_name = aws_cloudwatch_event_bus.main.name
  arn            = aws_sqs_queue.fanout.arn
}

resource "aws_sqs_queue_policy" "fanout" {
  queue_url = aws_sqs_queue.fanout.id
  policy    = jsonencode({ Version = "2012-10-17", Statement = [{ Effect = "Allow", Principal = { Service = "events.amazonaws.com" }, Action = "sqs:SendMessage", Resource = aws_sqs_queue.fanout.arn, Condition = { ArnEquals = { "aws:SourceArn" = aws_cloudwatch_event_rule.domain.arn } } }] })
}

resource "aws_cloudwatch_event_rule" "sweeper" {
  name                = "${var.prefix}-outbox-minute"
  schedule_expression = "rate(1 minute)"
  tags                = var.tags
}
resource "aws_iam_role" "states" {
  name               = "${var.prefix}-tenant-states"
  assume_role_policy = jsonencode({ Version = "2012-10-17", Statement = [{ Effect = "Allow", Principal = { Service = "states.amazonaws.com" }, Action = "sts:AssumeRole" }] })
  tags               = var.tags
}
resource "aws_iam_role_policy" "states" {
  role   = aws_iam_role.states.id
  name   = "${var.prefix}-invoke-tenants"
  policy = jsonencode({ Version = "2012-10-17", Statement = [{ Effect = "Allow", Action = "lambda:InvokeFunction", Resource = [var.tenants_lambda_arn, "${var.tenants_lambda_arn}:*"] }] })
}
resource "aws_sfn_state_machine" "provision" {
  name       = "${var.prefix}-tenant-provision"
  role_arn   = aws_iam_role.states.arn
  definition = templatefile("${path.module}/provision.asl.json.tftpl", { lambda_arn = var.tenants_lambda_arn })
  tags       = var.tags
}
resource "aws_sfn_state_machine" "offboard" {
  name       = "${var.prefix}-tenant-offboard"
  role_arn   = aws_iam_role.states.arn
  definition = templatefile("${path.module}/offboard.asl.json.tftpl", { lambda_arn = var.tenants_lambda_arn })
  tags       = var.tags
}

output "user_pool_id" {
  value = aws_cognito_user_pool.main.id
}
output "user_pool_arn" {
  value = aws_cognito_user_pool.main.arn
}
output "client_id" {
  value = aws_cognito_user_pool_client.app.id
}
output "bus_name" {
  value = aws_cloudwatch_event_bus.main.name
}
output "bus_arn" {
  value = aws_cloudwatch_event_bus.main.arn
}
output "fanout_queue_arn" {
  value = aws_sqs_queue.fanout.arn
}
output "reports_queue_arn" {
  value = aws_sqs_queue.reports.arn
}
output "reports_queue_url" {
  value = aws_sqs_queue.reports.id
}
output "dlq_arns" {
  value = [aws_sqs_queue.fanout_dlq.arn, aws_sqs_queue.reports_dlq.arn]
}
output "provision_arn" {
  value = aws_sfn_state_machine.provision.arn
}
output "offboard_arn" {
  value = aws_sfn_state_machine.offboard.arn
}
output "sweeper_rule_name" {
  value = aws_cloudwatch_event_rule.sweeper.name
}
output "sweeper_rule_arn" {
  value = aws_cloudwatch_event_rule.sweeper.arn
}


# Cognito debe poder invocar la Lambda de triggers (kl-auth-triggers).
resource "aws_lambda_permission" "cognito_triggers" {
  count         = var.enable_cognito_triggers ? 1 : 0
  statement_id  = "AllowCognitoTriggers"
  action        = "lambda:InvokeFunction"
  function_name = trimsuffix(var.auth_lambda_arn, ":live")
  qualifier     = "live"
  principal     = "cognito-idp.amazonaws.com"
  source_arn    = aws_cognito_user_pool.main.arn
}
