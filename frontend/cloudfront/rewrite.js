function handler(event) {
  var request = event.request;
  var uri = request.uri;
  if (uri.indexOf('/src/api/') === 0) return request;
  if (uri === '/') request.uri = '/index.html';
  else if (/^\/(index|login|dashboard)\.php$/.test(uri)) request.uri = uri.replace(/\.php$/, '.html');
  else if (/^\/src\/php\/[a-z_]+\.php$/.test(uri)) request.uri = uri.replace(/\.php$/, '.html');
  return request;
}
