# ADR-0026: Rutas limpias, sin `.php`

- Estado: aceptada (2026-12-08)

## Contexto
- La migración desde el sistema PHP conservó sus direcciones: `/login.php`, `/src/php/orders.php`
  y unas 75 rutas de API `/src/api/*.php`.
- En el sistema nuevo ya no hay PHP. CloudFront traducía `.php` a `.html` y el backend tenía alias
  `.php` de las rutas `/v1`.
- El usuario pidió que no quede nada en PHP.
- Los alias se comportan distinto a `/v1`:
  - devuelven los errores con HTTP 200;
  - no exigen `Idempotency-Key` al enviar comandas ni al cobrar.

## Decisión
1. **Pantallas:**
   - Viven en `frontend/public/app/<pantalla>.html` y se sirven como `/app/<pantalla>`, sin
     extensión.
   - El login queda en `/login` y el bloqueo en `/`.
   - La CloudFront Function (y el devserver local) mapea la ruta limpia a su `.html`.
2. **Direcciones viejas:** `/login.php`, `/index.php`, `/src/php/<pantalla>.php|.html` y
   `/app/<pantalla>.html` responden **301** a la ruta limpia, conservando la query. Así no se rompen
   favoritos, PWA instaladas ni sesiones guardadas con `redirect` viejo.
3. **API:**
   - El frontend llama solo a `/v1/*`.
   - Se eliminan los alias `.php` del backend, `legacy_errors_200` y los atajos `via_legacy_alias`
     (ahora `Idempotency-Key` es obligatoria siempre).
   - Cada pantalla lee el mensaje de error del cuerpo JSON también en respuestas 4xx.
4. **Sistema PHP retirado:** ya no existe ningún sistema PHP en operación, así que se eliminan
   `legacy-bridge/` (el puente del patrón strangler, ADR-0014), la cookie que `kl/auth.js` le
   sincronizaba y la bandera `legacy_bridge` de `config.json`.

## Consecuencias
- **Rutas del backend:** cambian las páginas de inicio por rol (`Role::home_path`), el `redirect`
  del logout y las URLs de regreso de Stripe.
- **Service worker:** se invalida su caché (`kl-shell-v4`).
- **API GW:** hay menos rutas (se regenera `routes.generated.json`).
- **Clientes viejos** que llamen a `/src/api/*.php` dejarán de funcionar. Solo existía este frontend,
  que se despliega junto con el backend.
