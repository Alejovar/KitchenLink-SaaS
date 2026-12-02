// CloudFront Function (viewer-request, cloudfront-js-2.0) del origen estático.
// - Las páginas legadas `.php` se sirven desde su `.html` convertido.
// - Los directorios sirven su index.html (`/admin/` → `/admin/index.html`); `/admin` redirige a `/admin/`.
// `/src/api/*`, `/v1/*` y `/config.json` no pasan por aquí: tienen su propio comportamiento hacia el API.
function handler(event) {
  var request = event.request;
  var uri = request.uri;
  if (uri.indexOf('/src/api/') === 0) return request;
  if (uri === '/admin') {
    return { statusCode: 301, statusDescription: 'Moved Permanently', headers: { location: { value: '/admin/' } } };
  }
  if (uri.charAt(uri.length - 1) === '/') request.uri = uri + 'index.html';
  else if (/^\/(index|login|dashboard)\.php$/.test(uri)) request.uri = uri.replace(/\.php$/, '.html');
  else if (/^\/src\/php\/[a-z_]+\.php$/.test(uri)) request.uri = uri.replace(/\.php$/, '.html');
  return request;
}
