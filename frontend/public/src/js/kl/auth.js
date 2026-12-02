import { config } from './config.js';
const KEY = 'kl-session';
let session = JSON.parse(sessionStorage.getItem(KEY) || 'null');
export const getSession = () => session;
export const getUser = () => session?.user || null;
export const getToken = () => session?.id_token || null;
export function saveSession(data) {
  session = { id_token: data.id_token, refresh_token: data.refresh_token, expires_at: Date.now() + (data.expires_in || 3600) * 1000, user: data.user, redirect: data.redirect };
  sessionStorage.setItem(KEY, JSON.stringify(session));
  window.KL.user = data.user;
  syncBridgeCookie();
  return session;
}
// Convivencia con el PHP (strangler): las navegaciones a páginas que aún sirve el PHP no llevan
// cabecera Authorization, así que legacy-bridge/kl_bridge.php lee el ID token de esta cookie.
// Solo se activa con `legacy_bridge: true` en config.json; se elimina al retirar el PHP.
function syncBridgeCookie() {
  config().then(c => {
    if (!c.legacy_bridge) return;
    const secure = location.protocol === 'https:' ? '; Secure' : '';
    document.cookie = session
      ? `kl_id_token=${session.id_token}; Path=/; Max-Age=${Math.max(0, Math.floor((session.expires_at - Date.now()) / 1000))}; SameSite=Strict${secure}`
      : `kl_id_token=; Path=/; Max-Age=0; SameSite=Strict${secure}`;
  }).catch(() => {});
}
export function expire(redirect = true) {
  session = null;
  sessionStorage.removeItem(KEY);
  syncBridgeCookie();
  const p = location.pathname;
  // La consola de plataforma tiene su propio acceso en /admin/.
  if (!redirect) return;
  if (p.startsWith('/admin/')) { location.replace('/admin/?error=session_expired'); return; }
  const isPublic = p === '/' || /^\/(index|login)\.(html|php)$/.test(p);
  if (!isPublic) location.replace('/index.html?error=session_expired');
}
export async function login(tenant, username, password) {
  const c = await config();
  const res = await fetch(`${c.local_agent_url || c.api_base}/v1/auth/login`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ tenant, username, password }) });
  const data = await res.json();
  if (!res.ok || !data.success) throw new Error(data.message || 'No se pudo iniciar sesión');
  saveSession(data);
  return data;
}
export async function refresh() {
  if (!session?.refresh_token) return expire();
  const c = await config();
  const res = await fetch(`${c.local_agent_url || c.api_base}/v1/auth/refresh`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ refresh_token: session.refresh_token, id_token: session.id_token }) });
  if (!res.ok) return expire();
  const data = await res.json();
  saveSession({ ...data, refresh_token: data.refresh_token || session.refresh_token, user: data.user || session.user });
  return data;
}
export async function logout() {
  try { const c = await config(); await fetch(`${c.local_agent_url || c.api_base}/v1/auth/logout`, { method: 'POST', headers: { Authorization: `Bearer ${getToken()}` } }); } finally { expire(false); location.replace(location.pathname.startsWith('/admin/') ? '/admin/' : '/index.html'); }
}
