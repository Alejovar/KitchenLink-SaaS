// /src/js/notifications.js

document.addEventListener('DOMContentLoaded', () => {
    const notificationContainer = document.getElementById('notification-container');
    if (!notificationContainer) return;

    // Función para mostrar la alerta visual (sin cambios)
    function showNotification(message) {
        const alert = document.createElement('div');
        alert.className = 'toast-alert';
        alert.innerHTML = `<i class="fas fa-bell"></i> <div>${message}</div>`;
        notificationContainer.appendChild(alert);

        requestAnimationFrame(() => {
            alert.classList.add('show');
        });

        setTimeout(() => {
            alert.classList.remove('show');
            alert.classList.add('hide');
            alert.addEventListener('transitionend', () => alert.remove());
        }, 5000);
    }

    // Consulta de notificaciones
    async function checkNotifications() {
        try {
            const response = await fetch('/v1/orders/notifications');
            
            if (!response.ok) {
                const data = await response.json().catch(() => null);
                console.error(data?.message || 'Error al contactar el servidor de notificaciones.', response.status);
                return;
            }

            const notifications = await response.json();

            if (notifications.length > 0) {
                notifications.forEach(notification => {
                    showNotification(notification.message);
                });
            }
        } catch (error) {
            console.error('Fallo en la conexión de notificaciones:', error);
        }
    }

    // Inicia el ciclo de revisiones
    checkNotifications();
    window.KL.onRealtime(['item.status_changed'], checkNotifications, 7000); 
});
