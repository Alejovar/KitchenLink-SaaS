# Privacidad biométrica

El descriptor facial identifica a una persona y se trata como dato personal sensible. El cliente calcula el descriptor actual, pero el servidor hace matching solo contra plantillas del tenant y sucursal. Nunca devuelve plantillas al navegador. Login facial exige PIN y nonce de un solo uso; el checador requiere sesión de restaurante o kiosco autorizada.

El enrolamiento registra consentimiento, versión de aviso, fecha, usuario y revocación. Plantillas: AES-256-GCM con llave por tenant, envelope KMS y AAD tenant+usuario. Evitar imágenes persistentes y excluir descriptor, PIN y token de logs. Accesos y borrados se auditan. Al desactivar al empleado, `services/auth/src/users.rs` fija `expires_at` a 30 días; la tarea diaria `biometric-purge` de `infra/terraform/envs/*/main.tf` llama `purge_expired_biometrics` en `services/tenants/src/lib.rs`, que borra las plantillas vencidas y registra la purga. Ese plazo requiere validación legal; la revocación debe bloquear usos futuros de inmediato. Documentar exportación, rectificación y cancelación ARCO, así como respaldos y transferencias internacionales.

## Para revisión del abogado

1. ¿La LFPDPPP exige consentimiento expreso por escrito para este flujo exacto? ¿Qué firma electrónica sirve como evidencia?
2. ¿Qué debe decir el aviso de privacidad sobre finalidad de checador y autenticación, alternativas no biométricas y revocación?
3. ¿El restaurante es responsable y KitchenLink encargado? ¿Qué contratos, subencargados y controles requiere AWS?
4. ¿Son admisibles 30 días tras baja y qué plazos aplican a respaldos, auditoría y solicitudes ARCO?
5. ¿Qué cambia si una réplica o soporte transfiere datos a una región secundaria fuera de México?
6. ¿Qué obligaciones de la LFT y relaciones laborales afectan el uso de biometría para asistencia?
