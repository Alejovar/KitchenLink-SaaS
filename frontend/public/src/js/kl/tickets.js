const money = value => new Intl.NumberFormat('es-MX', { style: 'currency', currency: 'MXN' }).format(Number(value) || 0);
function line(parent, label, value) { if (value == null) return; const row = document.createElement('p'); row.className = 'total-row'; const a = document.createElement('span'), b = document.createElement('span'); a.textContent = label; b.textContent = String(value); row.append(a, b); parent.appendChild(row); }
function heading(parent, text) { const node = document.createElement('h1'); node.textContent = text; parent.appendChild(node); }
export function render(kind, payload) {
  const data = payload.data || payload;
  const page = document.createElement('article'); page.className = 'ticket-container';
  const titles = { final: 'Ticket de venta', prebill: 'Orden de Cuenta (Pre-Ticket)', attendance: 'Comprobante de asistencia', shift: 'Reporte de Turno (Corte Z)', server: 'Reporte de Mesero' };
  const head = document.createElement('header'); head.className = 'ticket-header'; page.appendChild(head);
  heading(head, data.header?.restaurant_name || (kind === 'shift' || kind === 'server' ? titles[kind] : 'KitchenLink'));
  line(head, '', titles[kind] || 'Ticket');
  line(head, 'Folio', data.header?.order_id || data.header?.sale_id || data.sale_id || data.record_id);
  line(head, 'Fecha', data.header?.date || data.date || data.timestamp || new Date().toLocaleString('es-MX'));
  line(head, 'Mesa', data.header?.table_number || data.table_number);
  line(head, 'Atendió', data.header?.server_name || data.server_name || data.user_name);
  line(head, 'Tipo', data.type);
  const items = data.items || data.details || [];
  if (items.length) {
    const table = document.createElement('table'), body = document.createElement('tbody');
    const header = document.createElement('tr'); for (const label of ['#', 'Descripción', 'Total']) { const th = document.createElement('th'); th.textContent = label; header.appendChild(th); }
    table.append(header, body); page.appendChild(table);
    for (const item of items) { const row = document.createElement('tr'); for (const text of [item.quantity || 1, `${item.product_name || item.name || ''}${item.modifier_name ? ` (${item.modifier_name})` : ''}`, money(item.total || (item.quantity || 1) * (item.price_at_order || item.price || 0))]) { const cell = document.createElement('td'); cell.textContent = text; row.appendChild(cell); } body.appendChild(row); }
  }
  const totals = data.totals || data;
  const summary = document.createElement('section'); summary.className = 'ticket-summary-payments'; page.appendChild(summary);
  line(summary, 'Subtotal', totals.subtotal != null ? money(totals.subtotal) : totals.subtotal_items != null ? money(totals.subtotal_items) : null);
  line(summary, 'Descuento', totals.discount != null ? money(totals.discount) : null);
  line(summary, 'IVA', totals.tax != null ? money(totals.tax) : null);
  line(summary, 'Propina tarjeta', totals.tip_card != null ? money(totals.tip_card) : null);
  line(summary, 'TOTAL', money(totals.grand_total_paid ?? totals.grand_total ?? totals.total ?? data.total));
  if (Array.isArray(data.payments)) for (const payment of data.payments) line(summary, payment.method, money(payment.amount));
  else if (data.payments) for (const [method, amount] of Object.entries(data.payments)) line(summary, method, money(amount));
  if (kind === 'shift') {
    line(head, 'Turno', data.shift_id);
    line(summary, 'Número de ventas', totals.sales_count);
    line(summary, 'Propinas tarjeta', totals.card_tips != null ? money(totals.card_tips) : null);
    for (const [label, key] of [['Fondo inicial','starting_cash'],['Ventas en efectivo','total_cash_sales'],['Efectivo esperado','expected_cash_total'],['Efectivo contado','manual_cash_total'],['Diferencia','difference']]) line(summary, label, data.cash_report?.[key] != null ? money(data.cash_report[key]) : null);
  }
  if (kind === 'server') {
    line(head, 'Turno', data.shift_id); line(head, 'Mesero', data.server_name);
    line(summary, 'Número de ventas', data.sales_count);
    line(summary, 'Propinas tarjeta', data.card_tips != null ? money(data.card_tips) : null);
    line(summary, 'Deducción', data.deduction_amount != null ? money(data.deduction_amount) : null);
    line(summary, 'Pago a mesero', data.final_payout != null ? money(data.final_payout) : null);
  }
  if (data.comment) line(summary, 'Comentario', data.comment);
  const foot = document.createElement('footer'); foot.className = 'ticket-footer'; foot.textContent = kind === 'shift' || kind === 'server' ? '-- Fin del Reporte --' : '¡Gracias por su visita!'; page.appendChild(foot);
  return page;
}
export function open(kind, data) {
  const win = window.open('', '_blank', 'width=700,height=800,scrollbars=yes,resizable=yes');
  if (!win) return;
  win.document.title = 'KitchenLink - Ticket';
  const style = win.document.createElement('style'); style.textContent = 'body{font:14px monospace;max-width:340px;margin:20px auto}.ticket-header,.ticket-footer{text-align:center}.total-row{display:flex;justify-content:space-between;border-bottom:1px dashed #aaa;padding:5px}table{width:100%}td:last-child{text-align:right}';
  win.document.head.appendChild(style); win.document.body.appendChild(win.document.importNode(render(kind, data), true));
  const button = win.document.createElement('button'); button.textContent = 'Imprimir'; button.onclick = () => win.print(); win.document.body.appendChild(button);
}
