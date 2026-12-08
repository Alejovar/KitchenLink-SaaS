// CloudFront Function (viewer-request, cloudfront-js-2.0) del origen estático.
// - Dominio raíz (dos etiquetas, p. ej. kitchenlink.site): `/` sirve la landing pública.
// - `www.<dominio>` redirige 301 al dominio raíz conservando ruta y query.
// - Las páginas legadas `.php` se sirven desde su `.html` convertido.
// - Los directorios sirven su index.html (`/admin/` → `/admin/index.html`); `/admin` redirige a `/admin/`.
// `/src/api/*`, `/v1/*` y `/config.json` no pasan por aquí: tienen su propio comportamiento hacia el API.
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
  if (uri.indexOf('/src/api/') === 0) return request;
  var apex = host.split('.').length === 2;
  if (apex && uri === '/') {
    request.uri = '/landing/index.html';
    return request;
  }
  if (uri === '/admin' || uri === '/registro' || uri === '/equipo') {
    return { statusCode: 301, statusDescription: 'Moved Permanently', headers: { location: { value: uri + '/' } } };
  }
  if (uri.charAt(uri.length - 1) === '/') request.uri = uri + 'index.html';
  else if (/^\/(index|login|dashboard)\.php$/.test(uri)) request.uri = uri.replace(/\.php$/, '.html');
  else if (/^\/src\/php\/[a-z_]+\.php$/.test(uri)) request.uri = uri.replace(/\.php$/, '.html');
  return request;
}
