// Cotizador de equipo. Catálogo: GET /v1/tenants/quotes/catalog (fuente de verdad en
// services/tenants/src/quotes.rs). El total de aquí es solo para mostrar: el servidor lo recalcula.
const $ = (id) => document.getElementById(id);
const money = (n) => new Intl.NumberFormat('es-MX', { style: 'currency', currency: 'MXN', maximumFractionDigits: 0 }).format(n);
const LIMITS = { waiters: [0, 50], kitchen: [0, 10], bar: [0, 10], registers: [0, 10], branches: [1, 50] };

let catalog = null;
let kit = 'personalizado';
const config = { waiters: 2, kitchen: 1, bar: 0, registers: 1, printer: 'basic', cash_drawer: true, branches: 1 };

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

/** Misma traducción que `quotes::lines` en el servidor. */
export function lines(c, items) {
  const byId = Object.fromEntries(items.map((i) => [i.id, i]));
  const station = c.kitchen + c.bar + c.registers;
  const perBranch = [
    ['tablet_waiter', c.waiters],
    ['tablet_station', station],
    ['wall_mount', c.kitchen + c.bar],
    ['counter_stand', c.registers],
    [c.printer === 'pro' ? 'printer_pro' : 'printer_basic', c.registers],
    ['cash_drawer', c.cash_drawer ? c.registers : 0],
  ];
  return perBranch.filter(([, q]) => q > 0).map(([id, q]) => {
    const it = byId[id];
    const qty = q * c.branches;
    return { item: id, name: it.name, model: it.model, qty, unit: it.price_mxn, total: it.price_mxn * qty, lo: it.range_mxn[0] * qty, hi: it.range_mxn[1] * qty };
  });
}

function renderSummary() {
  if (!catalog) return;
  const ls = lines(config, catalog.items);
  const list = $('lines');
  list.replaceChildren(...ls.map((l) => el('li', {},
    el('span', {}, el('b', { text: `${l.qty} × ${l.name}` }), el('small', { text: l.model })),
    el('span', { text: money(l.total) }))));
  if (!ls.length) list.append(el('li', { class: 'muted', text: 'Agrega al menos un equipo.' }));
  const total = ls.reduce((a, l) => a + l.total, 0);
  const lo = ls.reduce((a, l) => a + l.lo, 0);
  const hi = ls.reduce((a, l) => a + l.hi, 0);
  $('total').textContent = money(total);
  $('range').textContent = ls.length ? `Rango observado en tiendas: ${money(lo)} – ${money(hi)} (IVA incluido)` : '';
  const kitName = catalog.kits.find((k) => k.id === kit)?.name;
  $('quoteSummaryHint').textContent = ls.length
    ? `Se enviará: ${kitName ? `paquete ${kitName}` : 'equipo personalizado'} · ${config.branches} sucursal${config.branches === 1 ? '' : 'es'} · estimado ${money(total)}.`
    : '';
}

function syncInputs() {
  for (const k of Object.keys(LIMITS)) $(k).textContent = String(config[k]);
  $(config.printer === 'pro' ? 'prPro' : 'prBasic').checked = true;
  $('cashDrawer').checked = config.cash_drawer;
  document.querySelectorAll('.stepper').forEach((s) => {
    const [min, max] = LIMITS[s.dataset.field];
    const v = config[s.dataset.field];
    s.querySelector('[data-d="-1"]').disabled = v <= min;
    s.querySelector('[data-d="1"]').disabled = v >= max;
  });
  document.querySelectorAll('[data-kit]').forEach((b) => b.closest('.plan').classList.toggle('featured', b.dataset.kit === kit));
  renderSummary();
}

function renderKits() {
  const root = $('kitCards');
  root.replaceChildren();
  for (const k of catalog.kits) {
    const c = k.config;
    const bullets = [
      `${c.waiters} tablets para meseros`,
      `${c.kitchen} pantalla${c.kitchen === 1 ? '' : 's'} de cocina${c.bar ? ` y ${c.bar} de barra` : ''}`,
      `${c.registers} caja con impresora ${c.printer === 'pro' ? 'de alto volumen' : 'estándar'}${c.cash_drawer ? ' y cajón' : ''}`,
    ];
    if (c.branches > 1) bullets.push(`Ejemplo con ${c.branches} sucursales`);
    root.append(el('article', { class: 'plan' },
      el('h3', { text: `Kit ${k.name}` }),
      el('p', { class: 'tagline', text: k.tagline }),
      el('div', { class: 'price' }, el('small', { text: 'aprox. ' }), el('b', { text: money(k.total_mxn) })),
      el('div', { class: 'price-note', text: `IVA incluido${c.branches > 1 ? ` · ${c.branches} sucursales` : ''}` }),
      el('ul', {}, ...bullets.map((t) => el('li', {}, el('span', { text: t })))),
      el('button', { class: 'btn btn-ghost btn-block', type: 'button', 'data-kit': k.id, text: 'Cotizar este paquete' }),
    ));
  }
  root.querySelectorAll('[data-kit]').forEach((b) => b.addEventListener('click', () => {
    const k = catalog.kits.find((x) => x.id === b.dataset.kit);
    Object.assign(config, k.config);
    kit = k.id;
    syncInputs();
    $('cotizador').scrollIntoView({ behavior: 'smooth' });
  }));
}

