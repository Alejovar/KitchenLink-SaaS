window.KL.ready.then(async KL => {
  const number = Number(new URLSearchParams(location.search).get('table'));
  if (!Number.isInteger(number) || number < 1) { location.replace('/src/php/orders.php'); return; }
  document.querySelectorAll('[data-table-number]').forEach(el => el.textContent = number);
  document.title = `Ordenando Mesa #${number} | KitchenLink`;
  const target = document.getElementById('categoryList');
  try {
    const response = await fetch('/v1/orders/menu/categories');
    const data = await response.json();
    target.replaceChildren();
    (data.categories || []).sort((a, b) => a.display_order - b.display_order).forEach((category, i) => {
      const a = document.createElement('a'); a.href = '#'; a.className = 'category-item' + (i ? '' : ' active');
      a.dataset.categoryId = category.category_id; a.textContent = category.category_name; target.appendChild(a);
    });
  } catch (error) { console.error(error); }
});
