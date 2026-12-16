import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';
import { initPanelTheme } from '@/lib/theme';

initPanelTheme();

void createInertiaApp({
    serverHead: true,
    progress: {
        color: '#F53003',
    },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
