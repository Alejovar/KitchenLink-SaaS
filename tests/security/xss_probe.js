// Sonda dinámica de XSS almacenado (Playwright) contra kl-devserver.
// 1) Siembra cargas HTML en campos de texto libre del tenant demo.
// 2) Recorre las pantallas por rol y falla si el DOM contiene elementos inyectados ([data-xss])
//    o si se ejecutó algo (window.__xss). También reporta violaciones de CSP (la CSP del devserver
//    es la misma que la de CloudFront), para detectar pantallas que la CSP rompa.
// Uso: CHROME=<chrome-headless-shell> node tests/security/xss_probe.js   (desde la raíz del repo)
const { execFileSync } = require("child_process");
const path = require("path");
const { chromium } = require(path.join(__dirname, "../e2e/node_modules/playwright"));

const BASE = process.env.BASE || "http://127.0.0.1:3000";
const A = "aaaaaaaa-0000-4000-8000-000000000001";
const P = `<img src=x data-xss=1 onerror="window.__xss=1"><b data-xss=1>X</b>`;
const COMPOSE = path.join(__dirname, "../../local/docker-compose.yml");

function sql(q) {
  return execFileSync("docker", ["compose", "-f", COMPOSE, "exec", "-T", "-e", "MYSQL_PWD=kl_local_root", "mysql",
    "mysql", "-uroot", "KitchenLink", "--default-character-set=utf8mb4", "-e", q], { encoding: "utf8" });
}

function plant() {
  const p = P.replace(/'/g, "''");
  sql(`
    UPDATE products SET name = CONCAT(name, '${p}') WHERE tenant_id='${A}';
    UPDATE menu_categories SET category_name = CONCAT(category_name, '${p}') WHERE tenant_id='${A}';
    UPDATE users SET name = CONCAT(name, '${p}') WHERE tenant_id='${A}';
    UPDATE reservations SET customer_name = CONCAT(customer_name, '${p}') WHERE tenant_id='${A}';
    UPDATE waiting_list SET customer_name = CONCAT(customer_name, '${p}') WHERE tenant_id='${A}';
  `);
}

const ROLES = {
  gerente: ["/src/php/manager_dashboard.php", "/src/php/manager_menu.php", "/src/php/manager_users.php",
    "/src/php/manager_reports.php", "/src/php/manager_waste.php", "/src/php/manager_checador.php",
    "/src/php/sales_history.php", "/src/php/kitchen_history.php", "/src/php/bar_history.php"],
  caja: ["/src/php/cashier.php", "/src/php/sales_history.php"],
  hostess: ["/src/php/reservations.php", "/src/php/waiting_list.php"],
  barra: ["/src/php/bar_orders.php", "/src/php/bar_history.php"],
  cocina: ["/src/php/kitchen_orders.php", "/src/php/kitchen_history.php"],
  mesero1: ["/src/php/orders.php", "/src/php/pending_orders.php", "/src/php/order_interface.php?table=1"],
};

(async () => {
  plant();
  const browser = await chromium.launch(process.env.CHROME ? { executablePath: process.env.CHROME } : {});
  let injected = 0, executed = 0, csp = 0, pages = 0;
  for (const [user, list] of Object.entries(ROLES)) {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    let violations = [];
    page.on("console", (m) => { if (/Content Security Policy/i.test(m.text())) violations.push(m.text().slice(0, 200)); });
    page.on("dialog", (d) => { executed++; d.dismiss(); });
    await page.goto(BASE + "/login.php");
    await page.waitForTimeout(700);
    if (await page.locator("#btnSwitchToPassword").isVisible()) await page.click("#btnSwitchToPassword");
    await page.fill("#user", user); await page.fill("#password", "test1234");
    await Promise.all([page.waitForURL(/\/(src\/php|admin)\//, { timeout: 15000 }), page.click("#loginForm button[type=submit]")]);
    for (const p of list) {
      await page.goto("about:blank"); await page.waitForTimeout(200);
      violations = [];
      await page.goto(BASE + p);
      await page.waitForTimeout(2000);
      // Abre lo que suele renderizar texto de usuarios: primera categoría / primer elemento clicable.
      for (const sel of [".category-item", ".table-card", ".mesa", "tbody tr"]) {
        const el = page.locator(sel).first();
        if (await el.count()) { await el.click({ timeout: 1500 }).catch(() => {}); await page.waitForTimeout(600); break; }
      }
      const r = await page.evaluate(() => ({ n: document.querySelectorAll("[data-xss]").length, x: !!window.__xss,
        lit: document.body.innerText.includes('data-xss=1') }));
      pages++;
      injected += r.n; executed += r.x ? 1 : 0; csp += violations.length;
      const bad = r.n || r.x || violations.length;
      console.log(`${bad ? "✗" : "✓"} ${user.padEnd(8)} ${p.padEnd(42)} inyectados=${r.n} ejecutado=${r.x} csp=${violations.length}${r.lit ? " (carga visible como texto ✓)" : ""}`);
      for (const v of [...new Set(violations)].slice(0, 3)) console.log("     CSP:", v);
    }
    await ctx.close();
  }
  await browser.close();
  console.log(`\n${pages} pantallas · elementos inyectados: ${injected} · ejecuciones: ${executed} · violaciones CSP: ${csp}`);
  process.exit(injected || executed || csp ? 2 : 0);
})().catch((e) => { console.error("FALLÓ:", e.message); process.exit(1); });
