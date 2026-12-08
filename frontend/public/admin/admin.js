// KitchenLink · Consola de plataforma (superadmin).
// Rutas: #/overview · #/tenants · #/tenants/{id}[/{tab}] · #/quotes · #/activity
import {
  h, clear, icon, toast, modal, runBusy, menu, debounce, slugify, randomPassword, skeleton, empty, errorBox,
  downloadText, badge, planBadge, fmtDate, fmtDateTime, fmtRelative, fmtNum, fmtMoney, parseDate,
  STATUS, BILLING, PLANS, FLAGS, ACTIONS, applyCatalog, monthly, priceLabel, fmtMoney0,
} from './ui.js';

const KL = await window.KL.ready;
const root = document.getElementById('root');
const PLATFORM_ID = '00000000-0000-0000-0000-000000000000';
const state = { tenants: null, filters: { q: '', status: '', plan: '' }, sort: { key: 'created_at', dir: -1 }, page: 1, refreshTimer: null };
const PAGE_SIZE = 15;

// ── API ──────────────────────────────────────────────────────────────────────────────────
async function api(path, { method = 'GET', body, idempotent = false } = {}) {
  const headers = {};
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  if (idempotent) headers['Idempotency-Key'] = crypto.randomUUID();
  const res = await fetch('/v1' + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  let data = {};
  try { data = await res.json(); } catch { /* respuesta sin cuerpo */ }
  if (!res.ok || data.success === false) {
    const err = new Error(data.message || `Error ${res.status}`);
    err.status = res.status;
    err.code = data.code;
    throw err;
  }
  return data;
}
const isAdmin = () => KL.auth.getUser()?.role === 'superadmin';

// ── Utilidades de vista ─────────────────────────────────────────────────────────────────
function hue(s) { let x = 0; for (const c of String(s)) x = (x * 31 + c.charCodeAt(0)) >>> 0; return x % 360; }
function logo(t, cls = 'logo') {
  const initials = String(t.name || t.slug || '?').split(/\s+/).filter(Boolean).slice(0, 2).map(w => w[0]).join('').toUpperCase();
  return h('div', { class: cls, style: { background: `linear-gradient(135deg, hsl(${hue(t.slug)} 62% 52%), hsl(${(hue(t.slug) + 40) % 360} 62% 44%))` } }, initials);
}
function copyable(value, label = 'Copiar') {
  return h('span', { class: 'copy' }, h('span', { class: 'mono' }, value),
    h('button', { type: 'button', title: label, 'aria-label': label, onclick: async e => {
      e.stopPropagation();
      try { await navigator.clipboard.writeText(value); toast('Copiado al portapapeles'); } catch { toast('No se pudo copiar', 'danger'); }
    } }, icon('copy', 14)));
}
function field(label, input, hint) {
  const err = h('div', { class: 'err', hidden: true });
  const wrap = h('div', { class: 'field' }, h('label', { for: input.id }, label), input, hint ? h('div', { class: 'hint' }, hint) : null, err);
  wrap.setError = msg => { err.hidden = !msg; err.textContent = msg || ''; input.setAttribute('aria-invalid', msg ? 'true' : 'false'); };
  return wrap;
}
const card = (title, sub, body, extra) => h('section', { class: 'card' },
  title ? h('div', { class: 'card-head' }, h('div', {}, h('h3', {}, title), sub ? h('p', {}, sub) : null), extra || null) : null, body);
const actionLabel = a => ACTIONS[a] || a;

// ── Esqueleto de la aplicación ──────────────────────────────────────────────────────────
function shell() {
  const user = KL.auth.getUser() || {};
  const initials = String(user.name || 'SA').split(/\s+/).map(w => w[0]).slice(0, 2).join('').toUpperCase();
  const navItem = (href, ic, label, id) => h('a', { href, id, dataset: { nav: href.split('/')[1] } }, icon(ic), label);
  const app = h('div', { class: 'app' },
    h('aside', { class: 'sidebar' },
      h('div', { class: 'brand' }, h('div', { class: 'brand-mark' }, h('img', { src: '/src/images/logos/kitchenlink-icon.svg', alt: '', width: 32, height: 32 })), h('div', {}, 'KitchenLink', h('small', {}, 'Plataforma'))),
      h('nav', { class: 'nav', 'aria-label': 'Principal' },
        h('div', { class: 'nav-label' }, 'General'),
        navItem('#/overview', 'grid', 'Resumen'),
        navItem('#/tenants', 'building', 'Clientes', 'navTenants'),
        navItem('#/quotes', 'csv', 'Cotizaciones', 'navQuotes'),
        navItem('#/activity', 'activity', 'Actividad')),
      h('div', { class: 'side-foot' },
        h('div', { class: 'avatar' }, initials),
        h('div', { class: 'who' }, h('strong', {}, user.name || 'Superadmin'), h('span', {}, 'Superadmin')),
        h('button', { class: 'icon-btn', title: 'Cerrar sesión', 'aria-label': 'Cerrar sesión', id: 'logout', onclick: () => KL.auth.logout() }, icon('logout')))),
    h('div', { class: 'main' },
      h('header', { class: 'topbar' },
        h('div', { class: 'crumbs', id: 'crumbs' }),
        h('div', { class: 'spacer' }),
        h('span', { class: 'env', id: 'env', hidden: true }),
        h('div', { class: 'health', id: 'health', title: 'Estado del API' }, h('span', { class: 'pulse' }), h('span', { id: 'healthText' }, 'Comprobando…'))),
      h('main', { class: 'content', id: 'view' })));
  clear(root, app);
  KL.config().then(c => {
    const env = c.env || (/^(localhost|127\.)/.test(location.hostname) ? 'local' : '');
    if (env && env !== 'prod') { const el = document.getElementById('env'); el.hidden = false; el.textContent = env; }
  }).catch(() => {});
  ping();
  setInterval(ping, 60000);
}

async function ping() {
  const el = document.getElementById('health');
  if (!el) return;
  const t0 = performance.now();
  try {
    const r = await fetch('/v1/tenants/health');
    if (!r.ok) throw new Error();
    el.className = 'health up';
    document.getElementById('healthText').textContent = `API operativa · ${Math.round(performance.now() - t0)} ms`;
  } catch {
    el.className = 'health down';
    document.getElementById('healthText').textContent = 'API sin respuesta';
  }
}

function setCrumbs(...parts) {
  const el = document.getElementById('crumbs');
  clear(el, parts.flatMap((p, i) => [i ? h('span', {}, '/') : null, i === parts.length - 1 ? h('strong', {}, p) : h('span', {}, p)]));
  document.title = `${parts[parts.length - 1]} · Consola KitchenLink`;
}

// ── Login ────────────────────────────────────────────────────────────────────────────────
function loginView(message) {
  const user = h('input', { class: 'input', id: 'username', name: 'username', autocomplete: 'username', required: true });
  const pass = h('input', { class: 'input', id: 'password', name: 'password', type: 'password', autocomplete: 'current-password', required: true });
  const alertBox = h('div', { class: 'alert alert-danger', role: 'alert', hidden: !message }, icon('alert', 16), h('span', {}, message || ''));
  const submit = h('button', { class: 'btn btn-primary', type: 'submit' }, 'Entrar a la consola');
  const form = h('form', { id: 'loginForm', novalidate: true }, field('Usuario', user), field('Contraseña', pass), alertBox, submit);
  form.addEventListener('submit', e => {
    e.preventDefault();
    if (!user.value.trim() || !pass.value) { alertBox.hidden = false; alertBox.lastChild.textContent = 'Escribe usuario y contraseña.'; return; }
    runBusy(submit, async () => {
      try {
        await KL.auth.login('platform', user.value.trim(), pass.value);
        if (!isAdmin()) {
          await fetch('/v1/auth/logout', { method: 'POST' }).catch(() => {});
          KL.auth.expire(false);
          throw new Error('Esta cuenta no tiene acceso a la consola de plataforma.');
        }
        history.replaceState(null, '', '/admin/#/overview');
        start();
      } catch (err) {
        alertBox.hidden = false;
        alertBox.lastChild.textContent = err.message || 'No se pudo iniciar sesión.';
        pass.value = '';
        pass.focus();
      }
    });
  });
  clear(root, h('div', { class: 'login' },
    h('div', { class: 'login-hero' },
      h('div', { class: 'brand' }, h('div', { class: 'brand-mark' }, h('img', { src: '/src/images/logos/kitchenlink-icon.svg', alt: '', width: 32, height: 32 })), h('div', {}, 'KitchenLink', h('small', {}, 'Plataforma'))),
      h('div', {},
        h('h1', {}, 'Consola de administración de clientes'),
        h('p', {}, 'Alta, planes, funciones, uso y ciclo de vida de cada restaurante en un solo lugar.'),
        h('ul', {},
          h('li', {}, icon('shield', 16), 'Acceso exclusivo para operadores de plataforma'),
          h('li', {}, icon('activity', 16), 'Todas las acciones quedan auditadas'),
          h('li', {}, icon('layers', 16), 'Aislamiento total entre clientes'))),
      h('p', { class: 'muted' }, '© KitchenLink')),
    h('div', { class: 'login-pane' },
      h('div', { class: 'login-card' },
        h('h2', {}, 'Iniciar sesión'),
        h('p', { class: 'muted' }, 'Usa tu cuenta de operador de plataforma.'),
        form))));
  document.title = 'Iniciar sesión · Consola KitchenLink';
  user.focus();
}

// ── Datos compartidos ────────────────────────────────────────────────────────────────────
async function loadTenants(force = false) {
  if (state.tenants && !force) return state.tenants;
  const data = await api('/tenants');
  state.tenants = data.tenants || [];
  const nav = document.getElementById('navTenants');
  if (nav) {
    nav.querySelector('.count')?.remove();
    nav.append(h('span', { class: 'count' }, fmtNum(state.tenants.filter(t => t.status !== 'DELETED').length)));
  }
  return state.tenants;
}

// ── Vista: Resumen ───────────────────────────────────────────────────────────────────────
async function overview(view) {
  setCrumbs('Plataforma', 'Resumen');
  clear(view,
    h('div', { class: 'page-head' },
      h('div', {}, h('h1', {}, 'Resumen'), h('p', {}, 'Estado general de la plataforma y de tus clientes.')),
      h('div', { class: 'page-actions' },
        h('button', { class: 'btn btn-ghost', id: 'refresh', onclick: e => runBusy(e.currentTarget, () => overview(view)) }, icon('refresh', 16), 'Actualizar'),
        h('button', { class: 'btn btn-primary', onclick: createTenantDialog }, icon('plus', 16), 'Nuevo cliente'))),
    skeleton(6));
  let metrics, tenants;
  try {
    [metrics, tenants] = await Promise.all([api('/tenants/metrics'), loadTenants(true)]);
  } catch (e) { return view.lastChild.replaceWith(errorBox(e, () => overview(view))); }

  const byStatus = {}, byPlan = {};
  for (const r of metrics.tenants || []) {
    byStatus[r.status] = (byStatus[r.status] || 0) + Number(r.n);
    if (!['DELETED', 'DELETING'].includes(r.status)) byPlan[r.plan] = (byPlan[r.plan] || 0) + Number(r.n);
  }
  const live = Object.entries(byStatus).filter(([s]) => s !== 'DELETED').reduce((a, [, n]) => a + n, 0);
  const activity = metrics.activity || [];
  const sales24 = activity.reduce((a, r) => a + Number(r.sales_24h || 0), 0);
  const revenue24 = activity.reduce((a, r) => a + Number(r.revenue_24h || 0), 0);
  const signups30 = (metrics.signups || []).reduce((a, r) => a + Number(r.n), 0);
  const pastDue = tenants.filter(t => ['past_due', 'unpaid'].includes(t.billing_status)).length;
  applyCatalog(metrics.catalog);
  const rev = metrics.revenue || { mrr: 0, arr: 0, paying_tenants: 0, by_plan: {} };

  const kpi = (label, value, ic, tone, foot) => h('div', { class: `card kpi tone-${tone}` },
    h('div', { class: 'kpi-top' }, h('span', {}, label), h('span', { class: 'kpi-icon' }, icon(ic, 16))),
    h('div', { class: 'kpi-value' }, value), h('div', { class: 'kpi-foot' }, foot));

  const kpis = h('div', { class: 'grid kpis' },
    kpi('Ingreso mensual', fmtMoney0(rev.mrr), 'layers', 'violet', `${rev.estimated ? 'Estimado · ' : ''}${fmtNum(rev.paying_tenants)} de pago · sin IVA`),
    kpi('Clientes', fmtNum(live), 'building', 'accent', `${fmtNum(signups30)} altas en 30 días`),
    kpi('Activos', fmtNum(byStatus.ACTIVE || 0), 'check', 'ok', live ? `${Math.round((byStatus.ACTIVE || 0) * 100 / live)} % del total` : '—'),
    kpi('En gracia', fmtNum(byStatus.GRACE || 0), 'alert', 'warn', `${fmtNum(pastDue)} con pago vencido`),
    kpi('Suspendidos', fmtNum(byStatus.SUSPENDED || 0), 'pause', 'danger', `${fmtNum((byStatus.DELETING || 0) + (byStatus.PROVISIONING || 0))} en alta o baja`),
    kpi('Ventas 24 h', fmtNum(sales24), 'activity', 'info', `${fmtMoney(revenue24)} procesados`));

  // Altas por día (30 días)
  const days = [];
  const counts = Object.fromEntries((metrics.signups || []).map(r => [String(r.day).slice(0, 10), Number(r.n)]));
  for (let i = 29; i >= 0; i--) {
    const d = new Date(Date.now() - i * 86400000);
    const key = d.toISOString().slice(0, 10);
    days.push({ key, n: counts[key] || 0, d });
  }
  const signupCard = card('Altas de clientes', 'Últimos 30 días', h('div', { class: 'card-body' }, barChart(days)));

  // Distribución por plan
  const totalPlans = Object.values(byPlan).reduce((a, b) => a + b, 0) || 1;
  const planCard = card('Clientes por plan', `Ingreso anualizado ${fmtMoney0(rev.arr)} (lista, sin IVA)`, h('div', { class: 'card-body' },
    Object.keys(PLANS).length ? h('div', { class: 'hbars' }, Object.keys(PLANS).map(p => h('div', { class: 'hbar-row' },
      planBadge(p),
      h('div', { class: 'hbar-track' }, h('div', { class: 'hbar-fill', style: { width: `${((byPlan[p] || 0) * 100) / totalPlans}%` } })),
      h('span', { class: 'n' }, fmtNum(byPlan[p] || 0)),
      h('span', { class: 'm', title: 'Ingreso mensual del plan' }, fmtMoney0(rev.by_plan?.[p] || 0))))) : empty('Sin clientes')));

  // Distribución por estado (barra apilada)
  const tones = { ACTIVE: 'var(--ok)', GRACE: 'var(--warn)', SUSPENDED: 'var(--danger)', PROVISIONING: 'var(--info)', DELETING: 'var(--violet)' };
  const statusCard = card('Estado de cuentas', null, h('div', { class: 'card-body' },
    h('div', { class: 'stack', role: 'img', 'aria-label': 'Distribución por estado' },
      Object.entries(tones).map(([s, c]) => h('span', { style: { width: `${((byStatus[s] || 0) * 100) / (live || 1)}%`, background: c }, title: `${STATUS[s][0]}: ${byStatus[s] || 0}` }))),
    h('div', { class: 'legend' }, Object.entries(tones).map(([s, c]) => h('span', {}, h('i', { style: { background: c } }), `${STATUS[s][0]} · ${fmtNum(byStatus[s] || 0)}`)))));

  // Actividad 24 h por cliente
  const bySlug = Object.fromEntries(tenants.map(t => [t.slug, t]));
  const top = activity.filter(r => Number(r.sales_24h) > 0).slice(0, 8);
  const topCard = card('Clientes más activos', 'Ventas cobradas en las últimas 24 h',
    top.length ? h('div', { class: 'table-wrap' }, h('table', { class: 'data' },
      h('thead', {}, h('tr', {}, h('th', {}, 'Cliente'), h('th', { class: 'num' }, 'Ventas'), h('th', { class: 'num' }, 'Importe'))),
      h('tbody', {}, top.map(r => {
        const t = bySlug[r.slug] || { slug: r.slug, name: r.slug };
        return h('tr', { class: t.tenant_id ? 'clickable' : '', onclick: () => t.tenant_id && (location.hash = `#/tenants/${t.tenant_id}`) },
          h('td', {}, h('div', { class: 'cell-main' }, logo(t), h('div', {}, h('strong', {}, t.name), h('span', {}, t.slug)))),
          h('td', { class: 'num' }, fmtNum(r.sales_24h)), h('td', { class: 'num' }, fmtMoney(r.revenue_24h)));
      }))))
      : empty('Sin ventas en las últimas 24 h', 'Cuando los restaurantes cobren, aparecerán aquí.'));

  const recentCard = card('Actividad reciente', 'Acciones de operadores de plataforma', timeline((metrics.recent_actions || []).slice(0, 8), true),
    h('a', { href: '#/activity', class: 'btn btn-ghost' }, 'Ver todo'));

  clear(view, view.firstChild, kpis,
    h('div', { class: 'grid cols-2' }, signupCard, h('div', { class: 'grid' }, statusCard, planCard)),
    h('div', { class: 'grid cols-2b', style: { marginTop: '16px' } }, topCard, recentCard));
}

function barChart(days) {
  const NS = 'http://www.w3.org/2000/svg';
  const W = 640, H = 250, P = { l: 28, r: 8, t: 10, b: 24 };
  const peak = Math.max(...days.map(d => d.n));
  const max = Math.max(2, peak % 2 ? peak + 1 : peak); // marcas enteras: 0, max/2, max
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`);
  svg.setAttribute('class', 'chart');
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-label', `Altas por día; total ${days.reduce((a, d) => a + d.n, 0)}`);
  const el = (tag, attrs, text) => { const e = document.createElementNS(NS, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text !== undefined) e.textContent = text; svg.append(e); return e; };
  const iw = W - P.l - P.r, ih = H - P.t - P.b;
  for (const f of [0, .5, 1]) {
    const y = P.t + ih - ih * f;
    el('line', { x1: P.l, x2: W - P.r, y1: y, y2: y, class: 'grid-line' });
    el('text', { x: P.l - 6, y: y + 3, 'text-anchor': 'end', class: 'axis' }, String(Math.round(max * f)));
  }
  const bw = iw / days.length;
  days.forEach((d, i) => {
    const bh = (d.n / max) * ih;
    const r = el('rect', { x: P.l + i * bw + bw * .18, y: P.t + ih - bh, width: bw * .64, height: Math.max(bh, d.n ? 2 : 0), rx: 3, class: 'bar' });
    const title = document.createElementNS(NS, 'title');
    title.textContent = `${fmtDate(d.key)}: ${d.n} alta${d.n === 1 ? '' : 's'}`;
    r.append(title);
    if (i % 5 === 0 || i === days.length - 1) el('text', { x: P.l + i * bw + bw / 2, y: H - 6, 'text-anchor': 'middle', class: 'axis' }, d.d.toLocaleDateString('es-MX', { day: '2-digit', month: 'short' }));
  });
  return svg;
}

function timeline(rows, withTenant) {
  if (!rows.length) return empty('Sin actividad', 'Las acciones de plataforma aparecerán aquí.');
  const iconFor = a => a.includes('suspend') ? 'pause' : a.includes('reactiv') ? 'play' : a.includes('delete') ? 'trash' : a.includes('export') ? 'download' : a.includes('plan') ? 'layers' : a.includes('flag') ? 'key' : 'plus';
  return h('ul', { class: 'timeline' }, rows.map(r => h('li', {},
    h('span', { class: 'tl-icon' }, icon(iconFor(r.action), 15)),
    h('div', { class: 'tl-body' },
      h('strong', {}, actionLabel(r.action)),
      withTenant && r.slug ? [' · ', r.target_tenant_id || r.slug ? h('a', { href: '#/tenants', onclick: e => { const t = state.tenants?.find(x => x.slug === r.slug); if (t) { e.preventDefault(); location.hash = `#/tenants/${t.tenant_id}`; } } }, r.name || r.slug) : null] : null,
      h('div', { class: 'muted' }, `por ${r.actor}`)),
    h('span', { class: 'tl-time', title: fmtDateTime(r.created_at) }, fmtRelative(r.created_at)))));
}

