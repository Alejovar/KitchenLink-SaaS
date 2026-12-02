variable "prefix" {
  type = string
}
variable "artifact_dir" {
  type = string
}
variable "architectures" {
  type = list(string)
}
variable "functions" {
  type = map(object({
    memory_size          = number
    timeout              = number
    environment          = map(string)
    vpc_subnet_ids       = optional(list(string), [])
    vpc_security_groups  = optional(list(string), [])
    policy_json          = string
    reserved_concurrency = optional(number)
  }))
}
variable "log_retention_days" {
  type = number
}
variable "tags" {
  type = map(string)
}

resource "aws_iam_role" "lambda" {
  for_each = var.functions
  name     = "${var.prefix}-${trimprefix(each.key, "kl-")}"
  assume_role_policy = jsonencode({
    Version   = "2012-10-17"
    Statement = [{ Effect = "Allow", Principal = { Service = "lambda.amazonaws.com" }, Action = "sts:AssumeRole" }]
  })
  tags = merge(var.tags, { "kl:component" = each.key })
}

resource "aws_iam_role_policy" "lambda" {
  for_each = var.functions
  name     = "${var.prefix}-${trimprefix(each.key, "kl-")}-access"
  role     = aws_iam_role.lambda[each.key].id
  policy   = each.value.policy_json
}

resource "aws_iam_role_policy_attachment" "vpc" {
  for_each   = { for k, v in var.functions : k => v if length(v.vpc_subnet_ids) > 0 }
  role       = aws_iam_role.lambda[each.key].name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AWSLambdaVPCAccessExecutionRole"
}

resource "aws_cloudwatch_log_group" "lambda" {
  for_each          = var.functions
  name              = "/aws/lambda/${var.prefix}-${trimprefix(each.key, "kl-")}"
  retention_in_days = var.log_retention_days
  tags              = merge(var.tags, { "kl:component" = each.key })
}

resource "aws_lambda_function" "this" {
  for_each                       = var.functions
  function_name                  = "${var.prefix}-${trimprefix(each.key, "kl-")}"
  role                           = aws_iam_role.lambda[each.key].arn
  package_type                   = "Zip"
  runtime                        = "provided.al2023"
  handler                        = "bootstrap"
  architectures                  = var.architectures
  filename                       = "${var.artifact_dir}/${each.key}/bootstrap.zip"
  source_code_hash               = try(filebase64sha256("${var.artifact_dir}/${each.key}/bootstrap.zip"), null)
  memory_size                    = each.value.memory_size
  timeout                        = each.value.timeout
  reserved_concurrent_executions = each.value.reserved_concurrency
  # Cada despliegue publica una versión inmutable; el tráfico va al alias `live`.
  publish = true
  tracing_config {
    mode = "Active"
  }
  environment {
    variables = each.value.environment
  }
  dynamic "vpc_config" {
    for_each = length(each.value.vpc_subnet_ids) > 0 ? [1] : []
    content {
      subnet_ids         = each.value.vpc_subnet_ids
      security_group_ids = each.value.vpc_security_groups
    }
  }
  depends_on = [aws_cloudwatch_log_group.lambda, aws_iam_role_policy.lambda]
  tags       = merge(var.tags, { "kl:component" = each.key })
}

# Alias `live`: API Gateway, Cognito, SQS y Scheduler invocan el alias, no $LATEST.
# Rollback = mover el alias a la versión anterior (`aws lambda update-alias`), sin redeploy.
resource "aws_lambda_alias" "live" {
  for_each         = var.functions
  name             = "live"
  function_name    = aws_lambda_function.this[each.key].function_name
  function_version = aws_lambda_function.this[each.key].version
  # Si el job de rollback de CI mueve el alias, el siguiente despliegue lo vuelve a fijar en la
  # versión recién publicada.
}

output "arns" {
  value = { for k, v in aws_lambda_alias.live : k => v.arn }
}

output "unqualified_arns" {
  value = { for k, v in aws_lambda_function.this : k => v.arn }
}
output "names" {
  value = { for k, v in aws_lambda_function.this : k => v.function_name }
}
output "role_arns" {
  value = { for k, v in aws_iam_role.lambda : k => v.arn }
}
