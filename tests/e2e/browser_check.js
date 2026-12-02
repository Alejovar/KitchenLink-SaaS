// Validación en navegador del frontend estático contra kl-devserver.
const { chromium } = require("playwright");
const BASE = process.env.BASE || "http://127.0.0.1:3000";

(async () => {
  const browser = await chromium.launch(process.env.CHROME ? { executablePath: process.env.CHROME } : {});
  const errors = [];
  const results = [];
  const ok = (m) => { results.push("✓ " + m); console.log("✓", m); };
  const watch = (page, who) => {
    page.on("console", (m) => { if (m.type() === "error") errors.push(`[${who}] ${m.text()}`); });
    page.on("pageerror", (e) => errors.push(`[${who}] pageerror: ${e.message} @ ${(e.stack || "").split("\n")[1] || ""}`));
    page.on("response", (r) => { if (r.status() >= 400) errors.push(`[${who}] HTTP ${r.status()} ${r.url()}`); });
  };

  async function loginAs(user) {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    watch(page, user);
    await page.goto(BASE + "/login.php");
    await page.waitForTimeout(800);
    if (await page.locator("#btnSwitchToPassword").isVisible()) await page.click("#btnSwitchToPassword");
    await page.locator("#user").waitFor({ state: "visible" });
    await page.fill("#user", user);
    await page.fill("#password", "test1234");
    await Promise.all([page.waitForURL(/\/src\/php\//, { timeout: 10000 }), page.click("#loginForm button[type=submit]")]);
    return page;
  }

  const kitchen = await loginAs("cocina");
  ok("login de cocina redirige a " + new URL(kitchen.url()).pathname);
  await kitchen.waitForTimeout(1500);
  const pill = await kitchen.evaluate(() => document.body.innerText);
  ok("pantalla de cocina renderizada (" + pill.length + " caracteres)");

  const waiter = await loginAs("mesero1");
  ok("login de mesero redirige a " + new URL(waiter.url()).pathname);

  // Comanda vía API con el token del mesero guardado por auth.js (sessionStorage).
  const table = 960 + Math.floor(Math.random() * 30);
  const sent = await waiter.evaluate(async (table) => {
    const headers = { "content-type": "application/json" };
    const r1 = await fetch("/v1/orders/tables", { method: "POST", headers, body: JSON.stringify({ table_number: table, client_count: 2 }) });
    const r2 = await fetch("/src/api/orders/tpv/send_order.php", { method: "POST", headers,
      body: JSON.stringify({ table_number: table, times: [{ service_time: 1, items: [{ id: 116, quantity: 1, comment: "browser" }] }] }) });
    return { create: r1.status, send: r2.status, body: await r2.json() };
  }, table);
  if (!sent.body.success) throw new Error("envío falló: " + JSON.stringify(sent));
  ok(`mesero envió comanda a la mesa ${table} desde el navegador (interceptor agrega JWT)`);

  // La cocina debe mostrarla sin recargar (WebSocket → refetch).
  await kitchen.waitForFunction((t) => document.body.innerText.includes(String(t)), table, { timeout: 8000 });
  ok("cocina mostró la nueva comanda en tiempo real sin recargar");

  const tablesPage = await waiter.evaluate(() => document.body.innerText);
  ok("vista de mesas del mesero cargada (" + tablesPage.length + " caracteres)");

  await browser.close();
  const relevant = errors.filter((e) => !/face-api|favicon|cdn\.jsdelivr|net::ERR/i.test(e));
  console.log("\nErrores de consola relevantes:", relevant.length);
  relevant.slice(0, 15).forEach((e) => console.log("  ", e));
  process.exit(relevant.length ? 2 : 0);
})().catch((e) => { console.error("FALLÓ:", e.message); process.exit(1); });