// ── Vista: Clientes ──────────────────────────────────────────────────────────────────────
async function tenantsView(view) {
  setCrumbs('Plataforma', 'Clientes');
  const f = state.filters;
  const q = h('input', { class: 'input', id: 'search', type: 'search', placeholder: 'Buscar por nombre, subdominio o correo', value: f.q, 'aria-label': 'Buscar clientes' });
  const sel = (id, label, map, value) => h('select', { class: 'select', id, 'aria-label': label },
    h('option', { value: '' }, label), Object.entries(map).map(([k, v]) => h('option', { value: k, selected: k === value }, Array.isArray(v) ? v[0] : v.label)));
  const status = sel('fStatus', 'Todos los estados', STATUS, f.status);
  const plan = sel('fPlan', 'Todos los planes', PLANS, f.plan);
  const body = h('div', {}, skeleton(6));
  const counter = h('span', {});
  const pager = h('div', { class: 'pager' });

  clear(view,
    h('div', { class: 'page-head' },
      h('div', {}, h('h1', {}, 'Clientes'), h('p', {}, 'Restaurantes registrados en la plataforma.')),
      h('div', { class: 'page-actions' },
        h('button', { class: 'btn btn-ghost', id: 'exportCsv', onclick: exportCsv }, icon('csv', 16), 'Exportar CSV'),
        h('button', { class: 'btn btn-primary', id: 'newTenant', onclick: createTenantDialog }, icon('plus', 16), 'Nuevo cliente'))),
    h('section', { class: 'card' },
      h('div', { class: 'toolbar' }, h('div', { class: 'search' }, icon('search', 16), q), status, plan,
        h('div', { style: { flex: '1' } }),
        h('button', { class: 'icon-btn', title: 'Actualizar', 'aria-label': 'Actualizar', onclick: e => runBusy(e.currentTarget, async () => { await loadTenants(true); render(); }) }, icon('refresh', 16))),
      body,
      h('div', { class: 'table-foot' }, counter, pager)));

  const render = () => {
    const all = state.tenants || [];
    const needle = f.q.trim().toLowerCase();
    let rows = all.filter(t => (f.status ? t.status === f.status : t.status !== 'DELETED') && (!f.plan || t.plan === f.plan) &&
      (!needle || [t.name, t.slug, t.owner_email].some(v => String(v || '').toLowerCase().includes(needle))));
    const { key, dir } = state.sort;
    rows.sort((a, b) => {
      let x = a[key], y = b[key];
      if (key === 'active_users') { x = Number(x); y = Number(y); }
      else if (key === 'mrr') { x = monthly(a.plan, a.branches); y = monthly(b.plan, b.branches); }
      else if (key === 'created_at') { x = parseDate(x)?.getTime() || 0; y = parseDate(y)?.getTime() || 0; }
      else { x = String(x || '').toLowerCase(); y = String(y || '').toLowerCase(); }
      return x < y ? -dir : x > y ? dir : 0;
    });
    const pages = Math.max(1, Math.ceil(rows.length / PAGE_SIZE));
    state.page = Math.min(state.page, pages);
    const slice = rows.slice((state.page - 1) * PAGE_SIZE, state.page * PAGE_SIZE);
    const deleted = all.filter(t => t.status === 'DELETED').length;
    const visible = all.length - (f.status === 'DELETED' ? 0 : deleted);
    counter.textContent = (rows.length === visible ? `${fmtNum(rows.length)} clientes` : `${fmtNum(rows.length)} de ${fmtNum(visible)} clientes`)
      + (deleted && f.status !== 'DELETED' ? ` · ${fmtNum(deleted)} eliminados ocultos` : '');
    clear(pager,
      h('button', { class: 'btn btn-ghost', disabled: state.page <= 1, onclick: () => { state.page--; render(); } }, 'Anterior'),
      h('button', { class: 'btn btn-ghost', disabled: state.page >= pages, onclick: () => { state.page++; render(); } }, 'Siguiente'));
    if (!all.length) return clear(body, empty('Aún no hay clientes', 'Da de alta el primer restaurante para empezar.', h('button', { class: 'btn btn-primary', onclick: createTenantDialog }, icon('plus', 16), 'Nuevo cliente')));
    if (!rows.length) return clear(body, empty('Sin resultados', 'Ningún cliente coincide con los filtros.', h('button', { class: 'btn btn-ghost', onclick: () => { Object.assign(f, { q: '', status: '', plan: '' }); q.value = ''; status.value = ''; plan.value = ''; render(); } }, 'Limpiar filtros')));
    const th = (label, k, cls) => {
      const active = state.sort.key === k;
      return h('th', { class: `sortable ${cls || ''}`, scope: 'col', 'aria-sort': active ? (state.sort.dir > 0 ? 'ascending' : 'descending') : 'none',
        onclick: () => { state.sort = { key: k, dir: active ? -state.sort.dir : 1 }; render(); } },
        label, active ? h('span', { class: 'arrow' }, state.sort.dir > 0 ? '▲' : '▼') : null);
    };
    clear(body, h('div', { class: 'table-wrap' }, h('table', { class: 'data', id: 'tenantsTable' },
      h('thead', {}, h('tr', {}, th('Cliente', 'name'), th('Estado', 'status'), th('Plan', 'plan'), th('Facturación', 'billing_status'),
        th('Usuarios', 'active_users', 'num'), th('Mensualidad', 'mrr', 'num'), th('Alta', 'created_at'), h('th', { class: 'num' }, h('span', { class: 'sr-only' }, 'Acciones')))),
      h('tbody', {}, slice.map(t => h('tr', { class: 'clickable', dataset: { slug: t.slug }, onclick: () => (location.hash = `#/tenants/${t.tenant_id}`) },
        h('td', {}, h('div', { class: 'cell-main' }, logo(t), h('div', {}, h('strong', {}, t.name), h('span', {}, t.slug, t.owner_email ? ` · ${t.owner_email}` : '')))),
        h('td', {}, badge(STATUS, t.status)),
        h('td', {}, planBadge(t.plan)),
        h('td', {}, t.billing_status ? badge(BILLING, t.billing_status) : h('span', { class: 'muted' }, 'Sin suscripción')),
        h('td', { class: 'num' }, fmtNum(t.active_users)),
        h('td', { class: 'num', title: `${fmtNum(t.branches)} sucursal(es) activas · sin IVA` },
          ['ACTIVE', 'GRACE'].includes(t.status) ? fmtMoney0(monthly(t.plan, t.branches)) : h('span', { class: 'muted' }, '—')),
        h('td', { title: fmtDateTime(t.created_at) }, fmtDate(t.created_at)),
        h('td', { class: 'num' }, h('button', { class: 'icon-btn', 'aria-label': `Acciones de ${t.name}`, 'aria-haspopup': 'menu',
          onclick: e => { e.stopPropagation(); menu(e.currentTarget, tenantMenu(t)); } }, icon('more')))))))));
  };

  q.addEventListener('input', debounce(() => { f.q = q.value; state.page = 1; render(); }, 150));
  status.addEventListener('change', () => { f.status = status.value; state.page = 1; render(); });
  plan.addEventListener('change', () => { f.plan = plan.value; state.page = 1; render(); });
  try { await loadTenants(true); render(); } catch (e) { clear(body, errorBox(e, () => tenantsView(view))); }
}

