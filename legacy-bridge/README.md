# legacy-bridge: sesión JWT → PHP durante el strangler

Mientras conviven el PHP y las Lambdas, un usuario que inicia sesión con Cognito (o con el login
local) debe poder abrir las páginas que todavía sirve el PHP sin volver a autenticarse.
`kl_bridge.php` se carga con `auto_prepend_file` y, si la petición trae un ID token válido, llena
`$_SESSION` igual que `login_handler.php`. **No se modifica ningún archivo del PHP original.**

## Qué valida

| Regla | Detalle |
|---|---|
| Firma | Cognito: RS256 con el JWKS del emisor (caché de 1 h, recarga si aparece un `kid` desconocido). Local: HS256, solo con `KL_ENV=local`. |
| Claims | `iss`, `aud` (client id), `token_use = id`, `exp`. |
| Tenant | Solo `KL_PILOT_TENANT_ID`: el PHP es mono-tenant. |
| Rol | `custom:role` → `rol_id` legado (1–6). El superadmin (99) no entra al PHP. |
| Sesión única | `users.session_token = kl:{kl_sv}:{sha256(sub#kl_sv)}`. Un token con `kl_sv` menor que el guardado se ignora, porque hubo un login más reciente. `check_session.php` compara ese valor como siempre. |

Si no hay token, o el token es inválido, el puente no hace nada y el PHP sigue con su login propio.

## Cómo llega el token

- Llamadas `fetch` de la PWA: cabecera `Authorization: Bearer …`, que pone el interceptor `api.js`.
- Navegaciones a páginas PHP: cookie `kl_id_token`. `auth.js` la escribe solo si `config.json`
  trae `legacy_bridge: true`, lo que ocurre cuando la variable `KL_LEGACY_BRIDGE_TENANT` de
  kl-directory coincide con el tenant. La cookie es `SameSite=Strict`, `Secure` en HTTPS y dura
  lo mismo que el token.
  **Compromiso aceptado:** JavaScript puede leer la cookie, igual que `sessionStorage`. Se elimina
  al retirar el PHP.

## Configuración del contenedor PHP

| Variable | Valor |
|---|---|
| `KL_BRIDGE_MODE` | `cognito` (por defecto) o `local` |
| `KL_PILOT_TENANT_ID` | UUID del tenant piloto |
| `KL_COGNITO_ISSUER` | `https://cognito-idp.{region}.amazonaws.com/{user_pool_id}` |
| `KL_COGNITO_CLIENT_ID` | client id de la app web |
| `KL_LOCAL_JWT_SECRET` | solo para el modo local; nunca en la nube |

Activarlo con `zz-kl-bridge.ini` (`auto_prepend_file = /opt/kl-bridge/kl_bridge.php`). El contenedor
necesita salida HTTPS hacia `cognito-idp.{region}.amazonaws.com` para descargar el JWKS.

## Pruebas (2026-12-01, PHP 8.1 legado en Docker)

```sh
export KL_LOCAL_JWT_SECRET=$(openssl rand -hex 32)
docker compose -p kl-bridge-test -f local/legacy-php/docker-compose.yml -f legacy-bridge/docker-compose.bridge.yml up -d --build
python3 legacy-bridge/tests/bridge_test.py            # 10/10: roles, tenant, exp, firma, emisor, sesión única
docker run --rm -v "$PWD/legacy-bridge":/b php:8.1-cli php /b/tests/rsa_pem_test.php   # JWK→PEM RSA 2048/3072/4096
KL_LOCAL_JWT_SECRET=x docker compose -p kl-bridge-test -f local/legacy-php/docker-compose.yml -f legacy-bridge/docker-compose.bridge.yml down -v
```

**Pendiente:** probar el modo `cognito` contra un User Pool real en dev.
