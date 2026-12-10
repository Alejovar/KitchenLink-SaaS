// Landing pública: menú, tabla de precios (catálogo del API con respaldo local) y toggle anual.
// Sin innerHTML con datos: todo el DOM dinámico se construye con createElement (CSP + XSS).

// Respaldo si el API no responde; la fuente de verdad es GET /v1/tenants/signup/plans
// (kl_core::Plan::price, ADR-0018).
const FALLBACK = {
  trial_days: 14,
  plans: [
    { plan: 'trial', price: { per_branch_mxn: 0, min_branches: 1, max_branches: 1, negotiable: false, annual_months_paid: 10 }, limits: { max_active_tables: 10, max_users: 5, max_branches: 1, facial_attendance: false, offline_agent: false } },
    { plan: 'starter', price: { per_branch_mxn: 699, min_branches: 1, max_branches: 1, negotiable: false, annual_months_paid: 10 }, limits: { max_active_tables: 30, max_users: 15, max_branches: 1, facial_attendance: false, offline_agent: false } },
    { plan: 'pro', price: { per_branch_mxn: 1499, min_branches: 1, max_branches: 3, negotiable: false, annual_months_paid: 10 }, limits: { max_active_tables: 100, max_users: 60, max_branches: 3, facial_attendance: true, offline_agent: true } },
    { plan: 'enterprise', price: { per_branch_mxn: 1199, min_branches: 4, max_branches: null, negotiable: true, annual_months_paid: 10 }, limits: { max_active_tables: null, max_users: null, max_branches: null, facial_attendance: true, offline_agent: true } },
  ],
};

const COPY = {
  trial: { name: 'Prueba', tagline: 'Conoce KitchenLink con tu propio equipo.', cta: 'Empezar gratis' },
  starter: { name: 'Esencial', tagline: 'Fondas, taquerías y cafeterías con una sucursal.', cta: 'Probar Esencial' },
  pro: { name: 'Pro', tagline: 'Restaurantes con servicio completo, hasta 3 sucursales.', cta: 'Probar Pro', featured: true },
  enterprise: { name: 'Cadena', tagline: 'Cadenas de 4 sucursales o más, con precio por volumen.', cta: 'Hablar con ventas' },
};

const SVG_NS = 'http://www.w3.org/2000/svg';
const money = (n) => new Intl.NumberFormat('es-MX', { style: 'currency', currency: 'MXN', maximumFractionDigits: 0 }).format(n);

function el(tag, attrs = {}, ...children) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === 'class') e.className = v;
    else if (k === 'text') e.textContent = v;
    else e.setAttribute(k, v);
  }
  for (const c of children) if (c != null) e.append(c);
  return e;
}

function tick(off) {
  const s = document.createElementNS(SVG_NS, 'svg');
  s.setAttribute('width', '16'); s.setAttribute('height', '16'); s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('fill', 'none'); s.setAttribute('stroke', 'currentColor'); s.setAttribute('stroke-width', '3');
  const p = document.createElementNS(SVG_NS, off ? 'line' : 'polyline');
  if (off) { p.setAttribute('x1', '6'); p.setAttribute('y1', '12'); p.setAttribute('x2', '18'); p.setAttribute('y2', '12'); }
  else p.setAttribute('points', '20 6 9 17 4 12');
  s.append(p);
  return s;
}

const limitText = (n, one, many, unlimited) => (n == null ? unlimited : `${n} ${n === 1 ? one : many}`);

function features(p, trialDays) {
  const l = p.limits;
  const out = [
    [true, limitText(l.max_active_tables, 'mesa activa', 'mesas activas', 'Mesas ilimitadas')],
    [true, limitText(l.max_users, 'usuario', 'usuarios', 'Usuarios ilimitados')],
    [true, l.max_branches == null ? 'Sucursales ilimitadas' : l.max_branches === 1 ? '1 sucursal' : `Hasta ${l.max_branches} sucursales`],
    [true, 'Comandas, cocina, barra y caja en tiempo real'],
    [true, 'Reportes, reservaciones e inventario'],
    [l.facial_attendance, 'Checador con reconocimiento facial'],
    [l.offline_agent, 'Agente local para operar sin internet'],
  ];
  if (p.plan === 'trial') out.unshift([true, `${trialDays} días gratis, sin tarjeta`]);
  if (p.plan === 'enterprise') out.push([true, 'Acompañamiento en la puesta en marcha']);
  return out;
}

// Implementación: pago único con el primer cobro (50 % menos con el plan anual). Cadena se cotiza.
const SETUP = { starter: 3500, pro: 6500 };

