(function () {
  // Disponible sin esperar a KL.ready: los scripts clásicos pueden renderizar
  // durante DOMContentLoaded mientras se cargan los módulos.
  const esc = v => String(v ?? '').replace(/[&<>"'`]/g, c => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;', '`': '&#96;'
  })[c]);
  const callbacks = [];
  const KL = window.KL = {
    esc,
    escAttr: esc,
    user: JSON.parse(sessionStorage.getItem('kl-session') || 'null')?.user || null,
    ready: null,
    onRealtime(events, refetch, interval = 5000) {
      if (this.realtime) return this.subscribe(events, refetch, interval);
      callbacks.push([events, refetch, interval]);
    }
  };
  // Los scripts legados disparan su primer fetch en DOMContentLoaded, antes de que los módulos
  // terminen de cargar. Este fetch provisional retiene las llamadas al API hasta que el
  // interceptor real (api.js) esté instalado, para que lleven el JWT.
  const nativeFetch = window.fetch.bind(window);
  window.__klNativeFetch = nativeFetch; // api.js lo usa para no llamarse a sí mismo
  const API_PATH = /^\/(src\/api\/|v1\/|src\/php\/ajax_check_notifications\.php)/;
  const provisional = function (input, init) {
    const url = new URL(input instanceof Request ? input.url : String(input), location.href);
    if (url.origin !== location.origin || !API_PATH.test(url.pathname)) return nativeFetch(input, init);
    return KL.ready.then(() => (window.fetch === provisional ? nativeFetch : window.fetch)(input, init));
  };
  window.fetch = provisional;
  KL.ready = Promise.all([import('/src/js/kl/config.js'), import('/src/js/kl/auth.js'), import('/src/js/kl/api.js'), import('/src/js/kl/realtime.js'), import('/src/js/kl/tickets.js'), import('/src/js/kl/escape.js')]).then(([config, auth, api, realtime, tickets, escape]) => {
    KL.esc = escape.esc; KL.escAttr = escape.escAttr;
    KL.config = config.config; KL.auth = auth; KL.realtime = realtime; KL.tickets = tickets;
    api.installApi();
    KL.subscribe = (events, refetch, interval) => {
      events.forEach(event => realtime.on(event, refetch));
      realtime.onResync(refetch);
      realtime.onFallback(refetch, interval);
    };
    callbacks.splice(0).forEach(args => KL.subscribe(...args));
    return KL;
  }).catch(error => { console.error('KitchenLink:', error); return KL; });
  if ('serviceWorker' in navigator) window.addEventListener('load', () => navigator.serviceWorker.register('/sw.js').catch(console.error));
})();
