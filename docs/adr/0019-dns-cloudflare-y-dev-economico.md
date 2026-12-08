# ADR-0019: DNS en Cloudflare y entorno dev económico

- Estado: aceptada (2026-12-08)

## Contexto
El dominio `kitchenlink.site` ya está en Cloudflare. El despliegue es para la presentación del
proyecto universitario (16/12/2026) y se paga con créditos promocionales de AWS (~$51 USD
restantes). Solo se despliega `dev`, que se destruye después de presentar.

## Decisión
- **DNS:** se queda en Cloudflare (sin zona de Route 53). Nuevo módulo `dns_cloudflare` crea la
  validación de ACM y los CNAME (`*.dominio`, el dominio raíz, `api-c1`, `ws-c1`) en modo
  *DNS only*. `edge` expone `dns_records`, y Route 53 queda opcional (`hosted_zone_id`).
  El dominio raíz ya apunta a otro servidor, así que solo se gestiona con `dns_manage_apex = true`;
  el SaaS vive en subdominios (`demo.kitchenlink.site`, `/admin/` en cualquiera).
  El token va en `CLOUDFLARE_API_TOKEN` (permiso Zone → DNS → Edit, solo esta zona).
- **Costo de dev:**
  - Aurora con `min_acu = 0` se pausa sola tras 15 minutos sin uso.
  - Los endpoints de interfaz van en una sola zona.
- **Presupuesto:** la alarma excluye créditos y reembolsos (`include_credit = false`). Así
  avisa del consumo real aunque la factura neta sea $0. El límite es $50.

## Consecuencias
- La primera solicitud después de una pausa de Aurora tarda ~15 s; es aceptable en dev, pero no
  para staging ni prod.
- Una sola zona para los endpoints: si esa zona falla, las Lambdas no llegan a Secrets Manager
  ni KMS. Aceptable en dev.
- Estimado: ~$32–41 USD/mes con precios de `mx-central-1` consultados el 2026-12-08 en la API
  de precios de AWS.

## Hallazgos del primer despliegue (2026-12-08)
- El secreto que administra RDS solo trae `username`/`password`: `kl-db` toma host, puerto y base
  de `KL_DB_HOST`, `KL_DB_PORT` y `KL_DB_NAME`. Faltaba también `KL_DOMAIN` en las Lambdas.
- El esquema se carga con la RDS Data API (`infra/scripts/seed_aws.py`). La semilla usa
  contraseñas aleatorias, no la pública del repo.
- Endpoints de interfaz necesarios sin NAT: secretsmanager, kms, events, sqs, cognito-idp y states.
- `custom_error_response` de CloudFront aplicaba también al API y convertía los 403/404 en
  `index.html` con 200: se eliminó.
- El autorizador de HTTP API niega con `403 {"message":"Forbidden"}` (no 401): el frontend lo
  trata como sesión expirada. La revocación tarda hasta el TTL de caché (~60–75 s medidos).
- Una cuenta nueva tiene 10 ejecuciones concurrentes de Lambda: no se reserva concurrencia en dev.
  Se solicitó el aumento a 1000.
- API Gateway WebSocket requiere un rol de CloudWatch a nivel de cuenta (`aws_api_gateway_account`).
- La validación de ACM y los registros de destino van en salidas separadas para evitar un ciclo.
