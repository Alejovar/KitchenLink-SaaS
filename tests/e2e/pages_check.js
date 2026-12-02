// Recorre todas las pantallas por rol y reporta errores de consola / HTTP >= 400.
const { chromium } = require("playwright");
const BASE = process.env.BASE || "http://127.0.0.1:3000";
const ROLES = {
  gerente: ["/src/php/manager_dashboard.php", "/src/php/manager_menu.php", "/src/php/manager_users.php", "/src/php/manager_reports.php",
            "/src/php/manager_waste.php", "/src/php/manager_checador.php", "/src/php/sales_history.php", "/src/php/kitchen_history.php", "/src/php/bar_history.php"],
  caja: ["/src/php/cashier.php", "/src/php/sales_history.php"],
  hostess: ["/src/php/reservations.php", "/src/php/waiting_list.php"],
  barra: ["/src/php/bar_orders.php", "/src/php/bar_history.php"],
  mesero1: ["/src/php/orders.php", "/src/php/pending_orders.php", "/src/php/order_interface.php?table=1"],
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
    await page.goto(BASE + "/login.php");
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
