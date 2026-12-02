import http from 'k6/http';
import ws from 'k6/ws';
import { Counter } from 'k6/metrics';
import { sleep } from 'k6';

const base = (__ENV.BASE_URL || 'http://host.docker.internal:8081').replace(/\/$/, '');
const station = __ENV.STATION || 'kitchen';
const mode = __ENV.MODE || 'polling';
const oldPath = station === 'bar' ? '/src/api/bar/get_bar_orders.php' :
  station === 'cashier' ? '/src/api/cashier/get_open_accounts.php' : '/src/api/kitchen/get_kitchen_orders.php';
const newPath = station === 'bar' ? '/v1/kitchen/orders?area=BARRA' :
  station === 'cashier' ? '/v1/cashier/accounts' : '/v1/kitchen/orders';
const requests = new Counter('comparison_requests');
const bytes = new Counter('comparison_bytes');
const messages = new Counter('comparison_messages');
const scenarios = {
  // Generador de eventos: un mesero envía una comanda cada 10 s (ORDERS_TOKEN = id_token de mesero).
  orders: { executor: 'constant-vus', vus: 1, duration: __ENV.DURATION || '5m', exec: 'orders' },
  polling: { executor: 'constant-vus', vus: Number(__ENV.TERMINALS || 10), duration: __ENV.DURATION || '5m', exec: 'polling' },
  websocket: { executor: 'constant-vus', vus: Number(__ENV.TERMINALS || 10), duration: __ENV.DURATION || '5m', exec: 'websocket' },
};
if (mode === 'polling') delete scenarios.websocket;
if (mode === 'websocket') delete scenarios.polling;
if (!__ENV.ORDERS_TOKEN) delete scenarios.orders;
export const options = { scenarios };
export function orders() {
  const h = { Authorization: `Bearer ${__ENV.ORDERS_TOKEN}`, 'Content-Type': 'application/json' };
  const table = Number(__ENV.ORDERS_TABLE || 500);
  http.post(`${base}/v1/orders/tables`, JSON.stringify({ table_number: table, client_count: 2 }), { headers: h, tags: { variant: 'generator' } });
  http.post(`${base}/v1/orders/send`, JSON.stringify({ table_number: table, times: [{ service_time: 1, items: [{ id: 116 }] }] }),
    { headers: Object.assign({ 'Idempotency-Key': `k6-${__VU}-${__ITER}-${Date.now()}` }, h), tags: { variant: 'generator' } });
  sleep(10);
}
function fetch(path, headers, variant) {
  const r = http.get(base + path, { headers, tags: { variant } });
  requests.add(1, { variant });
  bytes.add((r.body || '').length, { variant });
}
export function polling() {
  // Contra el PHP: sesión por cookie. Contra Rust: ID_TOKEN en Authorization (mismos alias legados).
  let headers = {};
  if (__ENV.ID_TOKEN) {
    headers = { Authorization: `Bearer ${__ENV.ID_TOKEN}` };
  } else {
    const user = station === 'bar' ? 'barra' : station === 'cashier' ? 'caja' : 'cocina';
    const auth = http.post(`${base}/src/php/login_handler.php`, { user, password: __ENV.PASSWORD || 'test1234' });
    if (auth.json('success') !== true) throw new Error(`Login PHP falló: ${auth.status}`);
  }
  // Ventana de 35 s: siete consultas de estación y cinco de notificaciones.
  for (let sec = 0; sec < 35; sec++) {
    if (sec % 5 === 0) fetch(oldPath, headers, 'polling');
    if (sec % 7 === 0 && !__ENV.ID_TOKEN) fetch('/src/php/ajax_check_notifications.php', {}, 'polling');
    sleep(1);
  }
}
export function websocket() {
  const token = __ENV.ID_TOKEN || '';
  if (!token) throw new Error('ID_TOKEN requerido para WebSocket');
  const url = (__ENV.WS_URL || '').replace(/\/$/, '') + '?token=' + encodeURIComponent(token);
  if (!__ENV.WS_URL) throw new Error('WS_URL requerido');
  const headers = { Authorization: `Bearer ${token}` };
  fetch(newPath, headers, 'websocket');
  ws.connect(url, {}, function (socket) {
    const send = payload => {
      const raw = JSON.stringify(payload);
      socket.send(raw);
      bytes.add(raw.length, { variant: 'websocket' });
      messages.add(1, { variant: 'websocket' });
    };
    socket.on('open', () => send({ action: 'subscribe', stations: [station] }));
    socket.on('message', raw => {
      bytes.add(raw.length, { variant: 'websocket' });
      messages.add(1, { variant: 'websocket' });
      const msg = JSON.parse(raw);
      if (msg.type === 'event') fetch(newPath, headers, 'websocket');
    });
    socket.setInterval(() => send({ action: 'ping' }), 30000);
    socket.setTimeout(() => socket.close(), 60000);
  });
  // Cada iteración reconecta y reconsulta REST; simula recuperación de estado.
}
