(function () {
  const KL = window.KL;
  // En producción CloudFront reescribe `.php` → `.html` solo hacia el origen: el navegador sigue
  // viendo `/login.php` o `/src/php/orders.php`. Se normaliza la extensión antes de comparar.
  const path = location.pathname.replace(/\.php$/, '.html');
  const publicPage = /\/(index|login)\.html$/.test(path) || path === '/';
  if (!publicPage && !KL.user) { location.replace('/index.html?error=session_expired'); return; }
  document.querySelectorAll('[data-user-name]').forEach(el => el.textContent = KL.user?.name || '');
  document.querySelectorAll('[data-user-role]').forEach(el => el.textContent = KL.user?.role || '');
  if (path === '/dashboard.html' && KL.user) {
    const destinations = { manager: 'manager_dashboard', waiter: 'orders', kitchen: 'kitchen_orders', hostess: 'reservations', bar: 'bar_orders', cashier: 'cashier' };
    if (KL.user.role === 'superadmin') location.replace('/admin/');
    else if (destinations[KL.user.role]) location.replace(`/src/php/${destinations[KL.user.role]}.php`);
  }
  if (publicPage && KL.user && !location.search.includes('error=') && !location.search.includes('checador=1')) {
    const destinations = { manager: 'manager_dashboard', waiter: 'orders', kitchen: 'kitchen_orders', hostess: 'reservations', bar: 'bar_orders', cashier: 'cashier' };
    if (KL.user.role === 'superadmin') location.replace('/admin/');
    else if (destinations[KL.user.role]) location.replace(KL.auth?.getSession()?.redirect || `/src/php/${destinations[KL.user.role]}.php`);
  }
  if (!publicPage) {
    const stations = { orders: 'waiter', order_interface: 'waiter', pending_orders: 'waiter', kitchen_orders: 'kitchen', bar_orders: 'bar', cashier: 'cashier', reservations: 'hostess', waiting_list: 'hostess' };
    const name = path.split('/').pop().replace(/\.html$/, '');
    KL.ready.then(() => KL.realtime.connect([stations[name] || (KL.user?.role === 'manager' ? 'manager' : KL.user?.role || 'waiter')]));
  }
  const pill = document.createElement('aside'); pill.setAttribute('aria-live', 'polite'); pill.style.cssText = 'position:fixed;right:8px;bottom:8px;padding:6px 10px;border-radius:12px;background:#312e81;color:white;font:12px sans-serif;z-index:9998';
  pill.innerHTML = 'Estado: <span data-kl-status>offline</span> · Pendientes: <span data-kl-pending>0</span>';
  document.body.appendChild(pill);
  document.querySelectorAll('a[href="/src/php/logout.php"]').forEach(a => a.addEventListener('click', event => { event.preventDefault(); KL.ready.then(() => KL.auth.logout()); }));
})();
