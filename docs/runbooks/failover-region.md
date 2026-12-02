# Failover regional

**No habilitado ni ensayado en AWS.** `secondary_region=us-east-2` es propuesta pendiente de verificar, junto con Aurora Global, DynamoDB global tables, Lambda arm64 y emparejamiento. RTO y RPO son objetivos a acordar, no garantías; registrar valores objetivo antes del ensayo.

1. Verificar réplicas Aurora, DynamoDB y S3, lag, claves KMS, Cognito, DNS, API, WebSocket y eventos en secundaria. Ejecutar prueba con datos sintéticos y observador.
2. Declarar incidente, congelar cambios y escrituras del primario para evitar dos escritores. Capturar último commit y `event_id`.
3. Promover secundaria según procedimiento validado de Aurora Global; cambiar directorio de células y Route 53 con health check; comprobar secreto DB y endpoints de API/WS.
4. Ejecutar smoke de login, lectura, comanda idempotente y cobro de prueba. Reconciliar outbox y comparar datos entre regiones; medir tiempo de recuperación (RTO) y pérdida/atraso (RPO).
5. Para retorno, sincronizar datos, definir nueva ventana de corte y revertir DNS/directorio solo tras comprobar réplica y escritor único.

No ejecutar estos pasos en producción hasta contar con ensayo de `tests/chaos/README.md` y aprobación operativa.
