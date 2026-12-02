// Utilidades de interfaz del panel de plataforma. Regla: NUNCA innerHTML con datos; todo el
// contenido variable entra como nodos de texto (h() / textContent).

export function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'dataset') Object.assign(el.dataset, v);
    else if (k === 'style') Object.assign(el.style, v);
    else if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2), v);
    else if (k === 'text') el.textContent = v;
    else if (v === true) el.setAttribute(k, '');
    else el.setAttribute(k, String(v));
  }
  append(el, children);
  return el;
}

function append(el, children) {
  for (const c of children.flat(Infinity)) {
    if (c === undefined || c === null || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
}

export function clear(el, ...children) {
  el.replaceChildren();
  append(el, children);
  return el;
}

// Iconos de trazo (24×24). Solo geometría propia, sin dependencias.
const ICONS = {
  grid: ['M3 3h7v7H3z', 'M14 3h7v7h-7z', 'M14 14h7v7h-7z', 'M3 14h7v7H3z'],
  building: ['M4 21V5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v16', 'M16 9h2a2 2 0 0 1 2 2v10', 'M2 21h20', 'M8 7h4', 'M8 11h4', 'M8 15h4'],
  activity: ['M22 12h-4l-3 9L9 3l-3 9H2'],
  logout: ['M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4', 'M16 17l5-5-5-5', 'M21 12H9'],
  plus: ['M12 5v14', 'M5 12h14'],
  search: ['M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16z', 'M21 21l-4.35-4.35'],
  back: ['M15 18l-6-6 6-6'],
  more: ['M12 13a1 1 0 1 0 0-2 1 1 0 0 0 0 2z', 'M19 13a1 1 0 1 0 0-2 1 1 0 0 0 0 2z', 'M5 13a1 1 0 1 0 0-2 1 1 0 0 0 0 2z'],
  download: ['M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4', 'M7 10l5 5 5-5', 'M12 15V3'],
  pause: ['M10 4H6v16h4z', 'M18 4h-4v16h4z'],
  play: ['M6 4l14 8-14 8z'],
  trash: ['M3 6h18', 'M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6', 'M10 11v6', 'M14 11v6', 'M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2'],
  refresh: ['M21 12a9 9 0 1 1-3-6.7L21 8', 'M21 3v5h-5'],
  layers: ['M12 2L2 7l10 5 10-5-10-5z', 'M2 17l10 5 10-5', 'M2 12l10 5 10-5'],
  shield: ['M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z'],
  check: ['M20 6L9 17l-5-5'],
  x: ['M18 6L6 18', 'M6 6l12 12'],
  copy: ['M20 9h-9a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2v-9a2 2 0 0 0-2-2z', 'M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1'],
  key: ['M21 2l-2 2', 'M15.5 7.5l3 3L22 7l-3-3', 'M11.4 12.6a5.5 5.5 0 1 1-7.8 7.8 5.5 5.5 0 0 1 7.8-7.8z', 'M11.4 12.6L19 5'],
  alert: ['M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z', 'M12 9v4', 'M12 17h.01'],
  csv: ['M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z', 'M14 2v6h6', 'M8 13h8', 'M8 17h8'],
  chef: ['M6 13.9A4 4 0 0 1 7.5 6a5 5 0 0 1 9 0A4 4 0 0 1 18 13.9V21H6z', 'M6 17h12'],
};

export function icon(name, size = 18) {
  const NS = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('width', size);
  svg.setAttribute('height', size);
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '2');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  for (const d of ICONS[name] || []) {
    const p = document.createElementNS(NS, 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

// ── Formato ────────────────────────────────────────────────────────────────────────────────
// La BD guarda UTC ("YYYY-MM-DD HH:MM:SS"); se muestra en la zona del navegador.
export function parseDate(v) {
  if (!v) return null;
  const s = String(v);
  const d = new Date(/^\d{4}-\d{2}-\d{2}$/.test(s) ? s + 'T00:00:00Z' : s.includes('T') ? s : s.replace(' ', 'T') + 'Z');
  return isNaN(d) ? null : d;
}
const dfDate = new Intl.DateTimeFormat('es-MX', { day: '2-digit', month: 'short', year: 'numeric' });
const dfDateTime = new Intl.DateTimeFormat('es-MX', { day: '2-digit', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' });
const nf = new Intl.NumberFormat('es-MX');
const mf = new Intl.NumberFormat('es-MX', { style: 'currency', currency: 'MXN' });
export const fmtDate = v => { const d = parseDate(v); return d ? dfDate.format(d) : '—'; };
export const fmtDateTime = v => { const d = parseDate(v); return d ? dfDateTime.format(d) : '—'; };
export const fmtNum = v => nf.format(Number(v) || 0);
export const fmtMoney = v => mf.format(Number(v) || 0);
export function fmtRelative(v) {
  const d = parseDate(v);
  if (!d) return '—';
  const s = Math.round((Date.now() - d.getTime()) / 1000);
  if (s < 60) return 'hace un momento';
  if (s < 3600) return `hace ${Math.floor(s / 60)} min`;
  if (s < 86400) return `hace ${Math.floor(s / 3600)} h`;
  if (s < 86400 * 30) return `hace ${Math.floor(s / 86400)} d`;
  return fmtDate(v);
}

// ── Catálogos de presentación ──────────────────────────────────────────────────────────────
export const STATUS = {
  PROVISIONING: ['Aprovisionando', 'info'],
  ACTIVE: ['Activo', 'ok'],
  GRACE: ['En gracia', 'warn'],
  SUSPENDED: ['Suspendido', 'danger'],
  DELETING: ['En baja', 'violet'],
  DELETED: ['Eliminado', 'muted'],
};
export const BILLING = {
  trialing: ['Prueba', 'info'],
  active: ['Al corriente', 'ok'],
  past_due: ['Pago vencido', 'warn'],
  unpaid: ['Impagada', 'danger'],
  canceled: ['Cancelada', 'muted'],
  incomplete: ['Incompleta', 'warn'],
  incomplete_expired: ['Expirada', 'muted'],
};
// Catálogo de planes. Valores iniciales = crates/kl-core/src/plan.rs; al entrar se reemplazan con
// el catálogo que devuelve el servidor (`catalog` en /v1/tenants/metrics), que es la fuente de verdad.
export const PLANS = {
  trial: { label: 'Prueba', tagline: '14 días gratis', tables: 10, users: 5, branches: 1, exports: 1, facial: false, offline: false, price: { per_branch_mxn: 0, min_branches: 1, max_branches: 1, negotiable: false } },
  starter: { label: 'Esencial', tagline: 'Fondas, taquerías y cafeterías', tables: 30, users: 15, branches: 1, exports: 4, facial: false, offline: false, price: { per_branch_mxn: 699, min_branches: 1, max_branches: 1, negotiable: false } },
  pro: { label: 'Pro', tagline: 'Restaurantes con servicio completo', tables: 100, users: 60, branches: 3, exports: 30, facial: true, offline: true, price: { per_branch_mxn: 1499, min_branches: 1, max_branches: 3, negotiable: false } },
  enterprise: { label: 'Cadena', tagline: '4 sucursales o más · personalizado', tables: null, users: null, branches: null, exports: null, facial: true, offline: true, price: { per_branch_mxn: 1199, min_branches: 4, max_branches: null, negotiable: true } },
};
export function applyCatalog(catalog) {
  for (const c of catalog || []) {
    const p = PLANS[c.plan];
    if (!p) continue;
    p.price = c.price;
    const l = c.limits || {};
    Object.assign(p, { tables: l.max_active_tables ?? null, users: l.max_users ?? null, branches: l.max_branches ?? null,
      exports: l.max_exports_per_month ?? null, facial: !!l.facial_attendance, offline: !!l.offline_agent });
  }
}
// Mensualidad de lista (MXN sin IVA), igual que Plan::monthly_mxn.
export function monthly(plan, branches) {
  const pr = PLANS[plan]?.price;
  if (!pr) return 0;
  let b = Math.max(Number(branches) || 0, pr.min_branches);
  if (pr.max_branches != null) b = Math.min(b, pr.max_branches);
  return pr.per_branch_mxn * b;
}
export function priceLabel(plan) {
  const pr = PLANS[plan]?.price;
  if (!pr) return '';
  if (!pr.per_branch_mxn) return 'Gratis';
  const base = mf0.format(pr.per_branch_mxn);
  return pr.negotiable ? `Desde ${base} por sucursal` : pr.max_branches === 1 ? `${base} al mes` : `${base} por sucursal`;
}
const mf0 = new Intl.NumberFormat('es-MX', { style: 'currency', currency: 'MXN', maximumFractionDigits: 0 });
export const fmtMoney0 = v => mf0.format(Number(v) || 0);
export const FLAGS = {
  facial_login: ['Acceso y checador facial', 'Inicio de sesión con rostro + PIN y registro de asistencia.'],
  offline_agent: ['Agente local offline', 'Permite operar sin internet con el agente de sucursal.'],
  realtime_ws: ['Tiempo real', 'Actualizaciones por WebSocket en cocina, barra y caja.'],
  cfdi_invoicing: ['Facturación CFDI', 'Emisión de facturas electrónicas.'],
  reports_async_only: ['Reportes asíncronos', 'Los reportes pesados se generan en segundo plano.'],
};
export const ACTIONS = {
  'tenant.create_requested': 'Alta solicitada',
  'tenant.provisioned': 'Aprovisionado',
  'tenant.suspended': 'Suspendido',
  'tenant.reactivated': 'Reactivado',
  'tenant.plan_changed': 'Cambio de plan',
  'tenant.flags_changed': 'Funciones modificadas',
  'tenant.delete_requested': 'Baja solicitada',
  'tenant.deleted': 'Eliminado',
  'data.exported': 'Datos exportados',
};

export function badge(map, value, fallback) {
  const [label, tone] = map[value] || [fallback ?? value ?? '—', 'muted'];
  return h('span', { class: `badge badge-${tone}` }, h('span', { class: 'dot' }), label);
}
export const planBadge = p => h('span', { class: `plan plan-${p || 'trial'}` }, PLANS[p]?.label || p || '—');

// ── Avisos (toasts) ────────────────────────────────────────────────────────────────────────
export function toast(message, tone = 'ok') {
  const host = document.getElementById('toasts');
  const el = h('div', { class: `toast toast-${tone}`, role: tone === 'danger' ? 'alert' : 'status' },
    icon(tone === 'danger' ? 'alert' : 'check', 16), h('span', {}, message));
  host.append(el);
  while (host.children.length > 3) host.firstElementChild.remove();
  setTimeout(() => el.classList.add('out'), 4200);
  setTimeout(() => el.remove(), 4600);
}

// ── Diálogos ───────────────────────────────────────────────────────────────────────────────
// modal({title, body, actions:[{label, tone, onClick(close, btn) | close:true}], size})
export function modal({ title, subtitle, body, actions = [], size = 'md', onClose }) {
  const dlg = h('dialog', { class: `modal modal-${size}`, 'aria-label': title });
  const close = () => { dlg.close(); };
  dlg.addEventListener('close', () => { dlg.remove(); onClose?.(); });
  dlg.addEventListener('click', e => { if (e.target === dlg) close(); });
  const footer = h('footer', { class: 'modal-footer' });
  for (const a of actions) {
    const btn = h('button', { type: a.submit ? 'submit' : 'button', class: `btn btn-${a.tone || 'ghost'}`, disabled: a.disabled }, a.label);
    if (a.id) btn.id = a.id;
    btn.addEventListener('click', async e => {
      if (a.submit) return; // lo maneja el formulario
      e.preventDefault();
      if (a.close) return close();
      await runBusy(btn, () => a.onClick(close, btn));
    });
    footer.append(btn);
  }
  dlg.append(
    h('header', { class: 'modal-header' },
      h('div', {}, h('h2', {}, title), subtitle ? h('p', { class: 'muted' }, subtitle) : null),
      h('button', { type: 'button', class: 'icon-btn', 'aria-label': 'Cerrar', onclick: close }, icon('x'))),
    h('div', { class: 'modal-body' }, body),
    footer);
  document.body.append(dlg);
  dlg.showModal();
  return { dlg, close, footer };
}

export async function runBusy(btn, fn) {
  if (btn.disabled) return;
  btn.disabled = true;
  btn.classList.add('busy');
  try { await fn(); } catch (e) { toast(e.message || String(e), 'danger'); } finally {
    btn.disabled = false;
    btn.classList.remove('busy');
  }
}

// ── Menú contextual ────────────────────────────────────────────────────────────────────────
let openMenu = null;
export function menu(anchor, items) {
  closeMenu();
  const m = h('div', { class: 'menu', role: 'menu' });
  for (const it of items) {
    if (it === '-') { m.append(h('div', { class: 'menu-sep' })); continue; }
    const b = h('button', { type: 'button', role: 'menuitem', class: `menu-item ${it.tone ? 'menu-' + it.tone : ''}`, disabled: it.disabled },
      icon(it.icon, 16), it.label);
    b.addEventListener('click', e => { e.stopPropagation(); closeMenu(); it.onClick(); });
    m.append(b);
  }
  document.body.append(m);
  const r = anchor.getBoundingClientRect();
  const left = Math.min(r.right - m.offsetWidth, innerWidth - m.offsetWidth - 8);
  const top = r.bottom + 4 + m.offsetHeight > innerHeight ? r.top - m.offsetHeight - 4 : r.bottom + 4;
  Object.assign(m.style, { left: `${Math.max(8, left) + scrollX}px`, top: `${top + scrollY}px` });
  openMenu = m;
  m.querySelector('button:not([disabled])')?.focus();
}
export function closeMenu() { openMenu?.remove(); openMenu = null; }
document.addEventListener('click', closeMenu);
document.addEventListener('keydown', e => { if (e.key === 'Escape') closeMenu(); });

// ── Varios ─────────────────────────────────────────────────────────────────────────────────
export function debounce(fn, ms = 200) {
  let t;
  return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
}
export function slugify(s) {
  return String(s || '').normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase()
    .replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40);
}
export function randomPassword(n = 14) {
  const alphabet = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789!@#%*-_';
  const a = crypto.getRandomValues(new Uint32Array(n));
  return Array.from(a, x => alphabet[x % alphabet.length]).join('');
}
export function skeleton(rows = 3) {
  return h('div', { class: 'skeleton-wrap', 'aria-busy': 'true', 'aria-label': 'Cargando' },
    Array.from({ length: rows }, () => h('div', { class: 'skeleton' })));
}
export function empty(title, text, action) {
  return h('div', { class: 'empty' }, icon('layers', 28), h('h3', {}, title), text ? h('p', { class: 'muted' }, text) : null, action || null);
}
export function errorBox(e, retry) {
  return h('div', { class: 'empty error' }, icon('alert', 28), h('h3', {}, 'No se pudo cargar'),
    h('p', { class: 'muted' }, e?.message || String(e)),
    retry ? h('button', { class: 'btn btn-ghost', onclick: retry }, icon('refresh', 16), 'Reintentar') : null);
}
export function downloadText(filename, text, type = 'text/csv;charset=utf-8') {
  const url = URL.createObjectURL(new Blob(['\ufeff' + text], { type }));
  const a = h('a', { href: url, download: filename });
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