function exportCsv() {
  const rows = state.tenants || [];
  const cols = ['tenant_id', 'name', 'slug', 'status', 'plan', 'billing_status', 'active_users', 'branches', 'monthly_mxn', 'owner_email', 'cell', 'created_at', 'suspended_at'];
  rows.forEach(r => { r.monthly_mxn = ['ACTIVE', 'GRACE'].includes(r.status) ? monthly(r.plan, r.branches) : 0; });
  // Neutraliza fórmulas al abrir en Excel (CSV injection).
  const cell = v => { let s = String(v ?? ''); if (/^[=+\-@\t\r]/.test(s)) s = "'" + s; return `"${s.replace(/"/g, '""')}"`; };
  downloadText(`clientes-${new Date().toISOString().slice(0, 10)}.csv`, [cols.join(','), ...rows.map(r => cols.map(c => cell(r[c])).join(','))].join('\r\n'));
  toast(`${fmtNum(rows.length)} clientes exportados`);
}

function tenantMenu(t, after) {
  const suspended = t.status === 'SUSPENDED';
  const canToggle = ['ACTIVE', 'GRACE', 'SUSPENDED'].includes(t.status);
  const gone = ['DELETING', 'DELETED'].includes(t.status);
  return [
    { icon: 'building', label: 'Ver ficha', onClick: () => (location.hash = `#/tenants/${t.tenant_id}`) },
    { icon: 'layers', label: 'Cambiar plan', disabled: gone, onClick: () => changePlanDialog(t, after) },
    suspended
      ? { icon: 'play', label: 'Reactivar', disabled: !canToggle, onClick: () => reactivateDialog(t, after) }
      : { icon: 'pause', label: 'Suspender', disabled: !canToggle, onClick: () => suspendDialog(t, after) },
    { icon: 'download', label: 'Exportar datos', disabled: t.status === 'DELETED', onClick: () => exportDialog(t, after) },
    '-',
    { icon: 'trash', label: 'Dar de baja', tone: 'danger', disabled: gone, onClick: () => deleteDialog(t, after) },
  ];
}

