# ADR-0020: Landing pública y registro con prueba gratis

- Estado: aceptada (2026-12-08)

## Contexto
Hacía falta una página pública con precios y una forma de contratar. Las opciones eran: (a) formulario
de contacto y alta manual desde la consola, (b) prueba gratis automática y pago después, (c) pago
inmediato con Stripe. Se eligió (b). El pago con Stripe (modo prueba) se conectará después desde la app.

## Decisión
- **Dónde:** la landing vive en el dominio raíz `kitchenlink.site`, en el mismo bucket y distribución
  CloudFront que la app. La función `rewrite.js` sirve `/landing/index.html` cuando el host tiene dos
  etiquetas y la ruta es `/`, y redirige `www.` → raíz con 301. Los subdominios de tenant no cambian.
  El A del servidor anterior (GCP) y el CNAME de `www` se eliminaron; `www` queda cubierto por el
  comodín. Con `dns_manage_apex = true`, el apex es un CNAME aplanado de Cloudflare hacia CloudFront.
- **API pública** en el servicio `tenants`, sin authorizer:
  - `GET /v1/tenants/signup/plans`: catálogo (fuente: `kl_core::Plan`, ADR-0018).
  - `GET /v1/tenants/signup/check`: disponibilidad del subdominio.
  - `GET /v1/tenants/signup/status`: estado del alta.
  - `POST /v1/tenants/signup`: crea el tenant.
- **Alta:** reutiliza el mismo flujo `provision` que la consola (Step Functions), con plan `trial`,
  usuario `gerente` y vencimiento a 14 días (`subscriptions.current_period_end`). El interés de plan
  (`plan_interest`) solo se audita.
- **Antiabuso:**
  - Campo trampa `website`, aceptación de términos obligatoria y validación de correo y contraseña.
  - Límite por IP: 3 por hora. Límite global: 30 por día.
  - El límite usa la tabla `usage` (contador por ventana fija con condición `hits < max`) y falla
    cerrado: si DynamoDB falla, responde 429.
  - La IP se toma de `CloudFront-Viewer-Address`.
- **Sin estilos ni scripts en línea:** la landing cumple la CSP existente (`script-src 'self'`).

## Hallazgos al desplegar (bugs previos corregidos)
- `CreateCognitoAdmin` creaba al gerente en Cognito sin contraseña. Como el usuario ya existía,
  Cognito no invocaba el trigger de migración y el gerente de un tenant nuevo **no podía entrar**.
  Ahora ese paso no toca Cognito; el primer login lo crea la migración (ADR-0004).
- La baja fallaba por dos motivos:
  - Faltaba la variable `KL_TENANT_OFFBOARD_SFN_ARN`.
  - Faltaba el permiso `cognito-idp:ListUsers` para listar los usuarios `slug#…`.

## Consecuencias
- Cualquiera puede crear un tenant. El costo de un tenant ocioso es casi nulo (filas en Aurora y
  ítems en DynamoDB), y el límite global acota el abuso.
- Falta pasar de prueba a pago (Stripe en modo prueba) y suspender automáticamente las pruebas
  vencidas. Por ahora el superadmin lo hace desde la consola.
- Los textos legales son de un proyecto académico y lo dicen explícitamente.
