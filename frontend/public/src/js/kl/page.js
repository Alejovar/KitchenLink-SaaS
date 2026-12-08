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
  if (!publicPage) shell();
  document.querySelectorAll('a[href="/src/php/logout.php"]').forEach(a => a.addEventListener('click', event => { event.preventDefault(); KL.ready.then(() => KL.auth.logout()); }));

  // ── Interfaz común (ADR-0025): marca en el sidebar, reloj único, conexión y tema ──
  function shell() {
    const sidebar = document.querySelector('.sidebar');
    const heading = sidebar?.querySelector('h2');
    if (heading && !sidebar.querySelector('.kl-brand')) {
      const brand = document.createElement('div');
      brand.className = 'kl-brand';
      brand.innerHTML = '<img src="/src/images/logos/kitchenlink-icon.svg" alt="" width="36" height="36"><div><strong>KitchenLink</strong><span></span></div>';
      brand.querySelector('span').textContent = heading.textContent.trim();
      heading.replaceWith(brand);
    }

    // Conexión en tiempo real + pendientes sin enviar.
    const conn = document.createElement('span');
    conn.className = 'kl-conn'; conn.dataset.state = 'connecting'; conn.setAttribute('aria-live', 'polite');
    conn.innerHTML = '<span data-kl-status hidden></span><span class="kl-conn-label">Conectando…</span><span class="kl-pending" hidden> · <span data-kl-pending>0</span> por enviar</span>';
    const label = conn.querySelector('.kl-conn-label'), pendingWrap = conn.querySelector('.kl-pending');
    const labels = { online: 'En línea', offline: 'Sin conexión', connecting: 'Conectando…', reconnecting: 'Reconectando…', polling: 'En línea (respaldo)' };
    window.addEventListener('kl:status', e => { conn.dataset.state = e.detail; label.textContent = labels[e.detail] || e.detail; });
    new MutationObserver(() => { pendingWrap.hidden = conn.querySelector('[data-kl-pending]').textContent === '0'; })
      .observe(conn.querySelector('[data-kl-pending]'), { childList: true, characterData: true, subtree: true });

    if (sidebar) {
      const tools = document.createElement('div');
      tools.className = 'kl-side-tools';
      const btn = document.createElement('button');
      btn.type = 'button'; btn.className = 'kl-theme-btn';
      const paint = () => {
        const dark = window.KLTheme?.get() === 'dark';
        btn.innerHTML = dark ? '<i class="fas fa-sun"></i> Claro' : '<i class="fas fa-moon"></i> Oscuro';
        btn.title = dark ? 'Cambiar a tema claro' : 'Cambiar a tema oscuro';
        btn.setAttribute('aria-label', btn.title);
      };
      btn.addEventListener('click', () => { window.KLTheme?.toggle(); paint(); });
      document.addEventListener('kl-theme', paint);
      paint();
      tools.append(conn, btn);
      const userInfo = sidebar.querySelector('.user-info');
      if (userInfo) userInfo.before(tools); else sidebar.appendChild(tools);
    } else {
      conn.classList.add('kl-status-float');
      document.body.appendChild(conn);
    }

    // Reloj: un solo formato en todas las pantallas. Se REEMPLAZA el contenedor viejo para que
    // los relojes propios de cada pantalla (que escriben en #liveClockContainer) queden sin efecto.
    const main = document.querySelector('main.content');
    const old = document.getElementById('liveClockContainer');
    if (!old && !(sidebar && main)) return;
    const clock = document.createElement('div');
    clock.className = 'kl-clock';
    clock.setAttribute('role', 'timer');
    clock.innerHTML = '<span class="kl-clock-date"><i class="far fa-calendar"></i><span></span></span><span class="kl-clock-time"></span>';
    if (old) {
      if (!main || !main.contains(old) || old.closest('header')) clock.classList.add('kl-clock--compact');
      old.replaceWith(clock);
    } else {
      main.prepend(clock);
    }
    const dateEl = clock.querySelector('.kl-clock-date span'), timeEl = clock.querySelector('.kl-clock-time');
    const dateFmt = new Intl.DateTimeFormat('es-MX', { weekday: 'long', day: 'numeric', month: 'long' });
    const tick = () => {
      const now = new Date();
      const d = dateFmt.format(now);
      dateEl.textContent = d.charAt(0).toUpperCase() + d.slice(1);
      const hh = String(now.getHours()).padStart(2, '0'), mm = String(now.getMinutes()).padStart(2, '0'), ss = String(now.getSeconds()).padStart(2, '0');
      timeEl.innerHTML = `${hh}:${mm}<small>:${ss}</small>`;
    };
    tick();
    setTimeout(() => { tick(); setInterval(tick, 1000); }, 1000 - (Date.now() % 1000));
  }
})();
