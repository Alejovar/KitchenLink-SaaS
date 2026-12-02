# Crear y mover células

1. Dimensionar `c2`, presupuesto, región y recursos `kl-{env}-c2`; preparar Terraform y revisar `plan` con los mismos gates de despliegue.
2. Crear red, Aurora, Lambdas, API y WebSocket de c2. Probar tenant sintético, `/config.json`, RLS y alarmas antes de recibir tráfico real.
3. Para mover tenant: suspender escrituras de ese tenant, tomar snapshot/exportación con hora UTC, copiar solo filas de su `tenant_id` y objetos S3, verificar conteos y checksums; transferir sesiones/estado que corresponda.
4. Cambiar atómicamente el campo `cell` en el directorio DynamoDB; invalidar `/config.json` y forzar clientes a reconectar/reconsultar. Mantener origen congelado hasta validar comanda, caja, outbox y auditoría.
5. Si falla, volver el directorio a la célula original solo si no hubo escrituras divergentes; de otro modo reconciliar primero. Registrar RTO y movimiento real.

`kl-directory` resuelve slug→célula. La copia y el corte requieren herramientas ensayadas; este documento no implica que exista migrador automático.
