window.isManagerMode = true;
        window.currentUserRole = (JSON.parse(sessionStorage.getItem('kl-session') || 'null')?.user?.role_id) ?? 1;
