let pending;
export function config() {
  pending ||= fetch('/config.json', { cache: 'no-store' }).then(async response => {
    if (!response.ok) throw new Error('No se pudo cargar config.json');
    const value = await response.json();
    value.tenant_slug ||= location.hostname.split('.')[0] === 'www' ? '' : location.hostname.split('.')[0];
    // api_base vacío = mismo origen (CloudFront enruta /v1/* y /src/api/* al API, o kl-devserver).
    if (typeof value.api_base !== 'string') throw new Error('Falta api_base en config.json');
    value.api_base = value.api_base.replace(/\/$/, '');
    if (!value.ws_url) value.ws_url = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws`;
    return value;
  });
  return pending;
}
