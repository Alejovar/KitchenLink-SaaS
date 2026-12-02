# Pruebas de carga

Los resultados de k6 en una sola máquina están en [RESULTS-local.md](RESULTS-local.md); son una referencia de volumen para el [modelo de costos](../../docs/architecture/costos.md), no una medición de latencia o costo en AWS.

Ejecutar desde la raíz del repositorio con k6 en Docker. El puerto PHP local escucha solo en `127.0.0.1:8081`; en Linux usar `--network host` y `BASE_URL=http://127.0.0.1:8081`. En Docker Desktop puede usarse `host.docker.internal`. Preparar una base nueva antes de `dinner_peak.js` y cuentas/turnos activos para cada tenant. El script usa usuarios de prueba y mesas 1000+; ajustar `TENANTS`, `TERMINALS`, `PRODUCT_ID` y usuarios al seed del entorno.

```sh
docker run --rm -i --network host -e BASE_URL=http://127.0.0.1:8081 -e LEGACY=1 -e TENANTS=1 -e TERMINALS=10 grafana/k6 run - < tests/load/dinner_peak.js
docker run --rm -i --network host -e BASE_URL=http://127.0.0.1:8081 -e LEGACY=1 grafana/k6 run - < tests/load/polling_vs_ws.js
docker run --rm -i --network host -e BASE_URL=http://127.0.0.1:8081 -e LEGACY=1 -e PATH=/src/api/orders/get_tables.php grafana/k6 run - < tests/load/cold_start.js
```

Para AWS dev, sustituir `BASE_URL` por la URL de API Gateway, quitar `LEGACY=1` y proporcionar `WS_URL=wss://...` e `ID_TOKEN` de una cuenta de prueba al script de WebSocket con `MODE=websocket`. El valor predeterminado `MODE=polling` permite medir el PHP sin WS; `MODE=both` corre ambas variantes simultáneamente contra endpoints compatibles. Pasar variables con `-e` al contenedor; evitar tokens de producción. El escenario WebSocket sigue §7 de `docs/CONVENTIONS.md`: token en query, `subscribe`, ping cada 30 s y consulta REST al recibir evento o reconectar. `comparison_requests`, `comparison_bytes` y `comparison_messages` son contadores; dividir por duración real en minutos para requests/min, bytes/min y mensajes/min por variante. La simulación PHP inicia una sesión por VU; antes de interpretar el resultado, confirmar `http_req_failed` y autenticación.

`dinner_peak.js` modela N tenants por M terminales, rampa de cena, abrir mesa, enviar comanda con `Idempotency-Key`, actualizar cocina y cobrar. Umbrales: p95 < 300 ms y tasa de errores < 1 %. `cold_start.js` mide latencia de ráfagas tras `IDLE_SECONDS` de inactividad, etiquetadas por ráfaga. Si la versión de k6 devuelve rutas o cuerpos distintos, ajustar los paths a los routers integrados antes de medir.

## Costo por tenant (sin precios supuestos)

Guardar el resumen JSON de k6 y los conteos reales de CloudWatch/Cost Explorer para el mismo período. Calcular `costo_total = requests_HTTP × precio_HTTP + invocaciones_Lambda × (precio_invocación + duración_GBs × precio_GBs) + minutos_WS × precio_minuto_WS + mensajes_WS × precio_mensaje_WS + RDS + RDS_Proxy + DynamoDB + EventBridge + SQS + transferencia + costos_fijos`. Usar precios vigentes de la región y la tarifa del contrato. `costo_por_tenant = costo_total_atribuible / tenants_activos`; asignar costos fijos proporcionalmente o por consumo medido, y documentar el criterio. Comparar costo por tenant de polling contra WebSocket usando requests/min y bytes/min medidos, no solo latencia.
