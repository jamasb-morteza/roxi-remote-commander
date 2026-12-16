import { useCallback, useEffect, useState } from 'react';

export type PanelThemeId = 'default' | 'blue-ink' | 'olive-stone' | 'muted-plum';

export interface PanelThemeSwatch {
    label: string;
    hex: string;
}

export interface PanelThemeOption {
    id: PanelThemeId;
    name: string;
    faName: string;
    description: string;
    preview: {
        bg: string;
        card: string;
        primary: string;
        secondary: string;
        accent: string;
        border: string;
    };
    swatches: PanelThemeSwatch[];
}

export const THEME_STORAGE_KEY = 'roxi:panel-theme';
export const GRID_STORAGE_KEY = 'roxi:panel-grid';
const THEME_CHANGE_EVENT = 'roxi:panel-theme-change';

export const PANEL_THEMES: PanelThemeOption[] = [
    {
        id: 'blue-ink',
        name: 'Blue Fountain Ink',
        faName: 'خودنویس آبی',
        description: 'Engineering paper & classic Prussian blue ink — cool, readable, and calm.',
        preview: {
            bg: '#F4F6F8',
            card: '#FAFBFD',
            primary: '#2B4C7E',
            secondary: '#5C6773',
            accent: '#C9A24B',
            border: '#D8E0E8',
        },
        swatches: [
            { label: 'Background', hex: '#F4F6F8' },
            { label: 'Primary', hex: '#2B4C7E' },
            { label: 'Secondary', hex: '#5C6773' },
            { label: 'Accent', hex: '#C9A24B' },
            { label: 'Border', hex: '#D8E0E8' },
        ],
    },
    {
        id: 'olive-stone',
        name: 'Studio Olive & Stone',
        faName: 'زیتونی سنگی',
        description: 'Japanese stationery inspired stone neutral & deep moss — grounded and soft on the eyes.',
        preview: {
            bg: '#F3F4F2',
            card: '#FAFBFA',
            primary: '#3A4D39',
            secondary: '#6B818C',
            accent: '#B89B5E',
            border: '#D9DDD7',
        },
        swatches: [
            { label: 'Background', hex: '#F3F4F2' },
            { label: 'Primary', hex: '#3A4D39' },
            { label: 'Secondary', hex: '#6B818C' },
            { label: 'Accent', hex: '#B89B5E' },
            { label: 'Border', hex: '#D9DDD7' },
        ],
    },
    {
        id: 'muted-plum',
        name: 'Drafting Slate & Muted Plum',
        faName: 'آلویی دودی',
        description: 'Soft silver drafting paper with muted plum & matte cobalt highlights.',
        preview: {
            bg: '#F6F6F8',
            card: '#FCFCFE',
            primary: '#7A5C75',
            secondary: '#2F343A',
            accent: '#5B7FA6',
            border: '#DFE1E6',
        },
        swatches: [
            { label: 'Background', hex: '#F6F6F8' },
            { label: 'Ink / Slate', hex: '#2F343A' },
            { label: 'Muted Plum', hex: '#7A5C75' },
            { label: 'Matte Cobalt', hex: '#5B7FA6' },
            { label: 'Border', hex: '#DFE1E6' },
        ],
    },
    {
        id: 'default',
        name: 'Classic Neutral',
        faName: 'پیش‌فرض کلاسیک',
        description: 'Original clean monochrome light workspace.',
        preview: {
            bg: '#FFFFFF',
            card: '#FFFFFF',
            primary: '#171717',
            secondary: '#737373',
            accent: '#E5E5E5',
            border: '#E5E5E5',
        },
        swatches: [
            { label: 'Background', hex: '#FFFFFF' },
            { label: 'Primary', hex: '#171717' },
            { label: 'Muted', hex: '#737373' },
            { label: 'Surface', hex: '#F5F5F5' },
            { label: 'Border', hex: '#E5E5E5' },
        ],
    },
];

const VALID_THEMES = new Set<PanelThemeId>(['default', 'blue-ink', 'olive-stone', 'muted-plum']);

export function isValidPanelTheme(value: string | null | undefined): value is PanelThemeId {
    return Boolean(value && VALID_THEMES.has(value as PanelThemeId));
}

export function getStoredTheme(): PanelThemeId {
    if (typeof window === 'undefined') return 'default';
    try {
        const stored = window.localStorage.getItem(THEME_STORAGE_KEY);
        return isValidPanelTheme(stored) ? stored : 'default';
    } catch {
        return 'default';
    }
}

export function getStoredGrid(): boolean {
    if (typeof window === 'undefined') return false;
    try {
        return window.localStorage.getItem(GRID_STORAGE_KEY) === '1';
    } catch {
        return false;
    }
}

export function applyThemeToDom(theme: PanelThemeId): void {
    if (typeof document === 'undefined') return;
    if (theme === 'default') {
        document.documentElement.removeAttribute('data-theme');
    } else {
        document.documentElement.setAttribute('data-theme', theme);
    }
}

export function applyGridToDom(enabled: boolean): void {
    if (typeof document === 'undefined') return;
    if (enabled) {
        document.documentElement.setAttribute('data-grid', 'on');
    } else {
        document.documentElement.removeAttribute('data-grid');
    }
}

export function initPanelTheme(): void {
    applyThemeToDom(getStoredTheme());
    applyGridToDom(getStoredGrid());
}

export function setPanelTheme(theme: PanelThemeId): void {
    applyThemeToDom(theme);
    if (typeof window !== 'undefined') {
        try {
            window.localStorage.setItem(THEME_STORAGE_KEY, theme);
        } catch {
            // Ignore storage quota / private-mode errors
        }
        window.dispatchEvent(new CustomEvent(THEME_CHANGE_EVENT));
    }
}

export function setPanelGrid(enabled: boolean): void {
    applyGridToDom(enabled);
    if (typeof window !== 'undefined') {
        try {
            window.localStorage.setItem(GRID_STORAGE_KEY, enabled ? '1' : '0');
        } catch {
            // Ignore storage quota / private-mode errors
        }
        window.dispatchEvent(new CustomEvent(THEME_CHANGE_EVENT));
    }
}

export function usePanelTheme() {
    const [theme, setThemeState] = useState<PanelThemeId>(() => getStoredTheme());
    const [gridEnabled, setGridState] = useState<boolean>(() => getStoredGrid());

    useEffect(() => {
        const sync = () => {
            const nextTheme = getStoredTheme();
            const nextGrid = getStoredGrid();
            applyThemeToDom(nextTheme);
            applyGridToDom(nextGrid);
            setThemeState(nextTheme);
            setGridState(nextGrid);
        };

        sync();
        window.addEventListener(THEME_CHANGE_EVENT, sync);
        window.addEventListener('storage', sync);
        return () => {
            window.removeEventListener(THEME_CHANGE_EVENT, sync);
            window.removeEventListener('storage', sync);
        };
    }, []);

    const updateTheme = useCallback((next: PanelThemeId) => {
        setPanelTheme(next);
        setThemeState(next);
    }, []);

    const updateGrid = useCallback((enabled: boolean) => {
        setPanelGrid(enabled);
        setGridState(enabled);
    }, []);

    return {
        theme,
        setTheme: updateTheme,
        gridEnabled,
        setGridEnabled: updateGrid,
    };
}
