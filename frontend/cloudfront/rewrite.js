// CloudFront Function (viewer-request, cloudfront-js-2.0) del origen estático.
// - Dominio raíz (dos etiquetas, p. ej. kitchenlink.site): `/` sirve la landing pública.
// - `www.<dominio>` redirige 301 al dominio raíz conservando ruta y query.
// - Rutas limpias (ADR-0026): `/login`, `/dashboard` y `/app/<pantalla>` sirven su `.html`.
// - Las direcciones viejas (`/login.php`, `/src/php/<pantalla>.php|.html`, `/index.php`) redirigen 301
//   a la ruta limpia conservando la query (favoritos, PWA instaladas y sesiones guardadas).
// - Los directorios sirven su index.html (`/admin/` → `/admin/index.html`); `/admin` redirige a `/admin/`.
// `/v1/*` y `/config.json` no pasan por aquí: tienen su propio comportamiento hacia el API.
function qs(q) {
  var parts = [];
  for (var k in q) {
    var v = q[k];
    if (v.multiValue) v.multiValue.forEach(function (m) { parts.push(k + '=' + m.value); });
    else parts.push(k + '=' + v.value);
  }
  return parts.length ? '?' + parts.join('&') : '';
}

function handler(event) {
  var request = event.request;
  var uri = request.uri;
  var host = request.headers.host ? request.headers.host.value.toLowerCase() : '';
  if (host.indexOf('www.') === 0) {
    return {
      statusCode: 301,
      statusDescription: 'Moved Permanently',
      headers: { location: { value: 'https://' + host.slice(4) + uri + qs(request.querystring) } },
    };
  }
  var apex = host.split('.').length === 2;
  if (apex && uri === '/') {
    request.uri = '/landing/index.html';
    return request;
  }
  if (uri === '/admin' || uri === '/registro' || uri === '/equipo') {
    return { statusCode: 301, statusDescription: 'Moved Permanently', headers: { location: { value: uri + '/' } } };
  }
  var legacy = null;
  if (uri === '/index.php' || uri === '/index.html') legacy = '/';
  else if (/^\/(login|dashboard)\.(php|html)$/.test(uri)) legacy = uri.replace(/\.(php|html)$/, '');
  else if (uri === '/src/php/logout.php') legacy = '/login';
  else if (/^\/src\/php\/[a-z_]+\.(php|html)$/.test(uri)) legacy = uri.replace(/^\/src\/php\//, '/app/').replace(/\.(php|html)$/, '');
  else if (/^\/app\/[a-z_]+\.html$/.test(uri)) legacy = uri.replace(/\.html$/, '');
  if (legacy) {
    return { statusCode: 301, statusDescription: 'Moved Permanently', headers: { location: { value: legacy + qs(request.querystring) } } };
  }
  if (uri.charAt(uri.length - 1) === '/') request.uri = uri + 'index.html';
  else if (uri === '/login' || uri === '/dashboard' || uri === '/logout') request.uri = (uri === '/logout' ? '/login' : uri) + '.html';
  else if (/^\/app\/[a-z_]+$/.test(uri)) request.uri = uri + '.html';
  return request;
}
