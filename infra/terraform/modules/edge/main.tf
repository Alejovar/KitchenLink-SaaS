terraform {
  required_providers {
    aws = { source = "hashicorp/aws", configuration_aliases = [aws.us_east_1] }
  }
}
variable "prefix" {
  type = string
}
variable "cell" {
  type = string
}
variable "region" {
  type = string
}
variable "account_id" {
  type = string
}
variable "lambda_arns" {
  type = map(string)
}
variable "domain" {
  type = string
}
variable "hosted_zone_id" {
  type = string
}
variable "legacy_php_origin" {
  type = string
}
variable "migrated_legacy_routes" {
  type = map(string)
}
# Rutas públicas generadas desde los routers de Rust (tools/routes): login, refresh, face-login,
# webhook de Stripe, config.json, health.
variable "extra_public_routes" {
  type    = map(string)
  default = {}
}
variable "authorizer_ttl_seconds" {
  type = number
}
variable "http_rate_limit" {
  type = number
}
variable "http_burst_limit" {
  type = number
}
variable "route_throttles" {
  type = map(object({ rate = number, burst = number }))
}
variable "enable_waf" {
  type = bool
}
variable "waf_rate_limit" {
  type = number
}
variable "force_destroy" {
  type = bool
}
variable "tags" {
  type = map(string)
}

locals {
  domains = {
    auth       = "kl-auth"
    tenants    = "kl-tenants", orders = "kl-orders", kitchen = "kl-kitchen"
    cashier    = "kl-cashier"
    inventory  = "kl-inventory", reservations = "kl-reservations"
    attendance = "kl-attendance"
    billing    = "kl-billing", reports = "kl-reports-api"
  }
  public_routes = merge({
    "POST /v1/auth/login"             = "kl-auth"
    "POST /v1/auth/refresh"           = "kl-auth"
    "POST /v1/billing/stripe/webhook" = "kl-billing"
    "GET /config.json"                = "kl-directory"
    "GET /v1/directory/resolve"       = "kl-directory"
  }, var.extra_public_routes)
  protected_routes = merge(
    { for domain, lambda in local.domains : "ANY /v1/${domain}/{proxy+}" => lambda },
    var.migrated_legacy_routes
  )
  http_routes = merge(local.protected_routes, local.public_routes)
  ws_routes   = toset(["$connect", "$disconnect", "subscribe", "ping", "$default"])
}

