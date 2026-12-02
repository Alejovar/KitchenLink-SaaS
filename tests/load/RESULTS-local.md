# Resultados locales: polling vs WebSocket (2026-12-01)

**Entorno:** una sola máquina (kl-devserver + MySQL 8 y DynamoDB Local en Docker), k6 0.54 en
Docker (`--network host`). **No es AWS**: sirve para comparar el *volumen* de tráfico de cada
modelo, no la latencia ni el costo reales. Las pruebas de carga y caos en AWS siguen pendientes
(requieren el despliegue de dev).

## Escenario

- 20 terminales de cocina durante 60 s.
- Un mesero (generador) abre una mesa y envía una comanda cada 10 s → 6 eventos `order.sent`.
- `polling`: cada terminal consulta `get_kitchen_orders.php` cada 5 s (como el `setInterval` original).
- `websocket`: cada terminal consulta una vez al conectar, se suscribe a `kitchen` y vuelve a
  consultar **solo** cuando llega un evento; ping cada 30 s.

## Resultados

| Modo | Consultas de estación | Mensajes WS | Bytes de consultas | p95 HTTP |
|---|---:|---:|---:|---:|
| polling | 280 | 0 | 777 920 | 20.9 ms |
| websocket | 140 | 204 | 637 648 | 26.0 ms |

Las 5 "fallas" por corrida son del generador (`create_table` responde 409 cuando la mesa ya existe; es esperado).

## Cómo extrapolar

Por terminal y por minuto:

- Polling: `Q_poll = 60 / intervalo_s` (12 con 5 s), **constante**, haya o no cambios. En el PHP,
  el mesero además consultaba notificaciones cada 7 s (≈ 8.6/min).
- WebSocket: `Q_ws = eventos_relevantes_por_min + reconexiones_por_min`, más los mensajes WS
  (eventos + 2 pings/min + acks).

Con 6 eventos/min, WebSocket reduce las consultas a la mitad. Fuera de la hora pico (por ejemplo,
0.5 eventos/min) la reducción es de ~95 %, porque el polling sigue consultando cada 5 s.

Para el costo en AWS ver `docs/architecture/costos.md`: aplicar estas cantidades a los precios por
solicitud de HTTP API, Lambda, mensajes y minutos de conexión de WebSocket API, verificados en las
páginas oficiales con fecha.

## Reproducir

```sh
# con local/docker-compose.yml y kl-devserver corriendo (ver docs/runbooks/desarrollo-local.md)
tok() { curl -s -X POST http://127.0.0.1:3000/v1/auth/login -H 'content-type: application/json' \
  -d "{\"tenant\":\"demo\",\"username\":\"$1\",\"password\":\"test1234\"}" | python3 -c "import sys,json;print(json.load(sys.stdin)['id_token'])"; }
for MODE in polling websocket; do
  docker run --rm --network host -v "$PWD/tests/load":/scripts:ro \
    -e BASE_URL=http://127.0.0.1:3000 -e WS_URL=ws://127.0.0.1:3000/ws \
    -e ID_TOKEN=$(tok cocina) -e ORDERS_TOKEN=$(tok mesero2) -e MODE=$MODE -e TERMINALS=20 -e DURATION=60s \
    grafana/k6:0.54.0 run /scripts/polling_vs_ws.js
done
```
