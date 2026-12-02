# Incidentes

Registrar entorno, célula, hora UTC, tenant afectado, `request_id`, alarma y último cambio; evitar cuerpos, tokens y biometría en tickets. Confirmar estado con `aws cloudwatch describe-alarms --alarm-name-prefix kl-<env>` usando rol de solo lectura.

| Señal | Acción inmediata | Comprobación |
|---|---|---|
| 5xx HTTP | Comparar API Gateway y errores Lambda; revisar último despliegue, Aurora y Secrets Manager; usar rollback si correlaciona | Smoke de login/comanda/cobro; ningún pago duplicado |
| Throttles | Revisar Lambda `Throttles`, API y DynamoDB; reducir carga o solicitar cuota; no desactivar idempotencia | Ventana por tenant y reintentos con misma clave |
| DLQ / outbox | Inspeccionar `event_id`, edad y fallo; corregir consumidor y redrive controlado; barrer outbox | Deduplicación y REST como fuente de verdad |
| Aurora ACU / conexiones | Revisar ACU, locks, latencia y RDS Proxy si está habilitado; pausar exportes pesados | Escrituras atómicas, sin pérdida de commits |
| WebSocket caído | Confirmar `$connect` y fanout; cliente pasa a polling tras 3 fallos; restaurar y reconsultar REST | Mensajes y conexiones por estación |
| Stripe | Verificar firma, estado del endpoint y `billing_events`; reintentar el mismo evento | ACTIVE/GRACE/SUSPENDED y gracia de 7 días |

Escalar según impacto; preservar evidencia y ejecutar `docs/runbooks/rollback.md` si aplica. No repetir manualmente cobros sin la clave original.
