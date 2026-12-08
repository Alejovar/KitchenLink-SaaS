const SHELL = 'kl-shell-v3', DATA = 'kl-data-v1';
const shell = ["/admin/admin.js", "/admin/index.html", "/dashboard.html", "/index.html", "/login.html", "/manifest.webmanifest", "/src/css/bar_history.css", "/src/css/bar_styles.css", "/src/css/cashier.css", "/src/css/kitchen_history.css", "/src/css/kitchen_styles.css", "/src/css/login_facial.css", "/src/css/manager_menu.css", "/src/css/manager_reports.css", "/src/css/manager_users.css", "/src/css/manager_waste.css", "/src/css/modal_advanced_options.css", "/src/css/orders.css", "/src/css/pending_orders.css", "/src/css/reservations.css", "/src/css/sales_history.css", "/src/css/server_profile_modal.css", "/src/css/style.css", "/src/css/tables_styles.css", "/src/css/tpv.css", "/src/css/waiting_list.css", "/src/css/kl-ui.css", "/src/images/logos/KitchenLink_logo.png", "/src/images/logos/kitchenlink-icon.svg", "/src/images/logos/kitchenlink-icon-192.png", "/src/images/logos/kitchenlink-logo-stacked-white.svg", "/src/images/logos/La Mare Mestiza.png", "/src/js/GuestCountChanger.js", "/src/js/Modal.js", "/src/js/ModalAdvancedOptions.js", "/src/js/ProductsCanceler.js", "/src/js/ProductsMover.js", "/src/js/ServerChanger.js", "/src/js/ServerProfileModal.js", "/src/js/TableNumberChanger.js", "/src/js/bar_logic.js", "/src/js/cashier.js", "/src/js/checador_widget.js", "/src/js/face_login.js", "/src/js/history_bar.js", "/src/js/history_kitchen.js", "/src/js/kitchen_logic.js", "/src/js/kl/api.js", "/src/js/kl/auth.js", "/src/js/kl/bootstrap.js", "/src/js/kl/config.js", "/src/js/kl/order-page.js", "/src/js/kl/outbox.js", "/src/js/kl/page.js", "/src/js/kl/theme.js", "/src/js/kl/realtime.js", "/src/js/kl/ticket-page.js", "/src/js/kl/tickets.js", "/src/js/manager_checador.js", "/src/js/manager_menu.js", "/src/js/manager_reports.js", "/src/js/manager_users.js", "/src/js/manager_users_face.js", "/src/js/manager_waste.js", "/src/js/notifications.js", "/src/js/orders.js", "/src/js/pending_orders.js", "/src/js/reservations.js", "/src/js/sales_history.js", "/src/js/script.js", "/src/js/session_interceptor.js", "/src/js/tables.js", "/src/js/tpv.js", "/src/js/waiting_list.js", "/src/php/bar_history.html", "/src/php/bar_orders.html", "/src/php/cashier.html", "/src/php/kitchen_history.html", "/src/php/kitchen_orders.html", "/src/php/manager_checador.html", "/src/php/manager_dashboard.html", "/src/php/manager_menu.html", "/src/php/manager_reports.html", "/src/php/manager_users.html", "/src/php/manager_waste.html", "/src/php/order_interface.html", "/src/php/orders.html", "/src/php/pending_orders.html", "/src/php/reservations.html", "/src/php/sales_history.html", "/src/php/waiting_list.html", "/ticket.html"];
self.addEventListener('install', event => event.waitUntil(caches.open(SHELL).then(cache => cache.addAll(shell)).then(() => self.skipWaiting())));
// Al activar una versión nueva se borran las cachés viejas: si no, caches.match() seguiría
// encontrando archivos de versiones anteriores.
self.addEventListener('activate', event => event.waitUntil(caches.keys().then(keys => Promise.all(keys.filter(k => k !== SHELL && k !== DATA).map(k => caches.delete(k)))).then(() => self.clients.claim())));
self.addEventListener('fetch', event => {
  const req = event.request, url = new URL(req.url);
  if (req.method !== 'GET') return;
  if (/\/v1\/auth|\/face\/|\/attendance\/|\/cashier\/|\/payment|\/src\/api\/face\/|\/src\/api\/cashier\//.test(url.pathname)) return;
  if (url.origin === self.location.origin && url.pathname === '/config.json') { event.respondWith(fetch(req, { cache: 'no-store' }).then(response => { if (response.ok) caches.open(DATA).then(cache => cache.put(req, response.clone())); return response; }).catch(() => caches.match(req))); return; }
  if (/^\/(v1\/|src\/api\/)/.test(url.pathname)) {
    if (!/menu|catalog|product|categories/.test(url.pathname)) return;
    event.respondWith(fetch(req).then(response => { if (response.ok) caches.open(DATA).then(cache => cache.put(req, response.clone())); return response; }).catch(() => caches.match(req)));
    return;
  }
  if (url.origin !== self.location.origin) return;
  if (url.pathname.startsWith('/src/face-models/')) { event.respondWith(caches.match(req).then(hit => hit || fetch(req).then(response => { if (response.ok) caches.open(DATA).then(cache => cache.put(req, response.clone())); return response; }))); return; }
  // Interfaz: red primero (siempre la versión publicada) y caché solo como respaldo sin conexión.
  event.respondWith(fetch(req).then(response => {
    if (response.ok) { const copy = response.clone(); caches.open(SHELL).then(cache => cache.put(req, copy)); }
    return response;
  }).catch(() => caches.match(req).then(hit => hit || caches.match(req, { ignoreSearch: true }))));
});