// ── Diálogos de acciones ─────────────────────────────────────────────────────────────────
async function afterChange(after) {
  await loadTenants(true).catch(() => {});
  if (after) return after();
  route();
}

function createTenantDialog() {
  const name = h('input', { class: 'input', id: 'ntName', maxlength: 150, placeholder: 'Ej. Taquería El Fogón', autocomplete: 'off' });
  const slug = h('input', { class: 'input', id: 'ntSlug', maxlength: 40, placeholder: 'taqueria-el-fogon', autocomplete: 'off', spellcheck: 'false' });
  const email = h('input', { class: 'input', id: 'ntEmail', type: 'email', placeholder: 'dueno@restaurante.mx', autocomplete: 'off' });
  const user = h('input', { class: 'input', id: 'ntUser', value: 'gerente', maxlength: 50, autocomplete: 'off' });
  const pass = h('input', { class: 'input mono', id: 'ntPass', type: 'text', value: randomPassword(), autocomplete: 'new-password', spellcheck: 'false' });
  let slugTouched = false;
  name.addEventListener('input', () => { if (!slugTouched) slug.value = slugify(name.value); });
  slug.addEventListener('input', () => { slugTouched = true; slug.value = slug.value.toLowerCase().replace(/[^a-z0-9-]/g, ''); });
  const planOpts = h('div', { class: 'plans', role: 'radiogroup', 'aria-label': 'Plan' }, Object.entries(PLANS).map(([k, p]) => planOption(k, p, k === 'trial', 'ntPlan')));
  const fName = field('Nombre del restaurante', name), fSlug = field('Subdominio', h('div', { class: 'prefix' }, h('span', {}, 'https://'), slug), '3–40 caracteres: minúsculas, números y guiones.');
  fSlug.querySelector('label').htmlFor = 'ntSlug';
  const fEmail = field('Correo del dueño', email, 'Opcional. Recibe avisos de facturación.');
  const fUser = field('Usuario del gerente', user);
  const fPass = field('Contraseña inicial', h('div', { class: 'input-group' }, pass,
    h('button', { type: 'button', class: 'btn btn-ghost', title: 'Generar otra', onclick: () => { pass.value = randomPassword(); } }, icon('refresh', 16)),
    h('button', { type: 'button', class: 'btn btn-ghost', title: 'Copiar', onclick: async () => { await navigator.clipboard.writeText(pass.value).catch(() => {}); toast('Contraseña copiada'); } }, icon('copy', 16))),
  'Compártela por un canal seguro; el gerente debe cambiarla al entrar.');
  fPass.querySelector('label').htmlFor = 'ntPass';
  const validate = () => {
    let ok = true;
    const set = (f, msg) => { f.setError(msg); if (msg) ok = false; };
    set(fName, name.value.trim() ? (name.value.trim().length > 150 ? 'Máximo 150 caracteres.' : '') : 'Escribe el nombre.');
    set(fSlug, /^[a-z0-9](?:[a-z0-9-]{1,38})[a-z0-9]$/.test(slug.value) ? (state.tenants?.some(t => t.slug === slug.value) ? 'Ese subdominio ya está en uso.' : '') : 'Subdominio inválido.');
    set(fEmail, !email.value || /^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(email.value) ? '' : 'Correo inválido.');
    set(fUser, /^[A-Za-z0-9._-]{3,50}$/.test(user.value) ? '' : '3–50 caracteres sin espacios.');
    set(fPass, pass.value.length >= 8 ? '' : 'Mínimo 8 caracteres.');
    return ok;
  };
  modal({
    title: 'Nuevo cliente', subtitle: 'Se aprovisiona su espacio, su gerente y su subdominio.', size: 'lg',
    body: [h('div', { class: 'row-2' }, fName, fSlug), h('div', { class: 'field' }, h('label', {}, 'Plan'), planOpts), h('div', { class: 'row-2' }, fEmail, fUser), fPass],
    actions: [
      { label: 'Cancelar', close: true },
      { label: 'Crear cliente', tone: 'primary', id: 'ntSubmit', onClick: async close => {
        if (!validate()) return;
        const plan = document.querySelector('input[name="ntPlan"]:checked')?.value || 'trial';
        try {
          await api('/tenants', { method: 'POST', idempotent: true, body: { name: name.value.trim(), slug: slug.value, plan, admin_email: email.value.trim(), admin_username: user.value.trim(), admin_password: pass.value } });
        } catch (e) {
          if (e.code === 'SLUG_TAKEN') return fSlug.setError(e.message);
          throw e;
        }
        close();
        toast(`${name.value.trim()} creado; aprovisionando…`);
        await afterChange();
      } },
    ],
  });
  name.focus();
}