resource "aws_apigatewayv2_api" "http" {
  name          = "${var.prefix}-${var.cell}-http"
  protocol_type = "HTTP"
  tags          = merge(var.tags, { "kl:component" = "http-api" })
}
resource "aws_apigatewayv2_authorizer" "http" {
  api_id                            = aws_apigatewayv2_api.http.id
  name                              = "${var.prefix}-http-authorizer"
  authorizer_type                   = "REQUEST"
  authorizer_uri                    = "arn:aws:apigateway:${var.region}:lambda:path/2015-03-31/functions/${var.lambda_arns["kl-authorizer"]}/invocations"
  authorizer_payload_format_version = "2.0"
  enable_simple_responses           = true
  identity_sources                  = ["$request.header.Authorization"]
  authorizer_result_ttl_in_seconds  = var.authorizer_ttl_seconds
}
resource "aws_apigatewayv2_integration" "http" {
  for_each               = toset(values(local.http_routes))
  api_id                 = aws_apigatewayv2_api.http.id
  integration_type       = "AWS_PROXY"
  integration_uri        = var.lambda_arns[each.key]
  payload_format_version = "2.0"
}
resource "aws_apigatewayv2_route" "http" {
  for_each           = local.http_routes
  api_id             = aws_apigatewayv2_api.http.id
  route_key          = each.key
  target             = "integrations/${aws_apigatewayv2_integration.http[each.value].id}"
  authorization_type = contains(keys(local.public_routes), each.key) ? "NONE" : "CUSTOM"
  authorizer_id      = contains(keys(local.public_routes), each.key) ? null : aws_apigatewayv2_authorizer.http.id
}
resource "aws_apigatewayv2_integration" "legacy" {
  count              = var.legacy_php_origin == "" ? 0 : 1
  api_id             = aws_apigatewayv2_api.http.id
  integration_type   = "HTTP_PROXY"
  integration_uri    = var.legacy_php_origin
  integration_method = "ANY"
}
resource "aws_apigatewayv2_route" "legacy" {
  count     = var.legacy_php_origin == "" ? 0 : 1
  api_id    = aws_apigatewayv2_api.http.id
  route_key = "$default"
  target    = "integrations/${aws_apigatewayv2_integration.legacy[0].id}"
}
resource "aws_apigatewayv2_stage" "http" {
  api_id      = aws_apigatewayv2_api.http.id
  name        = "$default"
  auto_deploy = true
  default_route_settings {
    throttling_rate_limit  = var.http_rate_limit
    throttling_burst_limit = var.http_burst_limit
  }
  dynamic "route_settings" {
    for_each = var.route_throttles
    content {
      route_key              = route_settings.key
      throttling_rate_limit  = route_settings.value.rate
      throttling_burst_limit = route_settings.value.burst
    }
  }
  tags = var.tags
}
resource "aws_lambda_permission" "http" {
  for_each      = toset(values(local.http_routes))
  statement_id  = "HttpApi${replace(each.key, "-", "")}"
  action        = "lambda:InvokeFunction"
  function_name = var.lambda_arns[each.key]
  principal     = "apigateway.amazonaws.com"
  source_arn    = "${aws_apigatewayv2_api.http.execution_arn}/*/*"
}
resource "aws_lambda_permission" "http_authorizer" {
  statement_id  = "HttpApiAuthorizer"
  action        = "lambda:InvokeFunction"
  function_name = var.lambda_arns["kl-authorizer"]
  principal     = "apigateway.amazonaws.com"
  source_arn    = "${aws_apigatewayv2_api.http.execution_arn}/authorizers/${aws_apigatewayv2_authorizer.http.id}"
}

resource "aws_apigatewayv2_api" "ws" {
  name                       = "${var.prefix}-${var.cell}-ws"
  protocol_type              = "WEBSOCKET"
  route_selection_expression = "$request.body.action"
  tags                       = merge(var.tags, { "kl:component" = "websocket" })
}
resource "aws_apigatewayv2_authorizer" "ws" {
  api_id           = aws_apigatewayv2_api.ws.id
  name             = "${var.prefix}-ws-authorizer"
  authorizer_type  = "REQUEST"
  authorizer_uri   = "arn:aws:apigateway:${var.region}:lambda:path/2015-03-31/functions/${var.lambda_arns["kl-authorizer"]}/invocations"
  identity_sources = ["route.request.querystring.token"]
}
resource "aws_apigatewayv2_integration" "ws" {
  api_id             = aws_apigatewayv2_api.ws.id
  integration_type   = "AWS_PROXY"
  integration_uri    = "arn:aws:apigateway:${var.region}:lambda:path/2015-03-31/functions/${var.lambda_arns["kl-realtime-ws"]}/invocations"
  integration_method = "POST"
}
resource "aws_apigatewayv2_route" "ws" {
  for_each           = local.ws_routes
  api_id             = aws_apigatewayv2_api.ws.id
  route_key          = each.key
  target             = "integrations/${aws_apigatewayv2_integration.ws.id}"
  authorization_type = each.key == "$connect" ? "CUSTOM" : "NONE"
  authorizer_id      = each.key == "$connect" ? aws_apigatewayv2_authorizer.ws.id : null
}
resource "aws_apigatewayv2_stage" "ws" {
  api_id      = aws_apigatewayv2_api.ws.id
  name        = "live"
  auto_deploy = true
  tags        = var.tags
}
resource "aws_lambda_permission" "ws" {
  statement_id  = "WebSocketRoutes"
  action        = "lambda:InvokeFunction"
  function_name = var.lambda_arns["kl-realtime-ws"]
  principal     = "apigateway.amazonaws.com"
  source_arn    = "${aws_apigatewayv2_api.ws.execution_arn}/*/*"
}
resource "aws_lambda_permission" "ws_authorizer" {
  statement_id  = "WebSocketAuthorizer"
  action        = "lambda:InvokeFunction"
  function_name = var.lambda_arns["kl-authorizer"]
  principal     = "apigateway.amazonaws.com"
  source_arn    = "${aws_apigatewayv2_api.ws.execution_arn}/authorizers/${aws_apigatewayv2_authorizer.ws.id}"
}

