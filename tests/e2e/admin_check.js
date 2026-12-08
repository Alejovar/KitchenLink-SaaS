// Prueba de extremo a extremo de la consola de plataforma (/admin/) contra kl-devserver.
// Recorre: login → resumen → clientes (búsqueda) → alta (con nombre malicioso) → ficha y pestañas →
// cambio de plan → funciones → suspender/reactivar → exportar → baja con confirmación por slug.
// Falla ante errores de consola, violaciones de CSP o HTML inyectado.
// Uso: CHROME=<chrome-headless-shell> [SHOTS=dir] node tests/e2e/admin_check.js
const { chromium } = require('playwright');
const BASE = process.env.BASE || 'http://127.0.0.1:3000';
const SHOTS = process.env.SHOTS;
const XSS = '<img src=x data-xss=1 onerror="window.__xss=1">';

(async () => {
  const browser = await chromium.launch(process.env.CHROME ? { executablePath: process.env.CHROME } : {});
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = [];
  page.on('console', m => { if (m.type() === 'error' || /Content Security Policy/i.test(m.text())) errors.push(m.text().slice(0, 200)); });
  page.on('pageerror', e => errors.push('pageerror: ' + e.message));
  page.on('dialog', d => { errors.push('dialog nativo: ' + d.message()); d.dismiss(); });
  const ok = msg => console.log('✓', msg);
  const shot = async name => { if (SHOTS) await page.screenshot({ path: `${SHOTS}/${name}.png`, fullPage: true }); };
  const slug = `fonda-${Date.now() % 1e6}`;

  await page.goto(BASE + '/admin');
  await page.waitForSelector('#loginForm');
  if (!page.url().endsWith('/admin/')) throw new Error('/admin no redirige a /admin/');
  ok('/admin redirige y muestra el acceso');
  await shot('01-login');

  await page.fill('#username', 'ops');
  await page.fill('#password', 'mala');
  await page.click('#loginForm button[type=submit]');
  await page.waitForSelector('.alert-danger:not([hidden])');
  ok('credenciales incorrectas muestran error');
  errors.length = 0; // el 401 del intento fallido es esperado
  await page.fill('#password', process.env.KL_E2E_PASSWORD || 'test1234');
  await page.click('#loginForm button[type=submit]');
  await page.waitForSelector('.kpis .kpi-value');
  const kpi = await page.locator('.kpis .kpi-value').first().textContent();
  if (Number(kpi) < 2) throw new Error('KPI de clientes inesperado: ' + kpi);
  ok(`resumen con KPIs (clientes: ${kpi})`);
  await page.waitForSelector('svg.chart');
  await shot('02-resumen');

  await page.click('a[href="#/tenants"]');
  await page.waitForSelector('#tenantsTable tbody tr');
  const slugs = await page.locator('#tenantsTable tbody tr').evaluateAll(rows => rows.map(r => r.dataset.slug));
  if (!slugs.includes('demo') || !slugs.includes('otro')) throw new Error('faltan clientes: ' + slugs);
  if (slugs.includes('platform')) throw new Error('el tenant de plataforma aparece en la lista');
  ok(`lista de clientes (${slugs.length}), sin el tenant de plataforma`);
  await page.fill('#search', 'otro');
  await page.waitForFunction(() => document.querySelectorAll('#tenantsTable tbody tr').length === 1);
  ok('búsqueda filtra');
  await page.fill('#search', '');
  await shot('03-clientes');

  await page.click('#newTenant');
  await page.fill('#ntName', `Fonda Doña Toña ${XSS}`);
  await page.fill('#ntSlug', slug);
  await page.check('input[name="ntPlan"][value="starter"]', { force: true });
  await page.fill('#ntEmail', 'duena@fonda.mx');
  await shot('04-alta');
  await page.click('#ntSubmit');
  await page.waitForSelector(`#tenantsTable tbody tr[data-slug="${slug}"]`);
  ok('alta de cliente (nombre con HTML malicioso)');

  await page.click(`#tenantsTable tbody tr[data-slug="${slug}"]`);
  await page.waitForSelector('.hero h1');
  const heroName = await page.locator('.hero h1').textContent();
  if (!heroName.includes('<img')) throw new Error('el nombre no se mostró como texto');
  ok('ficha muestra el nombre como texto plano');
  await page.waitForSelector('dl.props');
  await shot('05-ficha');

  await page.click('#tab-usage');
  await page.waitForSelector('.meter');
  ok('pestaña de uso');
  await shot('06-uso');

  await page.click('#actPlan');
  await page.check('input[name="cpPlan"][value="pro"]', { force: true });
  await page.click('#cpSubmit');
  await page.waitForFunction(() => document.querySelector('.hero .plan')?.textContent === 'Pro');
  ok('cambio de plan a Pro');

  await page.click('#tab-flags');
  await page.waitForSelector('#flag-realtime_ws');
  await page.click('.flag:has(#flag-realtime_ws) .switch');
  await page.waitForSelector('.savebar:not([hidden])');
  await page.click('#saveFlags');
  await page.waitForSelector('.savebar[hidden]', { state: 'attached' });
  ok('funciones guardadas');
  await shot('07-funciones');

  await page.click('#actSuspend');
  await page.click('#spSubmit');
  await page.waitForSelector('#spReason[aria-invalid="true"]');
  await page.fill('#spReason', 'Prueba automatizada de suspensión');
  await page.click('#spSubmit');
  await page.waitForSelector('#actReactivate');
  ok('suspender (motivo obligatorio)');
  await page.click('#actReactivate');
  await page.click('#raSubmit');
  await page.waitForSelector('#actSuspend');
  ok('reactivar');

  await page.click('#tab-audit');
  await page.waitForSelector('.integrity');
  ok('auditoría con verificación de integridad');
  await page.click('#tab-history');
  await page.waitForSelector('.timeline li');
  const hist = await page.locator('.timeline').textContent();
  for (const w of ['Cambio de plan', 'Suspendido', 'Reactivado', 'Funciones modificadas']) if (!hist.includes(w)) throw new Error('historial sin: ' + w);
  ok('historial de plataforma registra cada acción');
  await shot('08-historial');

  await page.click('#actMore');
  await page.click('.menu-item:has-text("Exportar datos")');
  await page.click('#exSubmit');
  await page.waitForSelector('text=Exportación lista');
  ok('exportación de datos');
  await page.keyboard.press('Escape');

  await page.click('#actMore');
  await page.click('.menu-item:has-text("Dar de baja")');
  if (!(await page.isDisabled('#dlSubmit'))) throw new Error('baja habilitada sin confirmar');
  await page.fill('#dlConfirm', 'otro-slug');
  if (!(await page.isDisabled('#dlSubmit'))) throw new Error('baja habilitada con slug incorrecto');
  await page.fill('#dlConfirm', slug);
  await shot('09-baja');
  await page.click('#dlSubmit');
  await page.waitForSelector('#tenantsTable');
  await page.selectOption('#fStatus', 'DELETED');
  await page.waitForSelector(`#tenantsTable tbody tr[data-slug="${slug}"] .badge`);
  const st = await page.locator(`#tenantsTable tbody tr[data-slug="${slug}"] .badge`).first().textContent();
  if (!/baja|Eliminado/.test(st)) throw new Error('estado tras la baja: ' + st);
  ok(`baja confirmada por slug (estado: ${st.trim()})`);

  await page.click('a[href="#/activity"]');
  await page.waitForSelector('.timeline li');
  ok('vista de actividad');

  await page.setViewportSize({ width: 390, height: 844 });
  await page.click('a[href="#/overview"]');
  await page.waitForSelector('.kpis .kpi-value');
  await shot('10-movil');
  ok('vista móvil');

  const r = await page.evaluate(() => ({ n: document.querySelectorAll('[data-xss]').length, x: !!window.__xss }));
  if (r.n || r.x) throw new Error('HTML inyectado en la consola');
  ok('sin HTML inyectado');

  await page.click('#logout');
  await page.waitForSelector('#loginForm');
  ok('cerrar sesión vuelve al acceso de la consola');

  await browser.close();
  console.log(`Errores de consola/CSP: ${errors.length}`);
  errors.forEach(e => console.log('  ✗', e));
  process.exit(errors.length ? 1 : 0);
})().catch(e => { console.error('FALLÓ:', e.message); process.exit(1); });
