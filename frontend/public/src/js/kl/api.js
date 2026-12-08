import { config } from './config.js';
import { getToken, expire } from './auth.js';
import { allowed, enqueue, replay, notifyCount } from './outbox.js';
const nativeFetch = window.__klNativeFetch || window.fetch.bind(window);
const IDEMPOTENT = /\/(send_order|process_payment|open_shift|close_shift)\.php$|\/v1\/orders\/send$|\/v1\/cashier\//;
const PAYMENT = /process_payment|\/v1\/cashier\/(payments|pay|process_payment)/;
let installed = false;
export function installApi() {
  if (installed) return;
  installed = true;
  window.fetch = async (input, init = {}) => {
    const original = input instanceof Request ? input.url : String(input);
    const url = new URL(original, location.href); // relativas se resuelven contra la página, como el navegador
    if (url.origin !== location.origin || !/^\/(src\/api\/|v1\/|src\/php\/ajax_check_notifications\.php)/.test(url.pathname)) return nativeFetch(input, init);
    const c = await config();
    const base = (c.local_agent_url || c.api_base || location.origin).replace(/\/$/, '');
    const target = new URL(url.pathname + url.search, base);
    const request = new Request(input, init);
    const headers = new Headers(request.headers);
    const token = getToken();
    if (token) headers.set('Authorization', `Bearer ${token}`);
    const method = request.method.toUpperCase();
    if (method === 'POST' && IDEMPOTENT.test(url.pathname) && !headers.has('Idempotency-Key')) headers.set('Idempotency-Key', crypto.randomUUID());
    const body = method === 'GET' || method === 'HEAD' ? undefined : await request.clone().arrayBuffer();
    // keepalive: el unlock al cerrar la pestaña (libera mesa y apartados) debe llegar aunque la página se descargue.
    const send = () => nativeFetch(target, { method, headers, body, mode: 'cors', credentials: 'omit', keepalive: !!init.keepalive });
    try {
      if (!navigator.onLine && !c.local_agent_url) throw new TypeError('Sin conexión');
      const response = await send();
      // Login y checador sin sesión: un 401 es "contraseña/rostro incorrecto", no sesión vencida.
      if (!/\/v1\/(auth\/(login|face-login)|attendance\/kiosk\/)/.test(url.pathname)) {
        if (response.status === 401) expire();
        // En AWS el autorizador de HTTP API solo puede negar con 403 {"message":"Forbidden"}
        // (sesión revocada o token inválido). Los 403 de los servicios traen `code` propio.
        else if (response.status === 403 && token) {
          const denied = await response.clone().json().then(j => j && j.message === 'Forbidden' && !j.code, () => false);
          if (denied) expire();
        }
      }
      return response;
    } catch (error) {
      if (!c.local_agent_url && (!navigator.onLine || error instanceof TypeError) && allowed(url.pathname, method)) {
        const queuedHeaders = new Headers(headers); queuedHeaders.delete('Authorization');
        await enqueue({ url: target.href, method, headers: [...queuedHeaders], body: Array.from(new Uint8Array(body || new ArrayBuffer(0))) });
        return new Response(JSON.stringify({ success: true, queued: true, message: 'Pendiente de sincronización' }), { status: 202, headers: { 'Content-Type': 'application/json' } });
      }
      if (PAYMENT.test(url.pathname) && !c.local_agent_url) throw new Error('Se requiere conexión');
      throw error;
    }
  };
  const sendQueued = item => { const headers = new Headers(item.headers); if (getToken()) headers.set('Authorization', `Bearer ${getToken()}`); return nativeFetch(item.url, { method: item.method, headers, body: new Uint8Array(item.body) }); };
  window.addEventListener('online', () => replay(sendQueued).catch(console.error));
  notifyCount().catch(console.error);
  if (navigator.onLine) replay(sendQueued).catch(console.error);
}