resource "aws_s3_bucket" "frontend" {
  bucket        = "${var.prefix}-frontend"
  force_destroy = var.force_destroy
  tags          = merge(var.tags, { "kl:component" = "frontend" })
}
resource "aws_s3_bucket_public_access_block" "frontend" {
  bucket                  = aws_s3_bucket.frontend.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}
resource "aws_s3_bucket_server_side_encryption_configuration" "frontend" {
  bucket = aws_s3_bucket.frontend.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}
resource "aws_cloudfront_origin_access_control" "frontend" {
  name                              = "${var.prefix}-frontend"
  origin_access_control_origin_type = "s3"
  signing_behavior                  = "always"
  signing_protocol                  = "sigv4"
}

# VERIFY IN REGION BEFORE APPLY: CloudFront certificate and WAF are global/us-east-1.
resource "aws_wafv2_web_acl" "frontend" {
  count    = var.enable_waf ? 1 : 0
  provider = aws.us_east_1
  name     = "${var.prefix}-frontend"
  scope    = "CLOUDFRONT"
  default_action {
    allow {}
  }
  visibility_config {
    cloudwatch_metrics_enabled = true
    metric_name                = "${var.prefix}-frontend"
    sampled_requests_enabled   = true
  }
  rule {
    name     = "common"
    priority = 1
    override_action {
      none {}
    }
    statement {
      managed_rule_group_statement {
        name        = "AWSManagedRulesCommonRuleSet"
        vendor_name = "AWS"
      }
    }
    visibility_config {
      cloudwatch_metrics_enabled = true
      metric_name                = "common"
      sampled_requests_enabled   = true
    }
  }
  rule {
    name     = "known-bad-inputs"
    priority = 2
    override_action {
      none {}
    }
    statement {
      managed_rule_group_statement {
        name        = "AWSManagedRulesKnownBadInputsRuleSet"
        vendor_name = "AWS"
      }
    }
    visibility_config {
      cloudwatch_metrics_enabled = true
      metric_name                = "bad-inputs"
      sampled_requests_enabled   = true
    }
  }
  rule {
    name     = "rate"
    priority = 3
    action {
      block {}
    }
    statement {
      rate_based_statement {
        limit              = var.waf_rate_limit
        aggregate_key_type = "IP"
      }
    }
    visibility_config {
      cloudwatch_metrics_enabled = true
      metric_name                = "rate"
      sampled_requests_enabled   = true
    }
  }
  tags = var.tags
}

