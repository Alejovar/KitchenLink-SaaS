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
  description = "Zona de Route 53. Vacío = el DNS vive fuera de AWS (p. ej. Cloudflare): usar el output dns_records."
  type        = string
  default     = ""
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
# Logs de acceso con formato EXPLÍCITO: sin query string ni encabezados (el WebSocket lleva el
# token en ?token=, y Authorization nunca debe llegar a los logs). Solo ids, ruta y métricas.
resource "aws_cloudwatch_log_group" "api_access" {
  for_each          = toset(["http", "ws"])
  name              = "/kl/${var.prefix}-${var.cell}/apigw-${each.key}"
  retention_in_days = 30
  tags              = var.tags
}

resource "aws_apigatewayv2_stage" "http" {
  api_id      = aws_apigatewayv2_api.http.id
  name        = "$default"
  auto_deploy = true
  access_log_settings {
    destination_arn = aws_cloudwatch_log_group.api_access["http"].arn
    format = jsonencode({
      requestId = "$context.requestId", routeKey = "$context.routeKey", status = "$context.status",
      latencyMs = "$context.responseLatency", integrationMs = "$context.integrationLatency",
      tenantId  = "$context.authorizer.tenant_id", userId = "$context.authorizer.user_id",
      authError = "$context.authorizer.error", time = "$context.requestTimeEpoch"
    })
  }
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
  function_name = trimsuffix(var.lambda_arns[each.key], ":live")
  qualifier     = "live"
  principal     = "apigateway.amazonaws.com"
  source_arn    = "${aws_apigatewayv2_api.http.execution_arn}/*/*"
}
resource "aws_lambda_permission" "http_authorizer" {
  statement_id  = "HttpApiAuthorizer"
  action        = "lambda:InvokeFunction"
  function_name = trimsuffix(var.lambda_arns["kl-authorizer"], ":live")
  qualifier     = "live"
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
  access_log_settings {
    destination_arn = aws_cloudwatch_log_group.api_access["ws"].arn
    format = jsonencode({
      requestId    = "$context.requestId", routeKey = "$context.routeKey", status = "$context.status",
      connectionId = "$context.connectionId", eventType = "$context.eventType",
      tenantId     = "$context.authorizer.tenant_id", time = "$context.requestTimeEpoch"
    })
  }
  tags = var.tags
}
resource "aws_lambda_permission" "ws" {
  statement_id  = "WebSocketRoutes"
  action        = "lambda:InvokeFunction"
  function_name = trimsuffix(var.lambda_arns["kl-realtime-ws"], ":live")
  qualifier     = "live"
  principal     = "apigateway.amazonaws.com"
  source_arn    = "${aws_apigatewayv2_api.ws.execution_arn}/*/*"
}
resource "aws_lambda_permission" "ws_authorizer" {
  statement_id  = "WebSocketAuthorizer"
  action        = "lambda:InvokeFunction"
  function_name = trimsuffix(var.lambda_arns["kl-authorizer"], ":live")
  qualifier     = "live"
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

locals {
  use_route53 = var.domain != "" && var.hosted_zone_id != ""
}

resource "aws_acm_certificate" "frontend" {
  count                     = var.domain == "" ? 0 : 1
  provider                  = aws.us_east_1
  domain_name               = "*.${var.domain}"
  subject_alternative_names = [var.domain]
  validation_method         = "DNS"
  tags                      = var.tags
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
  count   = local.use_route53 ? 1 : 0
  zone_id = var.hosted_zone_id
  name    = tolist(aws_acm_certificate.frontend[0].domain_validation_options)[0].resource_record_name
  type    = tolist(aws_acm_certificate.frontend[0].domain_validation_options)[0].resource_record_type
  ttl     = 60
  records = [tolist(aws_acm_certificate.frontend[0].domain_validation_options)[0].resource_record_value]
}
resource "aws_route53_record" "validation_api" {
  count   = local.use_route53 ? 1 : 0
  zone_id = var.hosted_zone_id
  name    = tolist(aws_acm_certificate.api[0].domain_validation_options)[0].resource_record_name
  type    = tolist(aws_acm_certificate.api[0].domain_validation_options)[0].resource_record_type
  ttl     = 60
  records = [tolist(aws_acm_certificate.api[0].domain_validation_options)[0].resource_record_value]
}
resource "aws_route53_record" "validation_ws" {
  count   = local.use_route53 ? 1 : 0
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
  validation_record_fqdns = local.use_route53 ? aws_route53_record.validation_frontend[*].fqdn : null
}
resource "aws_acm_certificate_validation" "api" {
  count                   = var.domain == "" ? 0 : 1
  certificate_arn         = aws_acm_certificate.api[0].arn
  validation_record_fqdns = local.use_route53 ? aws_route53_record.validation_api[*].fqdn : null
}
resource "aws_acm_certificate_validation" "ws" {
  count                   = var.domain == "" ? 0 : 1
  certificate_arn         = aws_acm_certificate.ws[0].arn
  validation_record_fqdns = local.use_route53 ? aws_route53_record.validation_ws[*].fqdn : null
}

# Políticas administradas de AWS (por nombre, no por id copiado a mano).
data "aws_cloudfront_cache_policy" "disabled" {
  name = "Managed-CachingDisabled"
}
data "aws_cloudfront_origin_request_policy" "all_viewer_except_host" {
  name = "Managed-AllViewerExceptHostHeader"
}

# El directorio resuelve el tenant por subdominio. CloudFront no reenvía el Host del visitante
# al API, así que esta función lo copia a x-forwarded-host (sobrescribiendo cualquier valor que
# mande el cliente, para que no se pueda suplantar).
resource "aws_cloudfront_function" "forwarded_host" {
  name    = "${var.prefix}-${var.cell}-fwd-host"
  runtime = "cloudfront-js-2.0"
  publish = true
  code    = <<-JS
    function handler(event) {
      var r = event.request;
      r.headers['x-forwarded-host'] = { value: r.headers.host ? r.headers.host.value : '' };
      return r;
    }
  JS
}

# Encabezados de seguridad del frontend. CSP sin 'unsafe-inline' en scripts: los scripts y
# manejadores en línea se movieron a archivos (ver frontend/). Los estilos en línea se toleran.
resource "aws_cloudfront_response_headers_policy" "security" {
  name = "${var.prefix}-${var.cell}-security-headers"
  security_headers_config {
    content_security_policy {
      override = true
      content_security_policy = join("; ", [
        "default-src 'self'",
        "script-src 'self' https://cdnjs.cloudflare.com https://cdn.jsdelivr.net",
        "style-src 'self' 'unsafe-inline' https://fonts.googleapis.com https://cdnjs.cloudflare.com",
        "font-src 'self' https://fonts.gstatic.com https://cdnjs.cloudflare.com data:",
        "img-src 'self' data: blob:",
        "media-src 'self' blob: mediastream:",
        "connect-src 'self' ${var.domain == "" ? "wss:" : "wss://*.${var.domain}"} https://cdn.jsdelivr.net",
        "worker-src 'self' blob:",
        "object-src 'none'",
        "base-uri 'self'",
        "form-action 'self'",
        "frame-ancestors 'none'",
      ])
    }
    strict_transport_security {
      override                   = true
      access_control_max_age_sec = 31536000
      include_subdomains         = true
      preload                    = false
    }
    frame_options {
      override     = true
      frame_option = "DENY"
    }
    content_type_options {
      override = true
    }
    referrer_policy {
      override        = true
      referrer_policy = "strict-origin-when-cross-origin"
    }
  }
  custom_headers_config {
    items {
      header   = "Permissions-Policy"
      override = true
      value    = "camera=(self), microphone=(), geolocation=()"
    }
  }
}

# Reescritura de rutas del origen estático (páginas .php → .html, índices de directorio).
resource "aws_cloudfront_function" "rewrite" {
  name    = "${var.prefix}-${var.cell}-rewrite"
  runtime = "cloudfront-js-2.0"
  publish = true
  code    = file("${path.module}/../../../../frontend/cloudfront/rewrite.js")
}

resource "aws_cloudfront_distribution" "frontend" {
  enabled             = true
  is_ipv6_enabled     = true
  default_root_object = "index.html"
  aliases             = var.domain == "" ? [] : ["*.${var.domain}", var.domain]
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
  # Mismo origen para el API: /config.json, /v1/*, /src/api/* y el sondeo de notificaciones van
  # al HTTP API sin caché y con Authorization. Así no hace falta CORS (la PWA usa api_base "").
  dynamic "ordered_cache_behavior" {
    for_each = ["config.json", "v1/*", "src/api/*", "src/php/ajax_check_notifications.php"]
    content {
      path_pattern             = ordered_cache_behavior.value
      target_origin_id         = "directory-api"
      viewer_protocol_policy   = "redirect-to-https"
      allowed_methods          = ["GET", "HEAD", "OPTIONS", "PUT", "POST", "PATCH", "DELETE"]
      cached_methods           = ["GET", "HEAD"]
      cache_policy_id          = data.aws_cloudfront_cache_policy.disabled.id
      origin_request_policy_id = data.aws_cloudfront_origin_request_policy.all_viewer_except_host.id
      compress                 = true
      function_association {
        event_type   = "viewer-request"
        function_arn = aws_cloudfront_function.forwarded_host.arn
      }
    }
  }
  default_cache_behavior {
    target_origin_id           = "frontend"
    viewer_protocol_policy     = "redirect-to-https"
    response_headers_policy_id = aws_cloudfront_response_headers_policy.security.id
    allowed_methods            = ["GET", "HEAD", "OPTIONS"]
    cached_methods             = ["GET", "HEAD"]
    forwarded_values {
      query_string = false
      cookies {
        forward = "none"
      }
    }
    min_ttl     = 0
    default_ttl = 3600
    max_ttl     = 86400
    function_association {
      event_type   = "viewer-request"
      function_arn = aws_cloudfront_function.rewrite.arn
    }
  }
  # Sin custom_error_response: aplica a TODA la distribución (también /v1/* y /src/api/*) y
  # convertía los 403/404 del API en index.html con 200, ocultando errores de autorización.
  # El frontend no necesita respaldo SPA (router con hash + función rewrite para .php/.html).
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
  count   = local.use_route53 ? 1 : 0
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
  count   = local.use_route53 ? 1 : 0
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
  count   = local.use_route53 ? 1 : 0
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
output "frontend_bucket" {
  value = aws_s3_bucket.frontend.bucket
}
output "frontend_distribution_id" {
  value = aws_cloudfront_distribution.frontend.id
}
output "frontend_domain" {
  value = aws_cloudfront_distribution.frontend.domain_name
}
output "http_api_id" {
  value = aws_apigatewayv2_api.http.id
}

# Registros para un DNS externo (Cloudflare) cuando no hay zona de Route 53. Son DOS salidas a
# propósito: la validación depende solo de los certificados; los destinos dependen de CloudFront y
# API Gateway, que a su vez esperan la validación (una sola salida crearía un ciclo de espera).
# Claves estáticas (conocidas en el plan); los valores pueden ser desconocidos hasta el apply.
output "dns_validation_records" {
  value = var.domain == "" ? {} : {
    validation_frontend = { name = tolist(aws_acm_certificate.frontend[0].domain_validation_options)[0].resource_record_name, type = "CNAME", value = tolist(aws_acm_certificate.frontend[0].domain_validation_options)[0].resource_record_value }
    validation_api      = { name = tolist(aws_acm_certificate.api[0].domain_validation_options)[0].resource_record_name, type = "CNAME", value = tolist(aws_acm_certificate.api[0].domain_validation_options)[0].resource_record_value }
    validation_ws       = { name = tolist(aws_acm_certificate.ws[0].domain_validation_options)[0].resource_record_name, type = "CNAME", value = tolist(aws_acm_certificate.ws[0].domain_validation_options)[0].resource_record_value }
  }
}
output "dns_records" {
  value = var.domain == "" ? {} : {
    frontend_wildcard = { name = "*.${var.domain}", type = "CNAME", value = aws_cloudfront_distribution.frontend.domain_name }
    frontend_apex     = { name = var.domain, type = "CNAME", value = aws_cloudfront_distribution.frontend.domain_name }
    api               = { name = "api-${var.cell}.${var.domain}", type = "CNAME", value = aws_apigatewayv2_domain_name.api[0].domain_name_configuration[0].target_domain_name }
    ws                = { name = "ws-${var.cell}.${var.domain}", type = "CNAME", value = aws_apigatewayv2_domain_name.ws[0].domain_name_configuration[0].target_domain_name }
  }
}
