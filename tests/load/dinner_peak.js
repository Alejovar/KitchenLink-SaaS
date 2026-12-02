import http from 'k6/http';
import { check, sleep } from 'k6';
import { Counter } from 'k6/metrics';

const base = (__ENV.BASE_URL || 'http://host.docker.internal:8081').replace(/\/$/, '');
const legacy = (__ENV.LEGACY || '0') === '1';
const tenants = Number(__ENV.TENANTS || 1);
const terminals = Number(__ENV.TERMINALS || 10);
const sent = new Counter('orders_sent');
const paid = new Counter('accounts_paid');
export const options = {
  scenarios: { dinner: { executor: 'ramping-vus', startVUs: 0,
    stages: [{ duration: '2m', target: tenants * terminals },
      { duration: '10m', target: tenants * terminals }, { duration: '2m', target: 0 }] } },
  thresholds: { http_req_duration: ['p(95)<300'], http_req_failed: ['rate<0.01'] },
};

function path(modern, old) { return legacy ? old : modern; }
function uuid() {
  return 'xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx'.replace(/[xy]/g, c => {
    const n = Math.floor(Math.random() * 16);
    return (c === 'x' ? n : (n & 3) | 8).toString(16);
  });
}
function login(tenant, user) {
  if (legacy) {
    const r = http.post(`${base}/src/php/login_handler.php`,
      { user, password: __ENV.PASSWORD || 'test1234' });
    check(r, { 'login válido': x => x.json('success') === true });
    return {};
  }
  const r = http.post(`${base}/v1/auth/login`, JSON.stringify({ tenant, username: user,
    password: __ENV.PASSWORD || 'test1234' }), { headers: { 'Content-Type': 'application/json' } });
  check(r, { 'token recibido': x => Boolean(x.json('id_token')) });
  return { Authorization: `Bearer ${r.json('id_token')}` };
}
function post(modern, old, data, headers, idem = false) {
  const h = { ...headers, 'Content-Type': 'application/json' };
  if (idem && !legacy) h['Idempotency-Key'] = uuid();
  return http.post(base + path(modern, old), JSON.stringify(data), { headers: h });
}
function get(modern, old, headers) { return http.get(base + path(modern, old), { headers }); }

export default function () {
  const terminal = (__VU - 1) % terminals;
  const tenantIndex = Math.floor((__VU - 1) / terminals) % tenants;
  const tenant = tenantIndex === 0 ? 'demo' : `tenant${tenantIndex + 1}`;
  const table = 1000 + terminal + (__ITER % 20) * terminals;
  const waiter = login(tenant, __ENV.WAITER || 'mesero1');
  const opened = post('/v1/orders/tables', '/src/api/orders/create_table.php',
    { table_number: table, client_count: 2 }, waiter);
  if (!check(opened, { 'mesa abierta': x => x.json('success') === true })) return;
  post(`/v1/orders/tables/${table}/lock`, '/src/api/orders/lock_table.php', { table_number: table }, waiter);
  const order = post('/v1/orders/send', '/src/api/orders/tpv/send_order.php',
    { table_number: table, times: [{ service_time: 1, items: [{ id: Number(__ENV.PRODUCT_ID || 116), quantity: 1 }] }] },
    waiter, true);
  if (!check(order, { 'comanda enviada': x => x.json('success') === true })) return;
  sent.add(1);
  const active = get(`/v1/orders/tables/${table}/active-order`,
    `/src/api/orders/get_active_order_id.php?table_number=${table}`, waiter);
  const orderId = active.json('order_id');
  if (!orderId) return;
  const kitchen = login(tenant, __ENV.KITCHEN || 'cocina');
  const items = get('/v1/kitchen/orders', '/src/api/kitchen/get_kitchen_orders.php', kitchen);
  const detail = (items.json('production_items') || []).find(x => Number(x.order_id) === Number(orderId));
  if (detail) {
    post('/v1/kitchen/items/status', '/src/api/kitchen/update_item_status.php',
      { detail_id: detail.detail_id, new_status: 'EN_PREPARACION' }, kitchen);
    post('/v1/kitchen/items/status', '/src/api/kitchen/update_item_status.php',
      { detail_id: detail.detail_id, new_status: 'LISTO' }, kitchen);
  }
  const cashier = login(tenant, __ENV.CASHIER || 'caja');
  const accounts = get('/v1/cashier/open-accounts', '/src/api/cashier/get_open_accounts.php', cashier);
  const account = (accounts.json('data') || []).find(x => Number(x.order_id) === Number(orderId));
  if (!account) return;
  const amount = Math.round(Number(account.total_amount) * 1.16 * 100) / 100;
  const payment = post('/v1/cashier/payments', '/src/api/cashier/process_payment.php',
    { order_id: orderId, payments: [{ method: 'EFECTIVO', amount }] }, cashier, true);
  if (check(payment, { 'cuenta cobrada': x => x.json('success') === true })) paid.add(1);
  sleep(Math.random() * 2);
}