function planOption(key, p, checked, group, current) {
  const q = (v, one, many, unlimited) => (v === null ? unlimited : `${fmtNum(v)} ${v === 1 ? one : many}`);
  return h('label', { class: 'plan-opt' },
    h('input', { type: 'radio', name: group, value: key, checked }),
    current ? h('span', { class: 'current' }, 'Actual') : null,
    h('strong', {}, p.label),
    h('span', { class: 'price' }, priceLabel(key), p.price?.per_branch_mxn ? h('small', {}, ' + IVA') : null),
    h('span', {}, `${q(p.users, 'usuario', 'usuarios', 'Usuarios ilimitados')} · ${q(p.tables, 'mesa', 'mesas', 'mesas ilimitadas')}`),
    h('span', {}, `${p.branches > 1 ? 'Hasta ' : ''}${q(p.branches, 'sucursal', 'sucursales', 'Sucursales ilimitadas')}${p.facial ? ' · Facial' : ''}${p.offline ? ' · Offline' : ''}`));
}

function changePlanDialog(t, after) {
  const opts = h('div', { class: 'plans', role: 'radiogroup', 'aria-label': 'Plan' }, Object.entries(PLANS).map(([k, p]) => planOption(k, p, k === t.plan, 'cpPlan', k === t.plan)));
  modal({
    title: 'Cambiar plan', subtitle: `${t.name} · los límites aplican de inmediato.`,
    body: [opts, h('p', { class: 'muted' }, 'Si el cliente factura con Stripe, el cambio de cobro se hace desde su suscripción; aquí solo se ajustan los límites operativos.')],
    actions: [
      { label: 'Cancelar', close: true },
      { label: 'Guardar plan', tone: 'primary', id: 'cpSubmit', onClick: async close => {
        const plan = document.querySelector('input[name="cpPlan"]:checked')?.value;
        if (!plan || plan === t.plan) return close();
        await api(`/tenants/${t.tenant_id}/plan`, { method: 'POST', body: { plan } });
        close();
        toast(`Plan de ${t.name}: ${PLANS[plan].label}`);
        await afterChange(after);
      } },
    ],
  });
}

function suspendDialog(t, after) {
  const reason = h('textarea', { class: 'input', id: 'spReason', maxlength: 500, placeholder: 'Ej. Falta de pago tras el periodo de gracia' });
  const fReason = field('Motivo', reason, 'Queda en la auditoría de plataforma.');
  modal({
    title: `Suspender ${t.name}`,
    body: [h('div', { class: 'danger-zone' }, icon('alert', 18), h('div', {}, 'Los usuarios del restaurante no podrán iniciar sesión ni operar. Los datos se conservan y la cuenta puede reactivarse.')), fReason],
    actions: [
      { label: 'Cancelar', close: true },
      { label: 'Suspender', tone: 'danger', id: 'spSubmit', onClick: async close => {
        if (reason.value.trim().length < 5) return fReason.setError('Describe el motivo (mínimo 5 caracteres).');
        await api(`/tenants/${t.tenant_id}/suspend`, { method: 'POST', body: { reason: reason.value.trim() } });
        close();
        toast(`${t.name} suspendido`);
        await afterChange(after);
      } },
    ],
  });
  reason.focus();
}

function reactivateDialog(t, after) {
  modal({
    title: `Reactivar ${t.name}`, subtitle: 'Los usuarios podrán volver a iniciar sesión de inmediato.',
    body: [],
    actions: [
      { label: 'Cancelar', close: true },
      { label: 'Reactivar', tone: 'primary', id: 'raSubmit', onClick: async close => {
        await api(`/tenants/${t.tenant_id}/reactivate`, { method: 'POST', body: {} });
        close();
        toast(`${t.name} reactivado`);
        await afterChange(after);
      } },
    ],
  });
}

function exportDialog(t) {
  const out = h('div', {});
  const m = modal({
    title: 'Exportar datos', subtitle: `Copia completa de ${t.name} en JSON (portabilidad).`,
    body: [h('p', { class: 'muted' }, 'La exportación incluye todas las tablas del cliente y queda registrada en la auditoría. El enlace de descarga es temporal.'), out],
    actions: [
      { label: 'Cerrar', close: true },
      { label: 'Generar exportación', tone: 'primary', id: 'exSubmit', onClick: async (_, btn) => {
        const r = await api(`/tenants/${t.tenant_id}/export`, { method: 'POST', idempotent: true, body: {} });
        btn.remove();
        let href = null;
        try { const u = new URL(r.download_url, location.href); if (['https:', 'http:'].includes(u.protocol)) href = u.href; } catch { /* sin URL */ }
        clear(out, h('div', { class: 'alert', style: { background: 'var(--ok-bg)', color: '#0b6b4b' } }, icon('check', 16),
          h('div', {}, h('strong', {}, 'Exportación lista'), h('div', { class: 'mono' }, r.key),
            href ? h('a', { href, target: '_blank', rel: 'noopener noreferrer', class: 'btn btn-ghost', style: { marginTop: '8px' } }, icon('download', 16), 'Descargar') : null)));
        toast('Exportación generada');
      } },
    ],
  });
  return m;
}