resource "aws_acm_certificate" "frontend" {
  count             = var.domain == "" ? 0 : 1
  provider          = aws.us_east_1
  domain_name       = "*.${var.domain}"
  validation_method = "DNS"
  tags              = var.tags
}
resource "aws_acm_certificate" "api" {
  count             = var.domain == "" ? 0 : 1
  domain_name       = "api-${var.cell}.${var.domain}"
  validation_method = "DNS"
  tags              = var.tags
}
resource "aws_acm_certificate" "ws" {
  count             = var.domain == "" ? 0 : 1
  domain_name       = "ws-${var.cell}.${var.domain}"
  validation_method = "DNS"
  tags              = var.tags
}
resource "aws_route53_record" "validation_frontend" {
  count   = var.domain == "" ? 0 : 1
  zone_id = var.hosted_zone_id
  name    = tolist(aws_acm_certificate.frontend[0].domain_validation_options)[0].resource_record_name
  type    = tolist(aws_acm_certificate.frontend[0].domain_validation_options)[0].resource_record_type
  ttl     = 60
  records = [tolist(aws_acm_certificate.frontend[0].domain_validation_options)[0].resource_record_value]
}
resource "aws_route53_record" "validation_api" {
  count   = var.domain == "" ? 0 : 1
  zone_id = var.hosted_zone_id
  name    = tolist(aws_acm_certificate.api[0].domain_validation_options)[0].resource_record_name
  type    = tolist(aws_acm_certificate.api[0].domain_validation_options)[0].resource_record_type
  ttl     = 60
  records = [tolist(aws_acm_certificate.api[0].domain_validation_options)[0].resource_record_value]
}
resource "aws_route53_record" "validation_ws" {
  count   = var.domain == "" ? 0 : 1
  zone_id = var.hosted_zone_id
  name    = tolist(aws_acm_certificate.ws[0].domain_validation_options)[0].resource_record_name
  type    = tolist(aws_acm_certificate.ws[0].domain_validation_options)[0].resource_record_type
  ttl     = 60
  records = [tolist(aws_acm_certificate.ws[0].domain_validation_options)[0].resource_record_value]
}
resource "aws_acm_certificate_validation" "frontend" {
  count                   = var.domain == "" ? 0 : 1
  provider                = aws.us_east_1
  certificate_arn         = aws_acm_certificate.frontend[0].arn
  validation_record_fqdns = [aws_route53_record.validation_frontend[0].fqdn]
}
resource "aws_acm_certificate_validation" "api" {
  count                   = var.domain == "" ? 0 : 1
  certificate_arn         = aws_acm_certificate.api[0].arn
  validation_record_fqdns = [aws_route53_record.validation_api[0].fqdn]
}
resource "aws_acm_certificate_validation" "ws" {
  count                   = var.domain == "" ? 0 : 1
  certificate_arn         = aws_acm_certificate.ws[0].arn
  validation_record_fqdns = [aws_route53_record.validation_ws[0].fqdn]
}

