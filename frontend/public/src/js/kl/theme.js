// Tema claro/oscuro (ADR-0025). Se carga en el <head>, síncrono y antes de pintar, para que no
// haya "flash" de tema equivocado. La preferencia se guarda por dispositivo (localStorage).
(function () {
  var root = document.documentElement, saved = null;
  try { saved = localStorage.getItem('kl-theme'); } catch (e) { /* modo privado */ }
  root.dataset.theme = saved === 'dark' ? 'dark' : 'light';
  window.KLTheme = {
    get: function () { return root.dataset.theme; },
    set: function (t) {
      root.dataset.theme = t === 'dark' ? 'dark' : 'light';
      try { localStorage.setItem('kl-theme', root.dataset.theme); } catch (e) { /* sin persistencia */ }
      document.dispatchEvent(new CustomEvent('kl-theme', { detail: root.dataset.theme }));
    },
    toggle: function () { this.set(this.get() === 'dark' ? 'light' : 'dark'); }
  };
  // Otra pestaña cambió el tema: se sigue.
  window.addEventListener('storage', function (e) { if (e.key === 'kl-theme' && e.newValue) root.dataset.theme = e.newValue; });
})();
