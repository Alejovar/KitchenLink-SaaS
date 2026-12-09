const KL = await window.KL.ready;
const params = new URLSearchParams(location.search);
const kind = params.get('kind') || 'final';
const status = document.getElementById('status');
try {
  let data;
  if (kind === 'attendance') data = JSON.parse(localStorage.getItem('currentAttendanceTicketData') || 'null');
  else if (kind === 'shift') data = JSON.parse(localStorage.getItem('currentShiftReportData') || 'null');
  else if (kind === 'server') data = JSON.parse(localStorage.getItem('currentServerReportData') || 'null');
  else {
    const key = kind === 'final' ? 'sale_id' : 'order_id';
    const endpoint = kind === 'final' ? `/v1/cashier/sales/${encodeURIComponent(params.get('sale_id'))}` : `/v1/cashier/accounts/${encodeURIComponent(params.get('order_id'))}/ticket`;
    const id = params.get(key);
    if (!id) throw new Error('Falta el folio');
    const response = await fetch(`${endpoint}?${key}=${encodeURIComponent(id)}`);
    data = await response.json();
  }
  if (!data || data.success === false) throw new Error(data?.message || 'No hay datos del ticket');
  status.replaceWith(KL.tickets.render(kind, data));
} catch (error) { status.textContent = error.message; }
