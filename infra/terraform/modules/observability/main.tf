data "aws_caller_identity" "current" {}
variable "prefix" {
  type = string
}
variable "region" {
  type = string
}
variable "function_names" {
  type = map(string)
}
variable "http_api_id" {
  type = string
}
variable "db_cluster_id" {
  type = string
}
variable "table_names" {
  type = map(string)
}
variable "dlq_arns" {
  type = list(string)
}
variable "alarm_email" {
  type = string
}
variable "enable_cost_anomaly" {
  type = bool
}
variable "tags" {
  type = map(string)
}

resource "aws_sns_topic" "alarms" {
  name = "${var.prefix}-alarms"
  tags = var.tags
}
resource "aws_sns_topic_policy" "alarms" {
  arn = aws_sns_topic.alarms.arn
  policy = jsonencode({ Version = "2012-10-17", Statement = [{
    Effect    = "Allow", Principal = { Service = "cloudwatch.amazonaws.com" }, Action = "sns:Publish",
    Resource  = aws_sns_topic.alarms.arn,
    Condition = { StringEquals = { "aws:SourceAccount" = data.aws_caller_identity.current.account_id } }
  }] })
}
resource "aws_sns_topic_subscription" "email" {
  topic_arn = aws_sns_topic.alarms.arn
  protocol  = "email"
  endpoint  = var.alarm_email
}
resource "aws_cloudwatch_dashboard" "main" {
  dashboard_name = "${var.prefix}-operations"
  dashboard_body = jsonencode({ widgets = [
    { type = "metric", x = 0, y = 0, width = 12, height = 6, properties = { title = "Lambda errors", region = var.region, metrics = [for n in values(var.function_names) : ["AWS/Lambda", "Errors", "FunctionName", n]], stat = "Sum", period = 60 } },
    { type = "metric", x = 12, y = 0, width = 12, height = 6, properties = { title = "KitchenLink EMF por Service y TenantId", region = var.region, metrics = [["KitchenLink", "Requests", "Service", "${var.prefix}-kl-orders"], ["KitchenLink", "Requests", "Service", "${var.prefix}-kl-orders", "TenantId", "REPLACE_TENANT_ID"]], stat = "Sum", period = 60 } }
  ] })
}
resource "aws_cloudwatch_metric_alarm" "lambda_errors" {
  for_each            = var.function_names
  alarm_name          = "${var.prefix}-${each.key}-errors"
  namespace           = "AWS/Lambda"
  metric_name         = "Errors"
  dimensions          = { FunctionName = each.value }
  statistic           = "Sum"
  period              = 60
  evaluation_periods  = 1
  threshold           = 0
  comparison_operator = "GreaterThanThreshold"
  alarm_actions       = [aws_sns_topic.alarms.arn]
  tags                = var.tags
}
resource "aws_cloudwatch_metric_alarm" "lambda_throttles" {
  for_each            = var.function_names
  alarm_name          = "${var.prefix}-${each.key}-throttles"
  namespace           = "AWS/Lambda"
  metric_name         = "Throttles"
  dimensions          = { FunctionName = each.value }
  statistic           = "Sum"
  period              = 60
  evaluation_periods  = 1
  threshold           = 0
  comparison_operator = "GreaterThanThreshold"
  alarm_actions       = [aws_sns_topic.alarms.arn]
  tags                = var.tags
}
resource "aws_cloudwatch_metric_alarm" "http_5xx" {
  alarm_name          = "${var.prefix}-http-5xx"
  namespace           = "AWS/ApiGateway"
  metric_name         = "5xx"
  dimensions          = { ApiId = var.http_api_id, Stage = "$default" }
  statistic           = "Sum"
  period              = 60
  evaluation_periods  = 1
  threshold           = 0
  comparison_operator = "GreaterThanThreshold"
  alarm_actions       = [aws_sns_topic.alarms.arn]
  tags                = var.tags
}
resource "aws_cloudwatch_metric_alarm" "aurora_capacity" {
  alarm_name          = "${var.prefix}-aurora-acu-high"
  namespace           = "AWS/RDS"
  metric_name         = "ServerlessDatabaseCapacity"
  dimensions          = { DBClusterIdentifier = var.db_cluster_id }
  statistic           = "Maximum"
  period              = 300
  evaluation_periods  = 2
  threshold           = 12
  comparison_operator = "GreaterThanThreshold"
  alarm_actions       = [aws_sns_topic.alarms.arn]
  tags                = var.tags
}
resource "aws_cloudwatch_metric_alarm" "dynamodb_throttles" {
  for_each            = var.table_names
  alarm_name          = "${var.prefix}-${each.key}-ddb-throttles"
  namespace           = "AWS/DynamoDB"
  metric_name         = "ThrottledRequests"
  dimensions          = { TableName = each.value }
  statistic           = "Sum"
  period              = 60
  evaluation_periods  = 1
  threshold           = 0
  comparison_operator = "GreaterThanThreshold"
  alarm_actions       = [aws_sns_topic.alarms.arn]
  tags                = var.tags
}
resource "aws_cloudwatch_metric_alarm" "dlq" {
  # count (no for_each): los ARN de las colas no se conocen hasta el apply, su cantidad sí.
  count               = length(var.dlq_arns)
  alarm_name          = "${var.prefix}-dlq-${count.index}"
  namespace           = "AWS/SQS"
  metric_name         = "ApproximateNumberOfMessagesVisible"
  dimensions          = { QueueName = element(split(":", var.dlq_arns[count.index]), 5) }
  statistic           = "Maximum"
  period              = 60
  evaluation_periods  = 1
  threshold           = 0
  comparison_operator = "GreaterThanThreshold"
  alarm_actions       = [aws_sns_topic.alarms.arn]
  tags                = var.tags
}
resource "aws_ce_anomaly_monitor" "service" {
  count             = var.enable_cost_anomaly ? 1 : 0
  name              = "${var.prefix}-cost-anomaly"
  monitor_type      = "DIMENSIONAL"
  monitor_dimension = "SERVICE"
  tags              = var.tags
}
output "alarm_topic_arn" {
  value = aws_sns_topic.alarms.arn
}
