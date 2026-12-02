// Actualizar fecha y hora
    function updateDateTime() {
        const now = new Date();
        
        // Formatear hora
        const hours = String(now.getHours()).padStart(2, '0');
        const minutes = String(now.getMinutes()).padStart(2, '0');
        const seconds = String(now.getSeconds()).padStart(2, '0');
        document.getElementById('time').textContent = `${hours}:${minutes}:${seconds}`;
        
        // Formatear fecha
        const options = { 
            weekday: 'long', 
            year: 'numeric', 
            month: 'long', 
            day: 'numeric' 
        };
        const dateString = now.toLocaleDateString('es-ES', options);
        document.getElementById('date').textContent = dateString;
    }

    // Actualizar cada segundo
    updateDateTime();
    setInterval(updateDateTime, 1000);

    // Crear partículas flotantes (40 partículas)
    const particlesContainer = document.getElementById('particles');
    const particleCount = 40;
    const sizes = ['small', 'medium'];

    for (let i = 0; i < particleCount; i++) {
        const particle = document.createElement('div');
        particle.className = `particle ${sizes[Math.floor(Math.random() * sizes.length)]}`;
        particle.style.left = Math.random() * 100 + '%';
        particle.style.animationDelay = Math.random() * 15 + 's';
        particle.style.animationDuration = (Math.random() * 10 + 10) + 's';
        particlesContainer.appendChild(particle);
    }

    // Crear estrellas parpadeantes (25 estrellas)
    const starsContainer = document.getElementById('stars');
    const starCount = 25;

    for (let i = 0; i < starCount; i++) {
        const star = document.createElement('div');
        star.className = 'star';
        star.style.left = Math.random() * 100 + '%';
        star.style.top = Math.random() * 100 + '%';
        star.style.animationDelay = Math.random() * 3 + 's';
        star.style.animationDuration = (Math.random() * 2 + 2) + 's';
        starsContainer.appendChild(star);
    }

    // Efecto de paralaje suave con el mouse
    document.addEventListener('mousemove', (e) => {
        const card = document.getElementById('lockCard');
        const x = (e.clientX / window.innerWidth - 0.5) * 15;
        const y = (e.clientY / window.innerHeight - 0.5) * 15;
        
        card.style.transform = `
            perspective(1500px) 
            rotateY(${x}deg) 
            rotateX(${-y}deg)
            translateY(-8px)
        `;
    });

    // Restaurar posición
    document.addEventListener('mouseleave', () => {
        const card = document.getElementById('lockCard');
        card.style.transform = 'perspective(1500px) rotateY(0) rotateX(0)';
    });

    // Función para desbloquear con animación
    const unlock = () => {
        const card = document.getElementById('lockCard');
        const datetime = document.querySelector('.datetime-container');
        
        card.style.animation = 'none';
        card.style.transform = 'scale(0.9)';
        card.style.opacity = '0';
        card.style.filter = 'blur(10px)';
        
        datetime.style.transform = 'translateY(-30px)';
        datetime.style.opacity = '0';
        
        setTimeout(() => {
            window.location.href = 'login.php';
        }, 400);
    };

    // Event listeners
    document.addEventListener('DOMContentLoaded', () => {
        document.body.addEventListener('click', unlock);
        document.addEventListener('keydown', unlock);
    });

    // Efecto de ripple al hacer clic
    document.body.addEventListener('click', (e) => {
        const ripple = document.createElement('div');
        ripple.style.position = 'fixed';
        ripple.style.left = e.clientX + 'px';
        ripple.style.top = e.clientY + 'px';
        ripple.style.width = '10px';
        ripple.style.height = '10px';
        ripple.style.borderRadius = '50%';
        ripple.style.border = '3px solid var(--primary-purple)';
        ripple.style.opacity = '1';
        ripple.style.pointerEvents = 'none';
        ripple.style.animation = 'rippleExpand 0.8s ease-out forwards';
        ripple.style.zIndex = '9999';
        document.body.appendChild(ripple);
        
        setTimeout(() => ripple.remove(), 800);
    });
