const DB = 'kl-outbox';
function openDb() {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DB, 1);
    request.onupgradeneeded = () => request.result.createObjectStore('requests', { keyPath: 'id', autoIncrement: true });
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}
async function operation(mode, run) {
  const db = await openDb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction('requests', mode), store = tx.objectStore('requests');
    run(store, resolve, reject);
    tx.onerror = () => reject(tx.error);
    tx.oncomplete = () => db.close();
  });
}
export function allowed(url, method) { return method === 'POST' && (/\/send_order\.php$/.test(url) || /\/v1\/orders\/send$/.test(url) || /\/src\/api\/(kitchen|bar)\/update_item_status\.php$/.test(url)); }
export async function count() { return operation('readonly', (store, done) => { const r = store.count(); r.onsuccess = () => done(r.result); }); }
export async function notifyCount() { const n = await count(); document.querySelectorAll('[data-kl-pending]').forEach(el => el.textContent = String(n)); }
export async function enqueue(request) {
  await operation('readwrite', (store, done) => { const r = store.add(request); r.onsuccess = () => done(r.result); });
  await notifyCount();
}
let replaying = false;
export async function replay(send) {
  if (replaying || !navigator.onLine) return;
  replaying = true;
  try {
    const items = await operation('readonly', (store, done) => { const r = store.getAll(); r.onsuccess = () => done(r.result); });
    for (const item of items) {
      let res;
      try { res = await send(item); } catch { break; }
      if (!res.ok) break;
      await operation('readwrite', (store, done) => { const r = store.delete(item.id); r.onsuccess = done; });
      await notifyCount();
    }
  } finally { replaying = false; }
}
