# ADR 0004: Identidad y sesion

## Contexto

El PHP usa sesión única y usuarios bcrypt; el rostro no puede crear una sesión por sí solo.

## Decisión

Cognito usa username {slug}#{usuario} y atributos custom:tenant_id, branch_id, role, legacy_user_id. Pre Token Generation emite kl_sv y aumenta session_version en DynamoDB solo tras contraseña válida. User Migration valida bcrypt. Authorizer comprueba JWT, versión y tenant con caché TTL 60 s. CUSTOM_AUTH facial requiere nonce único, matching servidor y PIN. HS256 solo con KL_ENV=local.

## Alternativas descartadas

Confiar solo en expiración del JWT; migración masiva de contraseñas.

## Consecuencias

La revocación puede tardar hasta 60 s por caché. Probar disparadores Cognito y flujo de migración en AWS.

## Estado

Aceptada como diseño; implementación y despliegue sujetos a las verificaciones indicadas.
