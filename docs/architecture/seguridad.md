# Seguridad: hallazgos del PHP y respuesta del diseño

| Hallazgo | Respuesta en SaaS |
|---|---|
| S1: login facial aceptaba user_id | Matching en servidor, PIN, nonce único y CUSTOM_AUTH. |
| S2: endpoint público exponía descriptores | Plantillas cifradas, aisladas y nunca enviadas al cliente. |
| S3: llave SSH privada en historial | **Rotar y revocar la llave en el repo base y VMs**; borrarla del árbol no basta. |
| S4: migrador HTTP y token en código | Migraciones solo por operador/CI restringido; secretos en Secrets Manager. |
| S5: hashes y tokens reales en SQL | Seeds sintéticos; invalidar credenciales y sesiones antiguas. |
| S6: Vault por HTTP | OIDC GitLab→AWS y Secrets Manager; ningún secreto permanente de CI. |
| S7: error de BD expuesto | Error público genérico y detalle redacted en logs. |
| S8: herramientas expuestas o rotas | Rutas administrativas con autorización; tareas por scheduler. |
| S9: MyISAM y cobros parciales | InnoDB, transacciones, idempotencia y outbox. |

La ruta `$default` al PHP conserva la superficie antigua mientras exista: proteger su origen y verificar cada alias antes de retirarlo. Una sola cuenta AWS comparte cuotas y radio de error; revisar políticas IAM OIDC y etiquetas. La revocación Cognito puede tardar hasta el TTL de caché del authorizer (60 s). Auditoría: exportación diaria a S3 Object Lock (GOVERNANCE por defecto; COMPLIANCE y el plazo legal están pendientes de aprobación).
