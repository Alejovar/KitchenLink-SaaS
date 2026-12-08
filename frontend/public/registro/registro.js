// Registro público (prueba gratis). Flujo: validar → POST /v1/tenants/signup → sondear
// /v1/tenants/signup/status hasta ACTIVE → enlace a https://<slug>.<dominio>/login.php.
const $ = (id) => document.getElementById(id);
const RESERVED = new Set(['www', 'api', 'admin', 'platform', 'ws', 'app', 'static', 'docs', 'status', 'mail', 'auth']);

/** "La Fonda de Rosa" → "la-fonda-de-rosa" (sin acentos ni símbolos). */
export function slugify(s) {
  return s.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase()
    .replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40).replace(/-+$/g, '');
}

export function validSlug(s) {
  return /^[a-z0-9](?:[a-z0-9-]{1,38})[a-z0-9]$/.test(s) && !RESERVED.has(s);
}

/** Dominio base: kitchenlink.site si estamos en el apex o en www.* */
function baseDomain() {
  const h = location.hostname;
  return h.startsWith('www.') ? h.slice(4) : h.split('.').length === 2 ? h : h.split('.').slice(1).join('.');
}

function hint(text, kind = '') {
  const h = $('slugHint');
  h.textContent = text;
  h.className = `hint${kind ? ` ${kind}` : ''}`;
}

function showError(msg) {
  const e = $('formError');
  e.textContent = msg;
  e.hidden = !msg;
  if (msg) e.scrollIntoView({ block: 'center', behavior: 'smooth' });
}

let slugTouched = false;
let checkSeq = 0;
let slugOk = false;

async function checkSlug() {
  const s = $('slug').value.trim();
  slugOk = false;
  $('slug').classList.remove('bad');
  if (!s) return hint('Solo minúsculas, números y guiones (3 a 40).');
  if (!validSlug(s)) {
    $('slug').classList.add('bad');
    return hint(RESERVED.has(s) ? 'Esa dirección está reservada.' : 'Usa de 3 a 40 minúsculas, números o guiones (sin empezar ni terminar en guion).', 'bad');
  }
  const seq = ++checkSeq;
  hint('Comprobando disponibilidad…');
  try {
    const r = await fetch(`/v1/tenants/signup/check?slug=${encodeURIComponent(s)}`);
    const j = await r.json();
    if (seq !== checkSeq) return;
    if (j.available) { slugOk = true; hint(`✓ ${s}.${baseDomain()} está disponible`, 'ok'); }
    else { $('slug').classList.add('bad'); hint('Esa dirección ya está en uso. Prueba otra.', 'bad'); }
  } catch {
    if (seq === checkSeq) { slugOk = true; hint('No pudimos comprobarla ahora; la verificaremos al crear.'); }
  }
}

function debounce(fn, ms) {
  let t;
  return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
}

const ERRORS = {
  SLUG_TAKEN: 'Esa dirección ya está en uso. Elige otra.',
  TOO_MANY_REQUESTS: 'Se hicieron demasiados registros desde tu red. Intenta de nuevo en una hora.',
};

async function waitReady(slug) {
  const started = Date.now();
  const texts = ['Creando mesas, categorías del menú y tu usuario de gerente…', 'Registrando tu dirección…', 'Casi listo…'];
  let i = 0;
  while (Date.now() - started < 120000) {
    await new Promise((ok) => setTimeout(ok, 2500));
    $('progressText').textContent = texts[Math.min(i++, texts.length - 1)];
    try {
      const r = await fetch(`/v1/tenants/signup/status?slug=${encodeURIComponent(slug)}`, { cache: 'no-store' });
      const j = await r.json();
      if (j.status === 'ACTIVE') return true;
    } catch { /* reintenta */ }
  }
  return false;
}

async function submit(ev) {
  ev.preventDefault();
  showError('');
  const f = ev.target;
  const data = {
    restaurant_name: $('restaurant').value.trim(),
    slug: $('slug').value.trim(),
    owner_name: $('owner').value.trim(),
    email: $('email').value.trim(),
    password: $('password').value,
    plan_interest: f.querySelector('input[name=plan_interest]:checked')?.value || 'pro',
    accept_terms: $('terms').checked,
    website: $('website').value,
  };
  if (!data.restaurant_name) return showError('Escribe el nombre de tu restaurante.');
  if (!validSlug(data.slug)) return showError('Revisa la dirección de tu restaurante.');
  if (!data.owner_name) return showError('Escribe tu nombre.');
  if (!$('email').checkValidity() || !data.email) return showError('Escribe un correo válido.');
  if (data.password.length < 8) return showError('La contraseña debe tener al menos 8 caracteres.');
  if (!data.accept_terms) return showError('Debes aceptar los términos y el aviso de privacidad.');
  if (!slugOk) { await checkSlug(); if (!slugOk) return showError('Esa dirección no está disponible.'); }

  const btn = $('submitBtn');
  btn.disabled = true;
  btn.textContent = 'Creando…';
  try {
    const r = await fetch('/v1/tenants/signup', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(data),
    });
    const j = await r.json().catch(() => ({}));
    if (r.status !== 202) {
      showError(ERRORS[j.code] || (r.status === 429 ? ERRORS.TOO_MANY_REQUESTS : j.message) || 'No pudimos crear tu restaurante. Intenta de nuevo.');
      if (j.code === 'SLUG_TAKEN') { slugOk = false; checkSlug(); }
      return;
    }
    $('password').value = '';
    f.hidden = true;
    $('progress').hidden = false;
    const ok = await waitReady(j.slug);
    const url = `https://${j.slug}.${baseDomain()}/login.php`;
    $('progress').hidden = true;
    $('ready').hidden = false;
    $('readyUrl').textContent = `${j.slug}.${baseDomain()}`;
    $('readyLink').href = url;
    if (!ok) $('ready').querySelector('h2').textContent = 'Tu restaurante se está terminando de preparar';
  } catch {
    showError('Sin conexión. Revisa tu internet e intenta de nuevo.');
  } finally {
    btn.disabled = false;
    btn.textContent = 'Crear mi restaurante';
  }
}

document.addEventListener('DOMContentLoaded', () => {
  const plan = new URLSearchParams(location.search).get('plan');
  const radio = { starter: 'pStarter', pro: 'pPro', enterprise: 'pEnt' }[plan];
  if (radio) $(radio).checked = true;
  const debounced = debounce(checkSlug, 400);
  $('restaurant').addEventListener('input', () => {
    if (!slugTouched) { $('slug').value = slugify($('restaurant').value); debounced(); }
  });
  $('slug').addEventListener('input', () => {
    slugTouched = true;
    const v = $('slug').value.toLowerCase().replace(/[^a-z0-9-]/g, '');
    if (v !== $('slug').value) $('slug').value = v;
    debounced();
  });
  $('signupForm').addEventListener('submit', submit);
});
