document.addEventListener('DOMContentLoaded', () => {
  const form = document.getElementById('loginForm');
  if (!form) return;
  form.addEventListener('submit', async event => {
    event.preventDefault();
    const error = document.getElementById('loginError');
    const button = form.querySelector('button[type="submit"]');
    button.disabled = true;
    try {
      const KL = await window.KL.ready;
      const c = await KL.config();
      const data = await KL.auth.login(c.tenant_slug, document.getElementById('user').value, document.getElementById('password').value);
      if (!/^\/(?!\/)/.test(data.redirect)) throw new Error('Destino de acceso inválido');
      location.href = data.redirect;
    } catch (cause) { error.textContent = cause.message; button.disabled = false; }
  });
});