function custom() { kit = 'personalizado'; syncInputs(); }

function showError(msg) {
  const e = $('formError');
  e.textContent = msg;
  e.hidden = !msg;
  if (msg) e.scrollIntoView({ block: 'center', behavior: 'smooth' });
}

async function submit(ev) {
  ev.preventDefault();
  showError('');
  const body = {
    name: $('qName').value.trim(),
    business: $('qBusiness').value.trim(),
    email: $('qEmail').value.trim(),
    phone: $('qPhone').value.trim(),
    city: $('qCity').value.trim(),
    comments: $('qComments').value.trim(),
    accept_privacy: $('qPrivacy').checked,
    website: $('qWebsite').value,
    kit,
    config: { ...config },
  };
  if (!body.name || !body.business) return showError('Escribe tu nombre y el de tu negocio.');
  if (!body.email || !$('qEmail').checkValidity()) return showError('Escribe un correo válido.');
  if (config.waiters + config.kitchen + config.bar + config.registers === 0) return showError('Agrega al menos un equipo en el cotizador.');
  if (!body.accept_privacy) return showError('Debes aceptar el aviso de privacidad.');
  const btn = $('quoteSubmit');
  btn.disabled = true;
  btn.textContent = 'Enviando…';
  try {
    const r = await fetch('/v1/tenants/quotes/requests', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    const j = await r.json().catch(() => ({}));
    if (r.status !== 201) {
      return showError(r.status === 429 ? 'Recibimos varias solicitudes desde tu red. Intenta de nuevo en una hora.' : j.message || 'No pudimos enviar tu solicitud. Intenta de nuevo.');
    }
    $('quoteForm').hidden = true;
    $('quoteDone').hidden = false;
    $('doneText').textContent = `Estimado: ${money(j.total_mxn)} con IVA. Te escribiremos a ${body.email} con la cotización formal.`;
  } catch {
    showError('Sin conexión. Revisa tu internet e intenta de nuevo.');
  } finally {
    btn.disabled = false;
    btn.textContent = 'Solicitar cotización';
  }
}

document.addEventListener('DOMContentLoaded', async () => {
  $('year').textContent = String(new Date().getFullYear());
  const nav = $('nav');
  $('navToggle').addEventListener('click', () => $('navToggle').setAttribute('aria-expanded', String(nav.classList.toggle('open'))));
  document.querySelectorAll('.stepper button').forEach((b) => b.addEventListener('click', () => {
    const f = b.closest('.stepper').dataset.field;
    const [min, max] = LIMITS[f];
    config[f] = Math.min(max, Math.max(min, config[f] + Number(b.dataset.d)));
    custom();
  }));
  document.querySelectorAll('input[name=printer]').forEach((r) => r.addEventListener('change', () => { config.printer = r.value; custom(); }));
  $('cashDrawer').addEventListener('change', () => { config.cash_drawer = $('cashDrawer').checked; custom(); });
  $('quoteForm').addEventListener('submit', submit);
  try {
    const r = await fetch('/v1/tenants/quotes/catalog');
    if (!r.ok) throw new Error(String(r.status));
    catalog = await r.json();
    const kitParam = new URLSearchParams(location.search).get('kit');
    const k = catalog.kits.find((x) => x.id === kitParam);
    if (k) { Object.assign(config, k.config); kit = k.id; }
    renderKits();
    const [y, m, d] = catalog.checked_on.split('-');
    $('priceNote').textContent = `${catalog.note} Consulta: ${d}/${m}/${y}. Fuentes: ${[...new Set(catalog.items.flatMap((i) => i.sources))].join(', ')}.`;
    syncInputs();
  } catch {
    $('kitsError').hidden = false;
    $('quoteSubmit').disabled = true;
  }
});
