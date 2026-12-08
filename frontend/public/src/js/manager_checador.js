const esc = window.KL.esc;
/**
 * manager_checador.js
 * Lógica del módulo de asistencia para el Gerente.
 * Filtra por empleado y rango de fechas, muestra tabla y permite exportar CSV.
 */

(function () {
  'use strict';

  let allRecords = [];

  // ── RELOJ ──────────────────────────────────────
  (function updateClock() {
    const el = document.getElementById('liveClockContainer');
    if (el) {
      const now = new Date();
      el.textContent = now.toLocaleTimeString('es-MX', { hour:'2-digit', minute:'2-digit', second:'2-digit' });
    }
    setTimeout(updateClock, 1000);
  })();

  // ── CARGAR LISTA DE EMPLEADOS ──────────────────
  async function loadEmployees() {
    try {
      const res  = await fetch('/src/api/attendance/get_employees_list.php');
      const data = await res.json();
      if (!data.success) return;

      const sel = document.getElementById('filterEmployee');
      data.employees.forEach(e => {
        const opt = document.createElement('option');
        opt.value = e.id;
        opt.textContent = `${e.name} (${e.rol_name || 'Sin rol'})`;
        sel.appendChild(opt);
      });
    } catch (e) { console.error('[ManagerChecador] Error cargando empleados:', e); }
  }

  // ── CARGAR REGISTROS ───────────────────────────
  async function loadRecords() {
    const userId   = document.getElementById('filterEmployee')?.value || '';
    const dateFrom = document.getElementById('filterDateFrom')?.value || '';
    const dateTo   = document.getElementById('filterDateTo')?.value   || '';

    let url = '/src/api/attendance/get_attendance.php?';
    if (userId)   url += `user_id=${encodeURIComponent(userId)}&`;
    if (dateFrom) url += `date_from=${encodeURIComponent(dateFrom)}&`;
    if (dateTo)   url += `date_to=${encodeURIComponent(dateTo)}&`;

    document.getElementById('attendanceTableBody').innerHTML =
      '<tr><td colspan="8" class="no-records">Cargando...</td></tr>';

    try {
      const res  = await fetch(url);
      const data = await res.json();

      if (!data.success) throw new Error(data.message);
      allRecords = data.records;
      renderTable(allRecords);
      updateSummary(allRecords);
    } catch (e) {
      document.getElementById('attendanceTableBody').innerHTML =
        `<tr><td colspan="8" class="no-records" style="color:#e74c3c;">Error: ${esc(e.message)}</td></tr>`;
    }
  }

  // ── RENDERIZAR TABLA ───────────────────────────
  function renderTable(records) {
    const tbody = document.getElementById('attendanceTableBody');
    if (!records.length) {
      tbody.innerHTML = '<tr><td colspan="8" class="no-records">Sin registros para los filtros seleccionados.</td></tr>';
      return;
    }

    tbody.innerHTML = records.map((r, i) => {
      const dt       = new Date(r.timestamp);
      const fecha    = dt.toLocaleDateString('es-MX',  { day:'2-digit', month:'2-digit', year:'numeric' });
      const hora     = dt.toLocaleTimeString('es-MX',  { hour:'2-digit', minute:'2-digit', second:'2-digit' });
      const tipoCls  = r.type === 'ENTRADA' ? 'entrada' : 'salida';
      const comment  = r.comment ? `<span title="${escapeHtml(r.comment)}" style="cursor:help;">
                        <i class="fas fa-comment" style="color:#aaa;"></i> ${escapeHtml(r.comment.slice(0, 30))}${r.comment.length > 30 ? '...' : ''}
                       </span>` : '—';

      return `
        <tr>
          <td>${esc(i + 1)}</td>
          <td><strong>${escapeHtml(r.user_name)}</strong><br>
              <small style="color:#aaa;">${escapeHtml(r.username)}</small></td>
          <td>${escapeHtml(r.rol_name || '—')}</td>
          <td><span class="badge-type ${esc(tipoCls)}">${esc(r.type)}</span></td>
          <td>${esc(fecha)}</td>
          <td>${esc(hora)}</td>
          <td><span class="badge-method">${esc(r.method)}</span></td>
          <td>${comment}</td>
        </tr>`;
    }).join('');
  }

  // ── RESUMEN ────────────────────────────────────
  function updateSummary(records) {
    const entradas   = records.filter(r => r.type === 'ENTRADA').length;
    const salidas    = records.filter(r => r.type === 'SALIDA').length;
    const empleados  = new Set(records.map(r => r.user_id)).size;

    document.getElementById('sumTotal').textContent    = records.length;
    document.getElementById('sumEntradas').textContent  = entradas;
    document.getElementById('sumSalidas').textContent   = salidas;
    document.getElementById('sumEmpleados').textContent = empleados;
  }

  // ── EXPORTAR CSV ───────────────────────────────
  function exportCSV() {
    if (!allRecords.length) { alert('No hay registros para exportar.'); return; }

    const headers = ['#','Empleado','Usuario','Rol','Tipo','Fecha','Hora','Método','Comentario'];
    const rows    = allRecords.map((r, i) => {
      const dt   = new Date(r.timestamp);
      const fecha = dt.toLocaleDateString('es-MX', { day:'2-digit', month:'2-digit', year:'numeric' });
      const hora  = dt.toLocaleTimeString('es-MX', { hour:'2-digit', minute:'2-digit', second:'2-digit' });
      return [
        i + 1,
        csvEscape(r.user_name),
        csvEscape(r.username),
        csvEscape(r.rol_name || ''),
        r.type,
        fecha,
        hora,
        r.method,
        csvEscape(r.comment || '')
      ].join(',');
    });

    const csv  = [headers.join(','), ...rows].join('\n');
    const blob = new Blob(['\uFEFF' + csv], { type: 'text/csv;charset=utf-8;' });
    const url  = URL.createObjectURL(blob);
    const a    = document.createElement('a');
    a.href     = url;
    a.download = `asistencia_${new Date().toISOString().slice(0,10)}.csv`;
    a.click();
    URL.revokeObjectURL(url);
  }

  function csvEscape(str) {
    return `"${String(str).replace(/"/g, '""')}"`;
  }

  function escapeHtml(str) {
    return String(str)
      .replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;')
      .replace(/"/g,'&quot;').replace(/'/g,'&#39;');
  }

  // ── INICIALIZACIÓN ─────────────────────────────
  document.addEventListener('DOMContentLoaded', async () => {
    // Fechas por defecto
    const today    = new Date().toISOString().split('T')[0];
    const firstDay = today.slice(0,7) + '-01';
    document.getElementById('filterDateFrom').value = firstDay;
    document.getElementById('filterDateTo').value   = today;

    await loadEmployees();

    document.getElementById('btnFilter')?.addEventListener('click', loadRecords);
    document.getElementById('btnExportCSV')?.addEventListener('click', exportCSV);

    // Cargar todos los registros del mes actual al abrir
    loadRecords();
  });

})();

// ── MODO KIOSCO (este dispositivo como checador) ─────────────────────────────
(function () {
  'use strict';
  const KEY = 'kl_kiosk_token';
  const $ = (id) => document.getElementById(id);
  const say = (msg, ok = true) => { const el = $('kioskStatus'); if (el) { el.textContent = msg; el.style.color = ok ? '#059669' : '#6b7289'; } };

  async function refresh() {
    const token = localStorage.getItem(KEY);
    let active = false, label = '';
    if (token) {
      try {
        const r = await fetch('/v1/attendance/kiosk/status', { headers: { 'X-Kiosk-Token': token }, cache: 'no-store' });
        const j = await r.json();
        active = !!j.active; label = j.label || '';
      } catch { /* sin conexión: se muestra como inactivo */ }
      if (!active) localStorage.removeItem(KEY);
    }
    say(active ? `Activo en este dispositivo${label ? ` (${label})` : ''}. Cierra sesión para usarlo en la pantalla de inicio.` : 'Este dispositivo no está activado como checador.', active);
    $('btnKioskActivate').style.display = active ? 'none' : '';
    $('btnKioskDeactivate').style.display = active ? '' : 'none';
  }

  async function activate() {
    const label = `Checador activado el ${new Date().toLocaleDateString('es-MX')}`;
    try {
      const r = await fetch('/v1/attendance/kiosk/activate', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ label }) });
      const j = await r.json();
      if (!r.ok || !j.token) { say(j.message || 'No se pudo activar.', false); return; }
      localStorage.setItem(KEY, j.token);
      await refresh();
    } catch { say('Sin conexión. Intenta de nuevo.', false); }
  }

  async function deactivate() {
    const token = localStorage.getItem(KEY);
    localStorage.removeItem(KEY);
    if (token) await fetch('/v1/attendance/kiosk/deactivate', { method: 'POST', headers: { 'X-Kiosk-Token': token } }).catch(() => {});
    await refresh();
  }

  async function revokeAll() {
    const ask = window.appConfirm || ((m) => Promise.resolve(window.confirm(m)));
    if (!(await ask('¿Desactivar TODOS los checadores del restaurante? Tendrás que activarlos de nuevo en cada tablet.'))) return;
    try {
      const r = await fetch('/v1/attendance/kiosk/revoke-all', { method: 'POST' });
      const j = await r.json().catch(() => ({}));
      localStorage.removeItem(KEY);
      await refresh();
      say(r.ok ? 'Se desactivaron todos los checadores.' : (j.message || 'No se pudo revocar.'), r.ok);
    } catch { say('Sin conexión. Intenta de nuevo.', false); }
  }

  document.addEventListener('DOMContentLoaded', () => {
    if (!$('kioskCard')) return;
    $('btnKioskActivate').addEventListener('click', activate);
    $('btnKioskDeactivate').addEventListener('click', deactivate);
    $('btnKioskRevokeAll').addEventListener('click', revokeAll);
    refresh();
  });
})();
