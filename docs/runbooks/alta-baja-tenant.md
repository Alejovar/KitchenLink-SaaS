# Alta y baja de tenant

## Alta

1. Verificar slug no reservado, plan, sucursal, región/célula y autorización de plataforma. Preparar `Idempotency-Key` UUID v4.
2. Enviar solicitud autenticada a `POST /v1/tenants` con la clave; registrar `tenant_id` y ejecución de Step Functions.
3. Comprobar pasos CreateTenantRecord, CreateCognitoAdmin, SeedCatalog, RegisterDirectory y MarkActive; ante falla revisar Catch/Compensate y reintentar con la misma clave.
4. Consultar `/config.json` del slug y probar login, RLS entre tenants, límites y alarmas. Confirmar que el directorio apunta a `c1` u otra célula acordada.

## Baja

1. Verificar solicitud, identidad y obligaciones de conservación; suspender acceso y detener nuevas escrituras.
2. Ejecutar flujo Suspend → ExportToS3 → DeleteData → DeleteUsers → MarkDeleted, conservando evidencia de exportación y auditoría.
3. Confirmar eliminación de directorio, Cognito, sesiones, plantillas faciales y reportes según política aprobada. Revisar respaldos y plazos legales antes de purga definitiva. No reutilizar slug hasta cerrar el proceso.
