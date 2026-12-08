// Prueba de humo de punta a punta contra kl-devserver (auth real con JWT + WebSocket).
// Uso: BASE=http://127.0.0.1:3000 node tests/e2e/smoke.mjs
// Requiere Node >= 22 (WebSocket global) y el seed de desarrollo (db/seed/dev_seed.sql).
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";

const BASE = process.env.BASE ?? "http://127.0.0.1:3000";
const WS = process.env.WS ?? BASE.replace(/^http/, "ws") + "/ws"; // AWS: wss://ws-<celda>.<dominio>
const TABLE = 900 + Math.floor(Math.random() * 90);

async function api(path, { token, method = "GET", body, idem } = {}) {
  const headers = { "content-type": "application/json" };
  if (token) headers.authorization = `Bearer ${token}`;
  if (idem) headers["idempotency-key"] = idem;
  const r = await fetch(BASE + path, { method, headers, body: body ? JSON.stringify(body) : undefined });
  const text = await r.text();
  let json; try { json = JSON.parse(text); } catch { json = { raw: text }; }
  return { status: r.status, json };
}

async function login(username) {
  const r = await api("/v1/auth/login", { method: "POST", body: { tenant: "demo", username, password: process.env.KL_E2E_PASSWORD ?? "test1234" } });
  assert.equal(r.status, 200, `login ${username}: ${JSON.stringify(r.json)}`);
  return r.json.id_token;
}

function subscribe(token, stations) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(`${WS}?token=${encodeURIComponent(token)}`);
    const events = [];
    const waiters = [];
    ws.onmessage = (m) => {
      const msg = JSON.parse(m.data);
      if (msg.type === "subscribed") resolve({ ws, events, waitFor });
      if (msg.type === "event") {
        events.push(msg);
        waiters.filter((w) => w.pred(msg)).forEach((w) => w.done(msg));
      }
    };
    ws.onopen = () => ws.send(JSON.stringify({ action: "subscribe", stations }));
    ws.onerror = (e) => reject(e);
    function waitFor(pred, ms = 3000) {
      const hit = events.find(pred);
      if (hit) return Promise.resolve(hit);
      return new Promise((res, rej) => {
        const t = setTimeout(() => rej(new Error("evento no recibido a tiempo")), ms);
        waiters.push({ pred, done: (m) => { clearTimeout(t); res(m); } });
      });
    }
  });
}

const steps = [];
const step = async (name, fn) => { await fn(); steps.push(name); console.log("✓", name); };

const kitchenTok = await login("cocina");
const waiterTok = await login("mesero1");
const kitchen = await subscribe(kitchenTok, ["kitchen"]);
const waiter = await subscribe(waiterTok, ["waiter"]);

await step("el mesero no puede suscribirse a la caja", async () => {
  const ws = new WebSocket(`${WS}?token=${encodeURIComponent(waiterTok)}`);
  const reply = await new Promise((res) => { ws.onopen = () => ws.send(JSON.stringify({ action: "subscribe", stations: ["cashier"] })); ws.onmessage = (m) => res(JSON.parse(m.data)); });
  assert.equal(reply.type, "error");
  ws.close();
});

await step("ping/pong", async () => {
  const reply = await new Promise((res) => { const ws = new WebSocket(`${WS}?token=${encodeURIComponent(kitchenTok)}`); ws.onopen = () => ws.send('{"action":"ping"}'); ws.onmessage = (m) => { res(JSON.parse(m.data)); ws.close(); }; });
  assert.equal(reply.type, "pong");
});

await step(`abrir mesa ${TABLE} y enviar comanda (idempotente)`, async () => {
  const t = await api("/v1/orders/tables", { token: waiterTok, method: "POST", body: { table_number: TABLE, client_count: 2 } });
  assert.ok(t.status === 200 || t.status === 409, JSON.stringify(t.json));
  const key = randomUUID();
  const body = { table_number: TABLE, times: [{ service_time: 1, items: [{ id: 116, quantity: 1, comment: "e2e" }] }] };
  const a = await api("/v1/orders/send", { token: waiterTok, method: "POST", body, idem: key });
  assert.equal(a.status, 200, JSON.stringify(a.json));
  const b = await api("/v1/orders/send", { token: waiterTok, method: "POST", body, idem: key });
  assert.deepEqual(b.json, a.json);
});

let detailId;
await step("cocina recibe order.sent en tiempo real y ve el ítem", async () => {
  await kitchen.waitFor((e) => e.event === "order.sent" && e.data.table_number === TABLE);
  const list = await api("/src/api/kitchen/get_kitchen_orders.php", { token: kitchenTok });
  const items = list.json.production_items.filter((i) => i.table_number === TABLE);
  assert.equal(items.length, 1, "una sola línea pese al reintento");
  detailId = items[0].detail_id;
});

await step("cocina marca LISTO y el mesero recibe el aviso", async () => {
  const r = await api(`/v1/kitchen/items/${detailId}/status`, { token: kitchenTok, method: "POST", body: { new_status: "LISTO" } });
  assert.equal(r.status, 200, JSON.stringify(r.json));
  const ev = await waiter.waitFor((e) => e.event === "item.status_changed" && e.data.detail_id === detailId);
  assert.equal(ev.data.status, "LISTO");
});

await step("sesión única: un nuevo login invalida el token anterior", async () => {
  await login("mesero1");
  // En AWS el autorizador de API Gateway cachea la decisión por token (authorizer_ttl_seconds,
  // 60 s en dev): la revocación es efectiva como máximo tras ese TTL. Localmente es inmediata.
  const deadline = Date.now() + 1000 * Number(process.env.KL_AUTHORIZER_TTL ?? 0) + 5000;
  let r = await api("/v1/orders/tables", { token: waiterTok });
  // El autorizador de HTTP API niega con 403 {"message":"Forbidden"}; localmente es 401 SESSION_REVOKED.
  const revoked = (x) => (x.status === 401 && x.json.code === "SESSION_REVOKED") || (x.status === 403 && x.json.message === "Forbidden");
  while (!revoked(r) && Date.now() < deadline) {
    await new Promise((ok) => setTimeout(ok, 5000));
    r = await api("/v1/orders/tables", { token: waiterTok });
  }
  assert.ok(revoked(r), `${r.status} ${JSON.stringify(r.json)}`);
});

await step("config.json y frontend estático disponibles", async () => {
  const c = await api("/config.json");
  assert.equal(c.json.tenant_slug, "demo");
  const page = await fetch(BASE + "/index.php");
  assert.equal(page.status, 200);
});

kitchen.ws.close();
waiter.ws.close();
console.log(`\n${steps.length} pasos OK`);