resource "aws_cloudfront_distribution" "frontend" {
  enabled             = true
  is_ipv6_enabled     = true
  default_root_object = "index.html"
  aliases             = var.domain == "" ? [] : ["*.${var.domain}"]
  web_acl_id          = var.enable_waf ? aws_wafv2_web_acl.frontend[0].arn : null
  origin {
    domain_name              = aws_s3_bucket.frontend.bucket_regional_domain_name
    origin_id                = "frontend"
    origin_access_control_id = aws_cloudfront_origin_access_control.frontend.id
  }
  origin {
    domain_name = replace(aws_apigatewayv2_api.http.api_endpoint, "https://", "")
    origin_id   = "directory-api"
    custom_origin_config {
      http_port              = 80
      https_port             = 443
      origin_protocol_policy = "https-only"
      origin_ssl_protocols   = ["TLSv1.2"]
    }
  }
  ordered_cache_behavior {
    path_pattern           = "config.json"
    target_origin_id       = "directory-api"
    viewer_protocol_policy = "redirect-to-https"
    allowed_methods        = ["GET", "HEAD"]
    cached_methods         = ["GET", "HEAD"]
    forwarded_values {
      query_string = false
      cookies {
        forward = "none"
      }
    }
    min_ttl     = 0
    default_ttl = 0
    max_ttl     = 0
  }
  default_cache_behavior {
    target_origin_id       = "frontend"
    viewer_protocol_policy = "redirect-to-https"
    allowed_methods        = ["GET", "HEAD", "OPTIONS"]
    cached_methods         = ["GET", "HEAD"]
    forwarded_values {
      query_string = false
      cookies {
        forward = "none"
      }
    }
    min_ttl     = 0
    default_ttl = 3600
    max_ttl     = 86400
  }
  custom_error_response {
    error_code         = 403
    response_code      = 200
    response_page_path = "/index.html"
  }
  custom_error_response {
    error_code         = 404
    response_code      = 200
    response_page_path = "/index.html"
  }
  restrictions {
    geo_restriction {
      restriction_type = "none"
    }
  }
  viewer_certificate {
    cloudfront_default_certificate = var.domain == "" ? true : null
    acm_certificate_arn            = var.domain == "" ? null : aws_acm_certificate_validation.frontend[0].certificate_arn
    ssl_support_method             = var.domain == "" ? null : "sni-only"
    minimum_protocol_version       = var.domain == "" ? "TLSv1" : "TLSv1.2_2021"
  }
  tags = merge(var.tags, { "kl:component" = "frontend" })
}
resource "aws_s3_bucket_policy" "frontend" {
  bucket = aws_s3_bucket.frontend.id
  policy = jsonencode({ Version = "2012-10-17", Statement = [{ Effect = "Allow", Principal = { Service = "cloudfront.amazonaws.com" }, Action = "s3:GetObject", Resource = "${aws_s3_bucket.frontend.arn}/*", Condition = { StringEquals = { "AWS:SourceArn" = aws_cloudfront_distribution.frontend.arn } } }] })
}
resource "aws_apigatewayv2_domain_name" "api" {
  count       = var.domain == "" ? 0 : 1
  domain_name = "api-${var.cell}.${var.domain}"
  domain_name_configuration {
    certificate_arn = aws_acm_certificate_validation.api[0].certificate_arn
    endpoint_type   = "REGIONAL"
    security_policy = "TLS_1_2"
  }
  tags = var.tags
}
resource "aws_apigatewayv2_domain_name" "ws" {
  count       = var.domain == "" ? 0 : 1
  domain_name = "ws-${var.cell}.${var.domain}"
  domain_name_configuration {
    certificate_arn = aws_acm_certificate_validation.ws[0].certificate_arn
    endpoint_type   = "REGIONAL"
    security_policy = "TLS_1_2"
  }
  tags = var.tags
}
resource "aws_apigatewayv2_api_mapping" "api" {
  count       = var.domain == "" ? 0 : 1
  api_id      = aws_apigatewayv2_api.http.id
  stage       = aws_apigatewayv2_stage.http.id
  domain_name = aws_apigatewayv2_domain_name.api[0].id
}
resource "aws_apigatewayv2_api_mapping" "ws" {
  count       = var.domain == "" ? 0 : 1
  api_id      = aws_apigatewayv2_api.ws.id
  stage       = aws_apigatewayv2_stage.ws.id
  domain_name = aws_apigatewayv2_domain_name.ws[0].id
}
resource "aws_route53_record" "frontend" {
  count   = var.domain == "" ? 0 : 1
  zone_id = var.hosted_zone_id
  name    = "*.${var.domain}"
  type    = "A"
  alias {
    name                   = aws_cloudfront_distribution.frontend.domain_name
    zone_id                = aws_cloudfront_distribution.frontend.hosted_zone_id
    evaluate_target_health = false
  }
}
resource "aws_route53_record" "api" {
  count   = var.domain == "" ? 0 : 1
  zone_id = var.hosted_zone_id
  name    = "api-${var.cell}.${var.domain}"
  type    = "A"
  alias {
    name                   = aws_apigatewayv2_domain_name.api[0].domain_name_configuration[0].target_domain_name
    zone_id                = aws_apigatewayv2_domain_name.api[0].domain_name_configuration[0].hosted_zone_id
    evaluate_target_health = false
  }
}
resource "aws_route53_record" "ws" {
  count   = var.domain == "" ? 0 : 1
  zone_id = var.hosted_zone_id
  name    = "ws-${var.cell}.${var.domain}"
  type    = "A"
  alias {
    name                   = aws_apigatewayv2_domain_name.ws[0].domain_name_configuration[0].target_domain_name
    zone_id                = aws_apigatewayv2_domain_name.ws[0].domain_name_configuration[0].hosted_zone_id
    evaluate_target_health = false
  }
}
output "http_url" {
  value = aws_apigatewayv2_api.http.api_endpoint
}
output "ws_url" {
  value = "${aws_apigatewayv2_api.ws.api_endpoint}/${aws_apigatewayv2_stage.ws.name}"
}
output "ws_manage_arn" {
  value = "${aws_apigatewayv2_api.ws.execution_arn}/${aws_apigatewayv2_stage.ws.name}/POST/@connections/*"
}
output "frontend_domain" {
  value = aws_cloudfront_distribution.frontend.domain_name
}
output "http_api_id" {
  value = aws_apigatewayv2_api.http.id
}
