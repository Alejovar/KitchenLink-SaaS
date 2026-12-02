export function esc(v) {
  return String(v ?? '').replace(/[&<>"'`]/g, c => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;', '`': '&#96;'
  })[c]);
}

export function escAttr(v) {
  return esc(v);
}