function deleteDialog(t, after) {
  const confirmInput = h('input', { class: 'input mono', id: 'dlConfirm', autocomplete: 'off', spellcheck: 'false', placeholder: t.slug });
  const m = modal({
    title: `Dar de baja ${t.name}`,
    body: [
      h('div', { class: 'danger-zone' }, icon('alert', 18), h('div', {},
        h('strong', {}, 'Esta acción es irreversible. '),
        'Se exportan los datos del cliente, se eliminan sus usuarios y registros y se libera el subdominio.')),
      field(`Escribe «${t.slug}» para confirmar`, confirmInput),
    ],
    actions: [
      { label: 'Cancelar', close: true },
      { label: 'Dar de baja definitivamente', tone: 'danger', id: 'dlSubmit', disabled: true, onClick: async close => {
        if (confirmInput.value !== t.slug) return;
        await api(`/tenants/${t.tenant_id}`, { method: 'DELETE', body: { confirm_slug: confirmInput.value } });
        close();
        toast(`Baja de ${t.name} en proceso`);
        if (location.hash.startsWith(`#/tenants/${t.tenant_id}`)) { await loadTenants(true).catch(() => {}); location.hash = '#/tenants'; } else await afterChange(after);
      } },
    ],
  });
  const btn = m.footer.querySelector('#dlSubmit');
  confirmInput.addEventListener('input', () => { btn.disabled = confirmInput.value !== t.slug; });
  confirmInput.focus();
}

// ── Vista: ficha de cliente ──────────────────────────────────────────────────────────────
const TABS = [['summary', 'Resumen'], ['usage', 'Uso y límites'], ['flags', 'Funciones'], ['audit', 'Auditoría'], ['history', 'Historial de plataforma']];

async function tenantDetail(view, id, tab = 'summary') {
  setCrumbs('Plataforma', 'Clientes', '…');
  clear(view, h('a', { href: '#/tenants', class: 'back' }, icon('back', 16), 'Clientes'), skeleton(5));
  let data;
  try { data = await api(`/tenants/${id}`); } catch (e) { return view.lastChild.replaceWith(errorBox(e, () => tenantDetail(view, id, tab))); }
  const t = data.tenant;
  const listRow = state.tenants?.find(x => x.tenant_id === id) || {};
  t.billing_status = data.subscription?.status || listRow.billing_status;
  t.branches = listRow.branches ?? 1;
  setCrumbs('Plataforma', 'Clientes', t.name);
  const reload = () => tenantDetail(view, id, currentTab());
  const currentTab = () => (location.hash.split('/')[3] || 'summary');

  const actions = h('div', { class: 'page-actions' },
    h('button', { class: 'btn btn-ghost', id: 'actPlan', disabled: ['DELETING', 'DELETED'].includes(t.status), onclick: () => changePlanDialog(t, reload) }, icon('layers', 16), 'Cambiar plan'),
    t.status === 'SUSPENDED'
      ? h('button', { class: 'btn btn-primary', id: 'actReactivate', onclick: () => reactivateDialog(t, reload) }, icon('play', 16), 'Reactivar')
      : h('button', { class: 'btn btn-ghost', id: 'actSuspend', disabled: !['ACTIVE', 'GRACE'].includes(t.status), onclick: () => suspendDialog(t, reload) }, icon('pause', 16), 'Suspender'),
    h('button', { class: 'icon-btn', 'aria-label': 'Más acciones', 'aria-haspopup': 'menu', id: 'actMore', onclick: e => { e.stopPropagation(); menu(e.currentTarget, tenantMenu(t, reload).slice(3)); } }, icon('more')));

  const hero = h('section', { class: 'card hero' }, logo(t),
    h('div', { class: 'hero-text' },
      h('h1', {}, t.name, badge(STATUS, t.status), planBadge(t.plan)),
      h('div', { class: 'hero-meta' },
        h('span', {}, icon('building', 14), t.slug),
        h('span', {}, icon('layers', 14), `Célula ${t.cell}`),
        h('span', {}, icon('activity', 14), `Alta ${fmtDate(t.created_at)}`))),
    actions);

  const panel = h('div', { id: 'tabPanel', role: 'tabpanel' });
  const tabs = h('div', { class: 'tabs', role: 'tablist' }, TABS.map(([k, label]) => h('button', { class: 'tab', role: 'tab', id: `tab-${k}`, 'aria-selected': String(k === tab),
    onclick: () => { history.replaceState(null, '', `#/tenants/${id}/${k}`); tabs.querySelectorAll('.tab').forEach(b => b.setAttribute('aria-selected', String(b.id === `tab-${k}`))); showTab(k); } }, label)));

  const showTab = async k => {
    clear(panel, skeleton(4));
    try {
      if (k === 'summary') clear(panel, summaryTab(t, data));
      else if (k === 'usage') clear(panel, usageTab(await api(`/tenants/${id}/usage`)));
      else if (k === 'flags') clear(panel, flagsTab(t, await api(`/tenants/${id}/flags`)));
      else if (k === 'audit') clear(panel, auditTab(await api(`/tenants/${id}/audit`)));
      else if (k === 'history') clear(panel, card('Historial de plataforma', 'Acciones de operadores sobre este cliente', timeline(data.platform_actions || [], false)));
    } catch (e) { clear(panel, errorBox(e, () => showTab(k))); }
  };

  clear(view, h('a', { href: '#/tenants', class: 'back' }, icon('back', 16), 'Clientes'), hero, tabs, panel);
  showTab(TABS.some(([k]) => k === tab) ? tab : 'summary');
}

function summaryTab(t, data) {
  const s = data.subscription;
  const info = card('Datos del cliente', null, h('div', { class: 'card-body' }, h('dl', { class: 'props' },
    h('dt', {}, 'ID'), h('dd', {}, copyable(t.tenant_id, 'Copiar ID')),
    h('dt', {}, 'Subdominio'), h('dd', {}, copyable(t.slug, 'Copiar subdominio')),
    h('dt', {}, 'Correo del dueño'), h('dd', {}, t.owner_email || h('span', { class: 'muted' }, 'Sin registrar')),
    h('dt', {}, 'Zona horaria'), h('dd', {}, t.timezone || '—'),
    h('dt', {}, 'Célula'), h('dd', {}, t.cell),
    h('dt', {}, 'Alta'), h('dd', {}, fmtDateTime(t.created_at)),
    t.suspended_at ? [h('dt', {}, 'Suspendido desde'), h('dd', {}, fmtDateTime(t.suspended_at))] : null,
    t.deleted_at ? [h('dt', {}, 'Eliminado'), h('dd', {}, fmtDateTime(t.deleted_at))] : null)));
  const billing = card('Suscripción', 'Sincronizada con Stripe', h('div', { class: 'card-body' }, s ? h('dl', { class: 'props' },
    h('dt', {}, 'Estado'), h('dd', {}, badge(BILLING, s.status)),
    h('dt', {}, 'Plan facturado'), h('dd', {}, planBadge(s.plan)),
    h('dt', {}, 'Mensualidad de lista'), h('dd', {}, `${fmtMoney0(monthly(t.plan, t.branches))} + IVA${PLANS[t.plan]?.price?.negotiable ? ' (desde; precio de contrato)' : ''}`),
    h('dt', {}, 'Fin del periodo'), h('dd', {}, fmtDate(s.current_period_end)),
    h('dt', {}, 'Gracia hasta'), h('dd', {}, s.grace_until ? fmtDateTime(s.grace_until) : '—'),
    h('dt', {}, 'Cliente en Stripe'), h('dd', {}, Number(s.has_stripe_customer) ? badge({ y: ['Vinculado', 'ok'] }, 'y') : badge({ n: ['Sin vincular', 'muted'] }, 'n')),
    h('dt', {}, 'Actualizada'), h('dd', {}, fmtRelative(s.updated_at)))
    : empty('Sin suscripción', 'El cliente aún no tiene una suscripción registrada.')));
  return h('div', { class: 'grid cols-2b' }, info, billing);
}

