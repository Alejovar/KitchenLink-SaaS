variable "prefix" {
  type = string
}
variable "gitlab_project_path" {
  type = string
}
variable "branch_by_env" {
  type = map(string)
}
variable "oidc_thumbprint" {
  type = string
}
variable "state_bucket_arn" {
  type = string
}
variable "account_id" {
  type = string
}
variable "tags" {
  type = map(string)
}

resource "aws_iam_openid_connect_provider" "gitlab" {
  url             = "https://gitlab.com"
  client_id_list  = ["sts.amazonaws.com"]
  thumbprint_list = [var.oidc_thumbprint]
  tags            = var.tags
}
resource "aws_iam_role" "deploy" {
  for_each = var.branch_by_env
  name     = "${var.prefix}-${each.key}-gitlab-deploy"
  assume_role_policy = jsonencode({
    Version = "2012-10-17"
    Statement = [{
      Effect    = "Allow", Action = "sts:AssumeRoleWithWebIdentity"
      Principal = { Federated = aws_iam_openid_connect_provider.gitlab.arn }
      Condition = { StringEquals = {
        "gitlab.com:aud" = "sts.amazonaws.com"
        "gitlab.com:sub" = "project_path:${var.gitlab_project_path}:ref_type:branch:ref:${each.value}"
      } }
    }]
  })
  tags = merge(var.tags, { "kl:env" = each.key, "kl:component" = "ci" })
}
resource "aws_iam_role_policy" "deploy" {
  for_each = var.branch_by_env
  role     = aws_iam_role.deploy[each.key].id
  name     = "${var.prefix}-${each.key}-deploy"
  policy = jsonencode({ Version = "2012-10-17", Statement = [
    { Effect = "Allow", Action = "s3:ListBucket", Resource = var.state_bucket_arn, Condition = { StringLike = { "s3:prefix" = ["${each.key}/*"] } } },
    { Effect = "Allow", Action = "s3:GetBucketLocation", Resource = var.state_bucket_arn },
    { Effect = "Allow", Action = ["s3:GetObject", "s3:PutObject", "s3:DeleteObject"], Resource = "${var.state_bucket_arn}/${each.key}/*" },
    { Effect = "Allow", Action = "iam:PassRole", Resource = "arn:aws:iam::${var.account_id}:role/${var.prefix}-${each.key}-*", Condition = { StringEquals = { "iam:PassedToService" = ["lambda.amazonaws.com", "states.amazonaws.com", "rds.amazonaws.com"] } } },
    { Effect = "Allow", Action = ["lambda:*", "dynamodb:*", "sqs:*", "events:*", "states:*", "rds:*", "secretsmanager:*", "logs:*", "cloudwatch:*", "cognito-idp:*", "sns:*", "s3:*", "iam:GetRole", "iam:CreateRole", "iam:DeleteRole", "iam:PutRolePolicy", "iam:DeleteRolePolicy"], Resource = [
      "arn:aws:lambda:*:${var.account_id}:function:${var.prefix}-${each.key}-*",
      "arn:aws:dynamodb:*:${var.account_id}:table/${var.prefix}-${each.key}-*",
      "arn:aws:sqs:*:${var.account_id}:${var.prefix}-${each.key}-*",
      "arn:aws:events:*:${var.account_id}:event-bus/${var.prefix}-${each.key}-*",
      "arn:aws:events:*:${var.account_id}:rule/${var.prefix}-${each.key}-*",
      "arn:aws:states:*:${var.account_id}:stateMachine:${var.prefix}-${each.key}-*",
      "arn:aws:rds:*:${var.account_id}:cluster:${var.prefix}-${each.key}-*",
      "arn:aws:rds:*:${var.account_id}:db:${var.prefix}-${each.key}-*",
      "arn:aws:rds:*:${var.account_id}:db-proxy:*",
      "arn:aws:secretsmanager:*:${var.account_id}:secret:${var.prefix}-${each.key}-*",
      "arn:aws:logs:*:${var.account_id}:log-group:/aws/lambda/${var.prefix}-${each.key}-*",
      "arn:aws:cloudwatch:*:${var.account_id}:alarm:${var.prefix}-${each.key}-*",
      "arn:aws:cognito-idp:*:${var.account_id}:userpool/*",
      "arn:aws:sns:*:${var.account_id}:${var.prefix}-${each.key}-*",
      "arn:aws:s3:::${var.prefix}-${each.key}-*",
      "arn:aws:s3:::${var.prefix}-${each.key}-*/*",
      "arn:aws:iam::${var.account_id}:role/${var.prefix}-${each.key}-*"
    ], Condition = { StringEqualsIfExists = { "aws:ResourceTag/kl:env" = each.key } } },
    { Effect = "Allow", Action = ["ec2:*", "kms:*", "apigateway:*", "acm:*", "wafv2:*", "cloudfront:*", "budgets:*", "ce:*", "route53:*"], Resource = "*", Condition = { StringEquals = { "aws:ResourceTag/kl:env" = each.key } } },
    { Effect = "Allow", Action = ["ec2:Describe*", "kms:List*", "kms:Describe*", "apigateway:GET", "acm:List*", "acm:Describe*", "wafv2:List*", "cloudfront:List*", "cloudfront:Get*", "route53:List*", "route53:Get*", "budgets:Describe*", "ce:Get*"], Resource = "*" }
  ] })
}
output "role_arns" {
  value = { for k, v in aws_iam_role.deploy : k => v.arn }
}
