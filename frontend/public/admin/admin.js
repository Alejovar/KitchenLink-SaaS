const KL = await window.KL.ready;
const message = document.getElementById('message'), panel = document.getElementById('panel'), loginSection = document.getElementById('loginSection');
let selected = null;
function tell(value) { message.textContent = value; }
function visible() { const yes = KL.auth.getUser()?.role === 'superadmin'; panel.hidden = !yes; loginSection.hidden = yes; return yes; }
async function call(path, options = {}) {
  const res = await fetch('/v1' + path, options);
  const data = await res.json();
  if (!res.ok || data.success === false) throw new Error(data.message || 'Error de plataforma');
  return data;
}
async function load() {
  if (!visible()) return;
  try {
    const data = await call('/tenants');
    const body = document.getElementById('tenants'); body.replaceChildren();
    for (const tenant of data.tenants || []) {
      const row = body.insertRow();
      for (const text of [tenant.name, tenant.slug, tenant.status]) row.insertCell().textContent = text || '';
      const actions = row.insertCell();
      for (const [label, action] of [['Ver', 'view'], ['Suspender', 'suspend'], ['Reactivar', 'reactivate'], ['Exportar', 'export'], ['Eliminar', 'delete']]) {
        const button = document.createElement('button'); button.textContent = label;
        button.onclick = async () => {
          selected = tenant;
          if (action === 'view') { document.getElementById('details').hidden = false; document.getElementById('detailTitle').textContent = tenant.name; return; }
          if (action === 'delete' && !confirm(`¿Eliminar ${tenant.name}?`)) return;
          try { const result = await call(`/tenants/${encodeURIComponent(tenant.id)}${action === 'delete' ? '' : '/' + action}`, { method: action === 'delete' ? 'DELETE' : 'POST' }); tell(result.message || 'Operación completada'); await load(); } catch (error) { tell(error.message); }
        }; actions.appendChild(button);
      }
    }
  } catch (error) { tell(error.message); }
}
document.getElementById('loginForm').onsubmit = async event => { event.preventDefault(); const form = new FormData(event.target); try { await KL.auth.login('platform', form.get('username'), form.get('password')); await load(); } catch (error) { tell(error.message); } };
document.getElementById('createForm').onsubmit = async event => { event.preventDefault(); try { const form = new FormData(event.target); await call('/tenants', { method: 'POST', headers: { 'Content-Type': 'application/json', 'Idempotency-Key': crypto.randomUUID() }, body: JSON.stringify(Object.fromEntries(form)) }); event.target.reset(); await load(); } catch (error) { tell(error.message); } };
document.getElementById('reload').onclick = load;
document.getElementById('logout').onclick = () => KL.auth.logout();
document.querySelectorAll('[data-view]').forEach(button => button.onclick = async () => { if (!selected) return; try { const name = button.dataset.view; const data = await call(`/tenants/${encodeURIComponent(selected.id)}/${name}`); document.getElementById('detailData').textContent = JSON.stringify(data, null, 2); document.getElementById('flagsForm').hidden = name !== 'flags'; if (name === 'flags') document.querySelector('[name="flags"]').value = JSON.stringify(data.flags || {}, null, 2); } catch (error) { tell(error.message); } });
document.getElementById('flagsForm').onsubmit = async event => { event.preventDefault(); if (!selected) return; try { await call(`/tenants/${encodeURIComponent(selected.id)}/flags`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ flags: JSON.parse(event.target.flags.value) }) }); tell('Funciones guardadas'); } catch (error) { tell(error.message); } };
load();
