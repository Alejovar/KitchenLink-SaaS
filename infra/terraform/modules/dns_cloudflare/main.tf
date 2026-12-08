# DNS en Cloudflare (ADR-0019): validación de ACM y CNAMEs hacia CloudFront / API Gateway.
# Siempre "DNS only" (proxied = false): CloudFront ya termina TLS y aplica la CSP; el proxy de
# Cloudflare rompería la validación de ACM y duplicaría la caché.
# El token se lee de la variable de entorno CLOUDFLARE_API_TOKEN (nunca en tfvars).
terraform {
  required_providers {
    cloudflare = { source = "cloudflare/cloudflare" }
  }
}
variable "zone_id" {
  type = string
}
variable "records" {
  type = map(object({ name = string, type = string, value = string }))
}
resource "cloudflare_dns_record" "this" {
  for_each = var.records
  zone_id  = var.zone_id
  name     = trimsuffix(each.value.name, ".")
  type     = each.value.type
  content  = trimsuffix(each.value.value, ".")
  ttl      = 300
  proxied  = false
  comment  = "kitchenlink terraform: ${each.key}"
}
