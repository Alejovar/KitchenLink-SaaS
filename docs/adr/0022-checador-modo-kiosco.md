# ADR-0022: Checador sin sesión (registro manual y modo kiosco)

- Estado: aceptada (2026-12-08)

## Contexto
El checador vive en la pantalla de login (`checador_widget.js`). En el PHP original era anónimo.
En el SaaS, las rutas de asistencia exigen sesión, y el widget pedía el rol `manager` o `kiosk`,
pero el rol `kiosk` nunca existió. Por eso, en la pantalla de inicio siempre salía "Se requiere
una sesión de kiosco o gerente". El usuario eligió "modo kiosco + manual".

## Decisión
- **Manual público:** `POST /v1/attendance/kiosk/record` recibe `{tenant, username, password, type, comment}`.
  - El restaurante sale del subdominio y se resuelve en el directorio. Se rechazan los tenants
    que no están operativos y el de plataforma.
  - La contraseña se verifica con bcrypt contra `users`, filtrado por tenant. La cuenta debe
    estar `ACTIVO`.
  - Límites (tabla `usage`; si el contador falla, se niega):
    - 30 intentos por IP cada 10 minutos.
    - 10 intentos por usuario cada 10 minutos.
  - Usuario inexistente y contraseña incorrecta dan el mismo error.
- **Facial solo en dispositivos activados:**
  - Un gerente (permiso `FaceEnroll`, con plan que incluya reconocimiento facial) llama a
    `POST /v1/attendance/kiosk/activate`.
  - Recibe una sola vez un token aleatorio de 256 bits, que se guarda en el `localStorage` de esa
    tablet.
  - En la tabla `sessions` solo se guarda `KIOSK#sha256(token)`, con tenant, sucursal, quién lo
    activó, la versión y la caducidad (90 días).
  - `POST /v1/attendance/kiosk/face` (encabezado `X-Kiosk-Token`):
    - Resuelve el token y vuelve a revisar el estado y el plan del tenant en el directorio.
    - Identifica el rostro solo dentro de ese tenant y sucursal, y registra.
    - Límite: 30 por minuto por dispositivo.
  - El token **no** sirve para ninguna otra API: no es un JWT ni una sesión.
  - Revocación:
    - `deactivate`: el propio dispositivo.
    - `revoke-all`: el gerente sube `KIOSKVER#tenant` y todos los tokens anteriores dejan de valer.
  - Sin token no hay identificación facial anónima. Así se evita que cualquiera en internet use
    el API para averiguar de quién es un rostro (datos biométricos).
- **Frontend:**
  - Sin sesión ni token, el widget muestra solo usuario y contraseña, y no muestra el historial.
  - Con token, ofrece reconocimiento facial.
  - `manager_checador` agrega la tarjeta "Este dispositivo como checador" (activar, desactivar,
    revocar todos).

## Alternativas descartadas
- **Rol `kiosk` con usuario y contraseña en Cognito:** es una cuenta más por restaurante, que
  además se podría usar para entrar al panel.
- **Reconocimiento facial público sin token:** expone la identificación biométrica a internet.

## Consecuencias
- La Lambda `kl-attendance` necesita permisos sobre `sessions` (Get, Put, Update y Delete),
  `directory` (Get) y `usage` (Update).
- Para una tablet robada: "Revocar todos" en el panel del gerente.
- Las sesiones de gerente siguen usando `/v1/attendance/face/match` como antes.
