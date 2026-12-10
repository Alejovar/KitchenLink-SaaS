// Suscripción del gerente: muestra el plan actual y abre Stripe Checkout o el portal de cliente.
(function () {
  const PLANS = [
    { id: 'starter', name: 'Esencial', who: 'Un restaurante con una sucursal.', monthly: 699, min: 1, max: 1, setup: 3500, setupBranch: 0,
      features: ['Comandas, cocina, barra y caja', 'Hasta 15 usuarios', 'Reportes básicos'] },
    { id: 'pro', name: 'Pro', who: 'De 1 a 3 sucursales.', monthly: 1499, min: 1, max: 3, setup: 6500, setupBranch: 2500,
      features: ['Todo lo de Esencial', 'Hasta 60 usuarios', 'Checador con reconocimiento facial', 'Modo sin internet'] },
    { id: 'enterprise', name: 'Cadena', who: '4 sucursales o más, con precio por volumen.', monthly: 1199, min: 4, max: null, setup: null, setupBranch: 0,
      features: ['Todo lo de Pro', 'Usuarios y mesas sin límite', 'Exportaciones sin límite'] },
  ];
  const NAMES = { trial: 'Prueba gratuita', starter: 'Esencial', pro: 'Pro', enterprise: 'Cadena' };
  const STATUS = { ACTIVE: 'Activa', GRACE: 'Pago pendiente', SUSPENDED: 'Suspendida', TRIAL: 'Prueba' };
  const mxn = n => '$' + n.toLocaleString('es-MX');
  const $ = id => document.getElementById(id);
  let interval = 'monthly';
  let state = null;

  function notice(text, kind) {
    const el = $('billingNotice');
    el.textContent = text; el.className = 'bill-notice ' + (kind || ''); el.hidden = !text;
  }

  async function call(method, path, body) {
    const res = await fetch(path, { method, headers: { 'Content-Type': 'application/json' }, body: body ? JSON.stringify(body) : undefined });
    const data = await res.json().catch(() => ({}));
    if (!res.ok || data.success === false) throw new Error(data.message || 'No se pudo completar la operación.');
    return data;
  }

  // Solo se sigue una URL de Stripe: nunca una dirección arbitraria que venga en la respuesta.
  function goStripe(url) {
    const u = new URL(url);
    if (u.protocol !== 'https:' || !/^(checkout|billing)\.stripe\.com$/.test(u.hostname)) throw new Error('Respuesta de pago no válida.');
    location.assign(u.href);
  }

  function render() {
    const branches = state?.branches || 1;
    const current = state?.plan;
    // Solo cuenta como pagada si existe en Stripe (las altas manuales o de la demo no bloquean el pago).
    const subActive = Boolean(Number(state?.subscription?.has_stripe_subscription)) && ['active', 'trialing', 'past_due'].includes(state?.subscription?.status);
    const box = $('plans');
    box.replaceChildren(...PLANS.map(p => {
      const qty = Math.max(branches, p.min);
      const unit = interval === 'annual' ? p.monthly * 10 : p.monthly;
      const card = document.createElement('article');
      card.className = 'bill-card' + (subActive && current === p.id ? ' current' : '');
      const h = document.createElement('h3'); h.textContent = p.name;
      const who = document.createElement('p'); who.className = 'who'; who.textContent = p.who;
      const price = document.createElement('div'); price.className = 'bill-price';
      price.textContent = mxn(unit);
      const per = document.createElement('small'); per.textContent = interval === 'annual' ? 'por sucursal al año + IVA' : 'por sucursal al mes + IVA';
      price.append(per);
      const total = document.createElement('p'); total.className = 'bill-total';
      total.textContent = `${qty} ${qty === 1 ? 'sucursal' : 'sucursales'}: ${mxn(unit * qty)} + IVA` + (interval === 'annual' ? ` (equivale a ${mxn(Math.round(unit * qty / 12))} al mes)` : '');
      const setup = setupLine(p, qty);
      const ul = document.createElement('ul');
      p.features.forEach(f => { const li = document.createElement('li'); li.textContent = f; ul.append(li); });
      const btn = document.createElement('button'); btn.type = 'button'; btn.className = 'bill-btn';
      const why = document.createElement('p'); why.className = 'bill-why';
      let blocked = '';
      if (!state?.configured || !(state?.available || []).includes(`${p.id}_${interval}`)) blocked = 'El cobro en línea aún no está disponible.';
      else if (p.max && branches > p.max) blocked = `Tienes ${branches} sucursales; este plan admite hasta ${p.max}.`;
      else if (subActive) blocked = current === p.id ? 'Es tu plan actual.' : 'Para cambiar de plan usa «Administrar pago».';
      btn.textContent = subActive && current === p.id ? 'Plan actual' : `Elegir ${p.name}`;
      btn.disabled = Boolean(blocked);
      why.textContent = blocked;
      btn.addEventListener('click', async () => {
        btn.disabled = true; btn.textContent = 'Abriendo Stripe…';
        try { goStripe((await call('POST', '/v1/billing/checkout', { plan: p.id, interval })).url); }
        catch (e) { notice(e.message, 'error'); btn.disabled = false; btn.textContent = `Elegir ${p.name}`; }
      });
      card.append(h, who, price, total, ...setup, ul, btn, why);
      return card;
    }), customCard(branches, current, subActive));
  }

  // Implementación: pago único con el primer cobro, solo para restaurantes que nunca han pagado.
  function setupLine(p, qty) {
    if (!state?.setup_applies) return [];
    const el = document.createElement('p'); el.className = 'bill-setup';
    if (p.setup == null) { el.textContent = 'Implementación: se acuerda con ventas.'; return [el]; }
    const half = interval === 'annual' && state.setup_annual_discount;
    const base = p.setup * (half ? 0.5 : 1);
    const extra = p.setupBranch * Math.max(0, qty - 1);
    el.textContent = `+ Implementación, pago único: ${mxn(base + extra)} + IVA`;
    if (half) { const s = document.createElement('span'); s.textContent = ` (50 % de descuento por plan anual)`; el.append(s); }
    const info = document.createElement('small');
    info.textContent = 'Configuración, carga del menú, usuarios y capacitación' + (p.setupBranch ? `; ${mxn(p.setupBranch)} por cada sucursal adicional.` : '.');
    el.append(info);
    return [el];
  }

  // Plan personalizado: se negocia con ventas y se da de alta en Stripe con metadata kl_plan.
  function customCard(branches, current, subActive) {
    const card = document.createElement('article');
    card.className = 'bill-card bill-custom';
    const h = document.createElement('h3'); h.textContent = 'Personalizado';
    const who = document.createElement('p'); who.className = 'who'; who.textContent = 'Más de 10 sucursales o necesidades especiales.';
    const price = document.createElement('div'); price.className = 'bill-price'; price.textContent = 'A la medida';
    const total = document.createElement('p'); total.className = 'bill-total'; total.textContent = 'Precio por sucursal según volumen y plazo.';
    const ul = document.createElement('ul');
    ['Todo lo de Cadena', 'Precio negociado y facturación anual o por transferencia', 'Instalación y capacitación en sitio', 'Acompañamiento de un responsable de cuenta']
      .forEach(f => { const li = document.createElement('li'); li.textContent = f; ul.append(li); });
    const a = document.createElement('a'); a.className = 'bill-btn bill-btn-ghost';
    const subject = 'Plan personalizado KitchenLink';
    const body = `Hola, me interesa un plan personalizado.\n\nRestaurante: ${location.hostname.split('.')[0]}\nSucursales activas: ${branches}\nPlan actual: ${NAMES[current] || current || '—'}${subActive ? ' (activo)' : ''}\n\n¿Cuántas sucursales planean tener y qué necesitan?\n`;
    a.href = `mailto:ventas@kitchenlink.site?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(body)}`;
    a.textContent = 'Hablar con ventas';
    const why = document.createElement('p'); why.className = 'bill-why'; why.textContent = 'Te respondemos en un día hábil.';
    card.append(h, who, price, total, ul, a, why);
    return card;
  }

  async function load() {
    try {
      state = await call('GET', '/v1/billing/subscription');
      const tenantStatus = state.subscription?.status === 'past_due' ? 'GRACE' : (state.subscription?.status === 'canceled' ? 'SUSPENDED' : (state.subscription ? 'ACTIVE' : 'TRIAL'));
      $('currentPlan').textContent = NAMES[state.plan] || state.plan;
      const badge = $('currentStatus'); badge.textContent = STATUS[tenantStatus]; badge.className = 'bill-badge ' + tenantStatus;
      $('branchCount').textContent = state.branches;
      const end = state.subscription?.current_period_end;
      $('periodEnd').textContent = end ? new Date(end.replace(' ', 'T') + 'Z').toLocaleDateString('es-MX', { dateStyle: 'long' }) : '—';
      $('portalBtn').hidden = !Number(state.subscription?.has_payment);
      if (state.subscription?.status === 'past_due' && state.subscription.grace_until)
        notice(`No pudimos cobrar tu suscripción. Actualiza tu método de pago antes del ${new Date(state.subscription.grace_until.replace(' ', 'T') + 'Z').toLocaleDateString('es-MX', { dateStyle: 'long' })} para evitar la suspensión.`, 'warn');
    } catch (e) { notice(e.message, 'error'); }
    render();
  }

  document.querySelectorAll('.bill-toggle button').forEach(b => b.addEventListener('click', () => {
    interval = b.dataset.interval;
    document.querySelectorAll('.bill-toggle button').forEach(x => { x.classList.toggle('active', x === b); x.setAttribute('aria-checked', String(x === b)); });
    render();
  }));
  $('portalBtn').addEventListener('click', async () => {
    try { goStripe((await call('POST', '/v1/billing/portal')).url); } catch (e) { notice(e.message, 'error'); }
  });

  const q = new URLSearchParams(location.search).get('billing');
  if (q === 'ok') notice('¡Listo! Stripe confirmó tu pago; tu plan se actualiza en unos segundos.', 'ok');
  if (q === 'cancel') notice('Cancelaste el pago; no se hizo ningún cargo.', '');
  if (q) history.replaceState(null, '', location.pathname);
  if (q === 'ok') setTimeout(load, 4000);
  document.addEventListener('DOMContentLoaded', load);
  if (document.readyState !== 'loading') load();
})();
