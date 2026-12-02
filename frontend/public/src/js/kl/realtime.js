import { config } from './config.js';
import { getToken } from './auth.js';
const listeners = new Map(), resync = new Set(), fallback = new Set();
let socket, timer, ping, attempts = 0, polling, station = null;
function status(value) {
  document.querySelectorAll('[data-kl-status]').forEach(el => { el.textContent = value; el.dataset.status = value; });
  window.dispatchEvent(new CustomEvent('kl:status', { detail: value }));
}
function startPolling() { if (!polling && fallback.size) polling = setInterval(() => fallback.forEach(fn => fn()), Math.min(...[...fallback].map(fn => fn.interval || 5000))); }
function stopPolling() { clearInterval(polling); polling = null; }
export function on(event, callback) { if (!listeners.has(event)) listeners.set(event, new Set()); listeners.get(event).add(callback); return () => listeners.get(event).delete(callback); }
export function onResync(callback) { resync.add(callback); return () => resync.delete(callback); }
export function onFallback(callback, interval = 5000) { callback.interval = interval; fallback.add(callback); return () => fallback.delete(callback); }
export async function connect(stations) {
  station = stations;
  if (!getToken()) { status('offline'); return; }
  clearTimeout(timer);
  try {
    const c = await config();
    socket = new WebSocket(`${c.ws_url}?token=${encodeURIComponent(getToken())}`);
    status('reconnecting');
    socket.onopen = () => {
      attempts = 0; status('online'); stopPolling();
      socket.send(JSON.stringify({ action: 'subscribe', stations: station }));
      clearInterval(ping); ping = setInterval(() => socket.readyState === WebSocket.OPEN && socket.send(JSON.stringify({ action: 'ping' })), 30000);
      resync.forEach(fn => Promise.resolve().then(fn).catch(console.error));
    };
    socket.onmessage = message => { try { const data = JSON.parse(message.data); if (data.type === 'event') listeners.get(data.event)?.forEach(fn => fn(data)); } catch (error) { console.error(error); } };
    socket.onclose = () => { clearInterval(ping); status(navigator.onLine ? 'reconnecting' : 'offline'); attempts++; if (attempts >= 3) startPolling(); timer = setTimeout(() => connect(station), Math.min(30000, 1000 * 2 ** Math.min(attempts - 1, 5)) * (0.75 + Math.random() * 0.5)); };
    socket.onerror = () => socket.close();
  } catch (error) { status('offline'); attempts++; if (attempts >= 3) startPolling(); timer = setTimeout(() => connect(station), Math.min(30000, 1000 * 2 ** Math.min(attempts - 1, 5))); }
}
window.addEventListener('online', () => station && connect(station));
window.addEventListener('offline', () => status('offline'));