function setupNote(p, annual) {
  const fee = SETUP[p.plan];
  if (p.plan === 'trial') return null;
  if (!fee) return el('div', { class: 'setup' }, el('span', { class: 'setup-label', text: 'Implementación' }), el('b', { text: 'Se cotiza' }), el('small', { text: 'En sitio, según tus sucursales' }));
  const amount = annual ? fee / 2 : fee;
  return el('div', { class: 'setup' },
    el('span', { class: 'setup-label', text: 'Implementación · pago único' }),
    el('b', { text: `${money(amount)} + IVA` }),
    annual ? el('small', { class: 'setup-off', text: `50 % menos con el plan anual (antes ${money(fee)})` }) : null,
    p.plan === 'pro' ? el('small', { text: `+ ${money(2500)} por cada sucursal adicional` }) : null);
}

function priceBlock(p, annual) {
  const pr = p.price;
  const per = pr.per_branch_mxn;
  if (p.plan === 'trial') return [el('div', { class: 'price' }, el('b', { text: money(0) })), el('div', { class: 'price-note', text: 'Durante la prueba' })];
  const monthly = annual ? Math.round((per * pr.annual_months_paid) / 12) : per;
  const unit = pr.max_branches === 1 ? '/mes' : '/mes por sucursal';
  const prefix = pr.negotiable ? 'Desde ' : '';
  const note = annual
    ? `${money(per * pr.annual_months_paid)} al año${pr.max_branches === 1 ? '' : ' por sucursal'} + IVA`
    : pr.negotiable ? `A partir de ${pr.min_branches} sucursales + IVA` : 'Más IVA';
  return [
    el('div', { class: 'price' }, el('small', { text: prefix }), el('b', { text: money(monthly) }), el('small', { text: unit })),
    el('div', { class: 'price-note', text: note }),
  ];
}

function renderPlans(catalog, annual) {
  const root = document.getElementById('plans');
  if (!root) return;
  root.replaceChildren();
  for (const p of catalog.plans) {
    const c = COPY[p.plan];
    if (!c) continue;
    const href = p.plan === 'enterprise' ? 'mailto:ventas@kitchenlink.site?subject=Plan%20Cadena' : `/registro/?plan=${p.plan}`;
    const card = el('article', { class: `plan${c.featured ? ' featured' : ''}` },
      c.featured ? el('span', { class: 'badge', text: 'El más elegido' }) : null,
      el('h3', { text: c.name }),
      el('p', { class: 'tagline', text: c.tagline }),
      ...priceBlock(p, annual),
      setupNote(p, annual),
      el('ul', {}, ...features(p, catalog.trial_days).map(([on, t]) => el('li', { class: on ? '' : 'off' }, tick(!on), el('span', { text: t })))),
      el('a', { class: `btn ${c.featured ? 'btn-primary' : 'btn-ghost'} btn-block`, href, text: c.cta }),
    );
    root.append(card);
  }
}

async function loadCatalog() {
  try {
    const r = await fetch('/v1/tenants/signup/plans', { headers: { accept: 'application/json' } });
    if (!r.ok) throw new Error(String(r.status));
    const j = await r.json();
    if (!Array.isArray(j.plans) || j.plans.length === 0) throw new Error('catálogo vacío');
    return j;
  } catch {
    return FALLBACK;
  }
}

function initNav() {
  const nav = document.getElementById('nav');
  const toggle = document.getElementById('navToggle');
  const onScroll = () => nav.classList.toggle('scrolled', window.scrollY > 8);
  window.addEventListener('scroll', onScroll, { passive: true });
  onScroll();
  toggle?.addEventListener('click', () => {
    const open = nav.classList.toggle('open');
    toggle.setAttribute('aria-expanded', String(open));
  });
  nav.querySelectorAll('.nav-links a').forEach((a) => a.addEventListener('click', () => nav.classList.remove('open')));
}

document.addEventListener('DOMContentLoaded', async () => {
  initNav();
  const y = document.getElementById('year');
  if (y) y.textContent = String(new Date().getFullYear());
  let annual = false;
  let catalog = FALLBACK;
  renderPlans(catalog, annual);
  document.querySelectorAll('[data-billing]').forEach((b) => b.addEventListener('click', () => {
    annual = b.dataset.billing === 'annual';
    document.querySelectorAll('[data-billing]').forEach((x) => {
      const on = x === b;
      x.classList.toggle('on', on);
      x.setAttribute('aria-pressed', String(on));
    });
    renderPlans(catalog, annual);
  }));
  catalog = await loadCatalog();
  renderPlans(catalog, annual);
});
