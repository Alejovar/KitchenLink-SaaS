variable "prefix" {
  type = string
}
variable "monthly_limit_usd" {
  type = number
}
variable "notification_email" {
  type = string
}
variable "tags" {
  type = map(string)
}

resource "aws_budgets_budget" "monthly" {
  name         = "${var.prefix}-monthly"
  budget_type  = "COST"
  limit_amount = tostring(var.monthly_limit_usd)
  limit_unit   = "USD"
  time_unit    = "MONTHLY"

  # Con créditos promocionales el costo neto es $0: sin esto la alarma nunca sonaría
  # aunque los créditos se estén consumiendo.
  cost_types {
    include_credit = false
    include_refund = false
  }

  dynamic "notification" {
    for_each = {
      actual_50    = ["ACTUAL", 50]
      actual_80    = ["ACTUAL", 80]
      actual_100   = ["ACTUAL", 100]
      forecast_100 = ["FORECASTED", 100]
    }
    content {
      comparison_operator        = "GREATER_THAN"
      threshold                  = notification.value[1]
      threshold_type             = "PERCENTAGE"
      notification_type          = notification.value[0]
      subscriber_email_addresses = [var.notification_email]
    }
  }
  tags = var.tags
}

output "name" {
  value = aws_budgets_budget.monthly.name
}
