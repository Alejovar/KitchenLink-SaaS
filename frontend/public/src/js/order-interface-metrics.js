// Ocultar el Toast automáticamente después de 3.5 segundos
        setTimeout(() => {
            const toast = document.getElementById('ab-toast');
            if(toast) {
                toast.style.opacity = '0'; // Efecto de desvanecimiento
                setTimeout(() => toast.remove(), 500); // Lo borra del HTML al terminar
            }
        }, 3500);

        // Guardamos el tiempo exacto en que la interfaz terminó de cargar
        const viewStartTime = Date.now();

        function registerABClick(version, targetUrl) {
            const clickTime = Date.now();
            const elapsedSeconds = ((clickTime - viewStartTime) / 1000).toFixed(2);
            
            console.log(`[Métrica] Navegación: ${elapsedSeconds} segundos`);

            window.location.href = targetUrl;
        }

document.getElementById('btn-back-tables').addEventListener('click', () =>
    registerABClick('B', window.KL.user?.role === 'manager' ? '/app/manager_dashboard' : '/app/orders')
);
