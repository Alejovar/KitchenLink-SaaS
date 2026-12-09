// Recorre todas las pantallas por rol y reporta errores de consola / HTTP >= 400.
const { chromium } = require("playwright");
const BASE = process.env.BASE || "http://127.0.0.1:3000";
const ROLES = {
  gerente: ["/app/manager_dashboard", "/app/manager_menu", "/app/manager_users", "/app/manager_reports",
            "/app/manager_waste", "/app/manager_checador", "/app/manager_billing", "/app/sales_history", "/app/kitchen_history", "/app/bar_history"],
  caja: ["/app/cashier", "/app/sales_history"],
  hostess: ["/app/reservations", "/app/waiting_list"],
  barra: ["/app/bar_orders", "/app/bar_history"],
  mesero1: ["/app/orders", "/app/pending_orders", "/app/order_interface?table=1"],
};
(async () => {
  const browser = await chromium.launch(process.env.CHROME ? { executablePath: process.env.CHROME } : {});
  let total = 0;
  for (const [user, pages] of Object.entries(ROLES)) {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    let errs = [];
    page.on("console", (m) => { if (m.type() === "error") errs.push(m.text().slice(0, 160)); });
    page.on("pageerror", (e) => errs.push("pageerror: " + e.message + " @ " + ((e.stack || "").split("\n")[1] || "").trim()));
    page.on("response", (r) => { if (r.status() >= 400) errs.push(`HTTP ${r.status()} ${new URL(r.url()).pathname}`); });
    await page.goto(BASE + "/login");
    await page.waitForTimeout(700);
    if (await page.locator("#btnSwitchToPassword").isVisible()) await page.click("#btnSwitchToPassword");
    await page.fill("#user", user); await page.fill("#password", "test1234");
    await Promise.all([page.waitForURL(/\/(src\/php|admin)\//, { timeout: 10000 }), page.click("#loginForm button[type=submit]")]);
    for (const path of pages) {
      // Salir de la página anterior antes de reiniciar el registro: al navegar se abortan sus
      // fetch en curso y esos "Failed to fetch" no son errores de la página siguiente.
      await page.goto("about:blank");
      await page.waitForTimeout(300);
      errs = [];
      await page.goto(BASE + path);
      await page.waitForTimeout(1500);
      const relevant = errs.filter((e) => !/face-api|favicon|jsdelivr|net::ERR|getUserMedia|Cámara/i.test(e));
      total += relevant.length;
      console.log(`${relevant.length ? "✗" : "✓"} ${user.padEnd(8)} ${path}${relevant.length ? "\n     " + [...new Set(relevant)].join("\n     ") : ""}`);
    }
    await ctx.close();
  }
  await browser.close();
  console.log("\nTotal errores:", total);
  process.exit(total ? 2 : 0);
})().catch((e) => { console.error("FALLÓ:", e.message); process.exit(1); });