function usageTab(u) {
  const L = u.limits || {};
  const meter = (label, used, max) => {
    const pct = max ? Math.min(100, (used * 100) / max) : 0;
    return h('div', { class: 'meter' },
      h('div', { class: 'meter-head' }, h('span', {}, label), h('strong', {}, max == null ? `${fmtNum(used)} · ilimitado` : `${fmtNum(used)} / ${fmtNum(max)}`)),
      h('div', { class: 'meter-track', role: 'progressbar', 'aria-label': label, 'aria-valuemin': 0, 'aria-valuemax': max ?? 0, 'aria-valuenow': used },
        h('div', { class: `meter-fill ${pct >= 100 ? 'danger' : pct >= 80 ? 'warn' : ''}`, style: { width: `${max == null ? 4 : pct}%` } })));
  };
  const lim = (label, v) => h('div', { class: 'limit' }, h('span', {}, label), h('strong', {}, v));
  const yes = b => (b ? 'Incluido' : 'No incluido');
  const counters = u.counters || [];
  return h('div', { class: 'grid' },
    h('div', { class: 'grid cols-2b' },
      card('Consumo actual', `Plan ${PLANS[u.plan]?.label || u.plan}`, h('div', { class: 'card-body meters' },
        meter('Usuarios activos', Number(u.active_users), L.max_users),
        meter('Mesas', Number(u.active_tables), L.max_active_tables),
        h('div', { class: 'meter-head' }, h('span', {}, 'Ventas cobradas (30 días)'), h('strong', {}, fmtNum(u.sales_last_30d))))),
      card('Límites del plan', null, h('div', { class: 'card-body limits' },
        lim('Sucursales', L.max_branches ?? 'Ilimitadas'),
        lim('Exportaciones al mes', L.max_exports_per_month ?? 'Ilimitadas'),
        lim('Solicitudes por segundo', `${fmtNum(L.rps)} (ráfaga ${fmtNum(L.burst)})`),
        lim('Asistencia facial', yes(L.facial_attendance)),
        lim('Agente offline', yes(L.offline_agent))))),
    card('Contadores mensuales', 'Medición para facturación por uso',
      counters.length ? h('div', { class: 'table-wrap' }, h('table', { class: 'data' },
        h('thead', {}, h('tr', {}, h('th', {}, 'Periodo'), h('th', {}, 'Métrica'), h('th', { class: 'num' }, 'Valor'))),
        h('tbody', {}, counters.map(c => h('tr', {}, h('td', {}, c.period), h('td', { class: 'mono' }, c.metric), h('td', { class: 'num' }, fmtNum(c.value)))))))
        : empty('Sin mediciones', 'Aún no hay contadores de uso para este cliente.')));
}

function flagsTab(t, data) {
  const current = Object.fromEntries((data.flags || []).map(f => [f.flag, Boolean(Number(f.enabled))]));
  const updated = Object.fromEntries((data.flags || []).map(f => [f.flag, f.updated_at]));
  const draft = { ...current };
  const known = data.known || Object.keys(FLAGS);
  const locked = ['DELETING', 'DELETED'].includes(t.status);
  const savebar = h('div', { class: 'savebar', hidden: true },
    h('span', {}, 'Tienes cambios sin guardar.'),
    h('div', { class: 'page-actions' },
      h('button', { class: 'btn btn-ghost', onclick: () => { Object.assign(draft, current); list.querySelectorAll('input').forEach(i => { i.checked = Boolean(current[i.name]); }); sync(); } }, 'Descartar'),
      h('button', { class: 'btn btn-primary', id: 'saveFlags', onclick: e => runBusy(e.currentTarget, async () => {
        const changed = Object.fromEntries(known.filter(k => Boolean(draft[k]) !== Boolean(current[k])).map(k => [k, Boolean(draft[k])]));
        await api(`/tenants/${t.tenant_id}/flags`, { method: 'PUT', body: { flags: changed } });
        Object.assign(current, changed);
        sync();
        toast('Funciones actualizadas');
      }) }, 'Guardar cambios')));
  const sync = () => { savebar.hidden = !known.some(k => Boolean(draft[k]) !== Boolean(current[k])); };
  const list = h('div', { class: 'flags' }, known.map(k => {
    const [label, desc] = FLAGS[k] || [k, ''];
    const input = h('input', { type: 'checkbox', name: k, id: `flag-${k}`, checked: Boolean(current[k]), disabled: locked, role: 'switch' });
    input.addEventListener('change', () => { draft[k] = input.checked; sync(); });
    return h('div', { class: 'flag' },
      h('div', { class: 'flag-text' }, h('strong', {}, h('label', { for: `flag-${k}` }, label)), h('code', {}, k), desc ? h('p', {}, desc) : null,
        updated[k] ? h('p', {}, `Modificada ${fmtRelative(updated[k])}`) : null),
      h('span', { class: 'switch' }, input, h('span', {})));
  }));
  return h('section', { class: 'card' },
    h('div', { class: 'card-head' }, h('div', {}, h('h3', {}, 'Funciones'), h('p', {}, 'Activa o desactiva módulos para este cliente. Algunas dependen además del plan.'))),
    list, savebar);
}

function auditTab(a) {
  const entries = a.entries || [];
  const integrity = a.chain_ok
    ? h('div', { class: 'integrity ok' }, icon('shield', 22), h('div', {}, h('strong', {}, 'Cadena de auditoría íntegra'), `${fmtNum(a.total)} registros verificados; ninguno fue alterado ni eliminado.`))
    : h('div', { class: 'integrity bad' }, icon('alert', 22), h('div', {}, h('strong', {}, 'Cadena de auditoría rota'), `La verificación falla en el registro #${a.first_broken_index}. Escala a seguridad.`));
  return h('div', {}, integrity, card('Bitácora del cliente', `Últimos ${fmtNum(entries.length)} de ${fmtNum(a.total)} registros`,
    entries.length ? h('div', { class: 'table-wrap' }, h('table', { class: 'data' },
      h('thead', {}, h('tr', {}, h('th', {}, 'Fecha'), h('th', {}, 'Acción'), h('th', {}, 'Entidad'), h('th', {}, 'Usuario'), h('th', {}, 'Detalle'))),
      h('tbody', {}, entries.map(e => h('tr', {},
        h('td', { title: fmtDateTime(e.created_at_raw) }, fmtDateTime(e.created_at_raw)),
        h('td', {}, h('span', { class: 'mono' }, e.action)),
        h('td', {}, e.entity ? `${e.entity}${e.entity_id ? ' #' + e.entity_id : ''}` : '—'),
        h('td', {}, e.actor_user_id ? `#${e.actor_user_id}` : 'Sistema'),
        h('td', {}, detailsCell(e.details)))))))
      : empty('Sin registros', 'Este cliente aún no tiene eventos auditados.')));
}

function detailsCell(d) {
  if (d === null || d === undefined || d === '') return '—';
  let obj = d;
  if (typeof d === 'string') { try { obj = JSON.parse(d); } catch { return d; } }
  if (typeof obj !== 'object' || !Object.keys(obj).length) return '—';
  return h('details', { class: 'json' }, h('summary', {}, `${Object.keys(obj).length} campo${Object.keys(obj).length === 1 ? '' : 's'}`), h('pre', {}, JSON.stringify(obj, null, 2)));
}

// ── Vista: actividad global ──────────────────────────────────────────────────────────────
async function activityView(view) {
  setCrumbs('Plataforma', 'Actividad');
  clear(view, h('div', { class: 'page-head' }, h('div', {}, h('h1', {}, 'Actividad'), h('p', {}, 'Últimas acciones de operadores de plataforma sobre los clientes.'))), skeleton(6));
  try {
    const [m] = await Promise.all([api('/tenants/metrics'), loadTenants()]);
    view.lastChild.replaceWith(card(null, null, timeline(m.recent_actions || [], true)));
  } catch (e) { view.lastChild.replaceWith(errorBox(e, () => activityView(view))); }
}

// ── Vista: cotizaciones de equipo (landing /equipo/) ─────────────────────────────────────
const QUOTE_STATUS = {
  NEW: ['Nueva', 'info'],
  CONTACTED: ['Contactado', 'warn'],
  WON: ['Ganada', 'ok'],
  LOST: ['Perdida', 'muted'],
};
const KIT_LABEL = { basico: 'Kit Básico', completo: 'Kit Completo', cadena: 'Kit Cadena', personalizado: 'Personalizado' };

