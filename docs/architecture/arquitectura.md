# Arquitectura

Estado al 2026-12-01: probada localmente; ninguna pieza aplicada en AWS.

```mermaid
flowchart LR
 PWA[Frontend PWA / CloudFront] --> DIR[kl-directory /config.json]
 DIR --> DDB[(DynamoDB directorio)]
 PWA --> API[API Gateway HTTP]
 PWA --> WS[API Gateway WebSocket]
 API --> AUTH[kl-authorizer]
 AUTH --> COG[Cognito]
 AUTH --> DDB
 API --> DOM[Lambda por dominio]
 DOM --> DB[(Aurora MySQL)]
 DOM --> OUT[(event_outbox)]
 OUT --> EB[EventBridge]
 EB --> FAN[kl-realtime-fanout]
 FAN --> WS
 EB --> Q[SQS reportes]
 Q --> WORK[kl-reports-worker]
 WORK --> S3[S3 datos]
 API -->|$default durante convivencia| PHP[PHP legado]
 AG[kl-agent SQLite] <--> API
```

## Flujos

1. **Login:** `/v1/auth/login` valida en Cognito o migra bcrypt con User Migration. Pre Token Generation incrementa `session_version` y emite `kl_sv`; authorizer verifica token, versión, plan y célula. La caché de 60 s determina el retraso máximo de revocación.
2. **Comanda y cocina:** `kl-orders` escribe orden, stock, clave de idempotencia y `event_outbox` en la misma transacción. Tras commit publica `order.sent`; sweeper recupera pendientes. Fanout filtra por tenant, sucursal y estación. Cocina recibe aviso, reconsulta REST y cambia el estado; `item.status_changed` avisa al mesero dueño.
3. **Cobro:** `kl-cashier` valida turno, total y pagos; escribe venta, cierre, auditoría, idempotencia y evento de forma atómica. El cliente reconsulta tras `payment.completed`.
4. **Alta de tenant:** `kl-tenants` coordina CreateTenantRecord → CreateCognitoAdmin → SeedCatalog → RegisterDirectory → MarkActive mediante Step Functions con compensación. `/config.json` resuelve slug y célula.

En `/v1`, errores de negocio son 4xx con sobre `{success,message,code}`; alias PHP mantienen HTTP 200 donde el contrato de oro lo exige. El tenant y la sucursal siempre salen del principal.

`tools/routes/` genera `infra/terraform/routes.generated.json` para las rutas migradas y públicas de `infra/terraform/envs/*/main.tf`; `fmt_clippy` verifica su sincronía. `infra/terraform/modules/compute/main.tf` publica versiones Lambda y expone el alias `live` a API Gateway, SQS, EventBridge y Cognito. EventBridge ejecuta `kl-billing` cada hora para la gracia, y `kl-tenants` diariamente para purga biométrica y exportación de auditoría al bucket `${prefix}-audit` con Object Lock.