async function quotesView(view) {
  setCrumbs('Plataforma', 'Cotizaciones');
  const filter = h('select', { class: 'select', id: 'qStatus', 'aria-label': 'Filtrar por estado' },
    h('option', { value: '' }, 'Todos los estados'),
    Object.entries(QUOTE_STATUS).map(([k, v]) => h('option', { value: k, selected: k === state.quoteFilter }, v[0])));
  const body = h('div', {}, skeleton(5));
  const counter = h('span', {});
  clear(view,
    h('div', { class: 'page-head' },
      h('div', {}, h('h1', {}, 'Cotizaciones de equipo'), h('p', {}, 'Solicitudes enviadas desde kitchenlink.site/equipo. Totales estimados con IVA (precios de referencia).'))),
    h('section', { class: 'card' },
      h('div', { class: 'toolbar' }, filter, h('div', { style: { flex: '1' } }),
        h('button', { class: 'icon-btn', title: 'Actualizar', 'aria-label': 'Actualizar', onclick: e => runBusy(e.currentTarget, load) }, icon('refresh', 16))),
      body,
      h('div', { class: 'table-foot' }, counter)));

  let all = [];
  const render = () => {
    const rows = all.filter(q => !state.quoteFilter || q.status === state.quoteFilter);
    counter.textContent = `${fmtNum(rows.length)} de ${fmtNum(all.length)} solicitudes`;
    if (!all.length) return clear(body, empty('Aún no hay solicitudes', 'Cuando alguien pida una cotización desde la landing aparecerá aquí.'));
    if (!rows.length) return clear(body, empty('Sin resultados', 'Ninguna solicitud tiene ese estado.'));
    clear(body, h('div', { class: 'table-wrap' }, h('table', { class: 'data', id: 'quotesTable' },
      h('thead', {}, h('tr', {}, ['Negocio', 'Estado', 'Paquete', 'Sucursales', 'Total estimado', 'Recibida'].map((c, i) =>
        h('th', { scope: 'col', class: i >= 3 && i <= 4 ? 'num' : '' }, c)))),
      h('tbody', {}, rows.map(q => h('tr', { class: 'clickable', dataset: { id: q.id }, onclick: () => quoteDialog(q, load) },
        h('td', {}, h('div', { class: 'cell-main' }, h('div', {}, h('strong', {}, q.business || '—'),
          h('span', {}, [q.name, q.email, q.city].filter(Boolean).join(' · '))))),
        h('td', {}, badge(QUOTE_STATUS, q.status)),
        h('td', {}, KIT_LABEL[q.kit] || q.kit || '—'),
        h('td', { class: 'num' }, fmtNum(q.config?.branches ?? 1)),
        h('td', { class: 'num' }, fmtMoney0(q.total_mxn || 0)),
        h('td', { title: fmtDateTime(q.created_at) }, fmtRelative(q.created_at))))))));
  };
  async function load() {
    try { all = (await api('/tenants/quotes/requests')).quotes || []; render(); }
    catch (e) { clear(body, errorBox(e, load)); }
  }
  filter.addEventListener('change', () => { state.quoteFilter = filter.value; render(); });
  await load();
}

function quoteDialog(q, after) {
  const c = q.config || {};
  const status = h('select', { class: 'select', id: 'qdStatus' },
    Object.entries(QUOTE_STATUS).map(([k, v]) => h('option', { value: k, selected: k === q.status }, v[0])));
  const note = h('textarea', { class: 'input', id: 'qdNote', maxlength: 500, placeholder: 'Ej. Se envió cotización formal por correo' });
  note.value = q.note || '';
  const kv = (k, v) => h('div', { class: 'kv' }, h('span', { class: 'muted' }, k), h('strong', {}, v || '—'));
  const mail = q.email ? h('a', { href: `mailto:${q.email}?subject=${encodeURIComponent('Cotización de equipo KitchenLink')}` }, q.email) : '—';
  modal({
    title: q.business || 'Cotización',
    subtitle: `${KIT_LABEL[q.kit] || q.kit || ''} · recibida ${fmtDateTime(q.created_at)}`,
    size: 'lg',
    body: [
      h('div', { class: 'kv-grid' },
        kv('Contacto', q.name), h('div', { class: 'kv' }, h('span', { class: 'muted' }, 'Correo'), h('strong', {}, mail)),
        kv('Teléfono', q.phone), kv('Ciudad', q.city),
        kv('Por sucursal', `${c.waiters ?? 0} meseros · ${c.kitchen ?? 0} cocina · ${c.bar ?? 0} barra · ${c.registers ?? 0} caja(s)`),
        kv('Sucursales', String(c.branches ?? 1))),
      q.comments ? h('p', { class: 'quote-comments' }, q.comments) : null,
      h('div', { class: 'table-wrap' }, h('table', { class: 'data' },
        h('thead', {}, h('tr', {}, h('th', {}, 'Pieza'), h('th', { class: 'num' }, 'Cant.'), h('th', { class: 'num' }, 'Unitario'), h('th', { class: 'num' }, 'Importe'))),
        h('tbody', {}, (q.lines || []).map(l => h('tr', {},
          h('td', {}, h('div', { class: 'cell-main' }, h('div', {}, h('strong', {}, l.name), h('span', {}, l.model)))),
          h('td', { class: 'num' }, fmtNum(l.qty)), h('td', { class: 'num' }, fmtMoney0(l.unit_mxn)), h('td', { class: 'num' }, fmtMoney0(l.total_mxn))))),
        h('tfoot', {}, h('tr', {}, h('th', { colspan: 3 }, `Total estimado con IVA (rango ${fmtMoney0(q.range_mxn?.[0] || 0)} – ${fmtMoney0(q.range_mxn?.[1] || 0)})`),
          h('th', { class: 'num' }, fmtMoney0(q.total_mxn || 0)))))),
      h('p', { class: 'muted' }, `Precios de referencia consultados el ${q.prices_checked_on || '—'}.`),
      field('Estado', status), field('Nota interna', note),
    ],
    actions: [
      { label: 'Cerrar', close: true },
      { label: 'Guardar', tone: 'primary', id: 'qdSave', onClick: async close => {
        await api(`/tenants/quotes/requests/${encodeURIComponent(q.id)}`, { method: 'PUT', body: { status: status.value, note: note.value.trim() } });
        close();
        toast('Cotización actualizada');
        await after();
      } },
    ],
  });
}

// ── Enrutador ────────────────────────────────────────────────────────────────────────────
function route() {
  const view = document.getElementById('view');
  if (!view) return;
  const hash = location.hash || '#/overview';
  const m = hash.match(/^#\/tenants\/([0-9a-f-]{36})(?:\/(\w+))?$/i);
  const section = m ? 'tenants' : (hash.split('/')[1] || 'overview');
  document.querySelectorAll('.nav a').forEach(a => a.classList.toggle('active', a.dataset.nav === section));
  window.scrollTo(0, 0);
  if (m && m[1] === PLATFORM_ID) { location.hash = '#/tenants'; return; }
  if (m) return tenantDetail(view, m[1].toLowerCase(), m[2]);
  if (section === 'tenants') return tenantsView(view);
  if (section === 'activity') return activityView(view);
  if (section === 'quotes') return quotesView(view);
  if (section !== 'overview') { location.hash = '#/overview'; return; }
  return overview(view);
}

function start() {
  shell();
  api('/tenants/metrics').then(m => applyCatalog(m.catalog)).catch(() => {});
  window.addEventListener('hashchange', route);
  route();
}

const params = new URLSearchParams(location.search);
if (isAdmin()) start();
else loginView(params.get('error') === 'session_expired' ? 'Tu sesión expiró. Vuelve a iniciar sesión.' : KL.auth.getUser() ? 'Esta cuenta no tiene acceso a la consola de plataforma.' : '');
