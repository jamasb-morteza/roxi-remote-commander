import { useCallback, useEffect, useState } from 'react';

export type PanelThemeId = 'default' | 'blue-ink' | 'olive-stone' | 'muted-plum';
export type AppearanceMode = 'light' | 'dark' | 'system';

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
    darkPreview: {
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
export const APPEARANCE_STORAGE_KEY = 'roxi:panel-appearance';
export const GRID_STORAGE_KEY = 'roxi:panel-grid';
const THEME_CHANGE_EVENT = 'roxi:panel-theme-change';

export const DEFAULT_PANEL_THEME: PanelThemeId = 'blue-ink';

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
        darkPreview: {
            bg: '#11161D',
            card: '#171E28',
            primary: '#7BA4DB',
            secondary: '#95A4B8',
            accent: '#D8B668',
            border: '#263140',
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
        darkPreview: {
            bg: '#131613',
            card: '#1A1F1A',
            primary: '#8CB08A',
            secondary: '#89A1AD',
            accent: '#CFB579',
            border: '#2A322A',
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
        darkPreview: {
            bg: '#141418',
            card: '#1C1C22',
            primary: '#C29EBE',
            secondary: '#9EA3B0',
            accent: '#89AED4',
            border: '#2E2F38',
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
        description: 'Original clean monochrome workspace.',
        preview: {
            bg: '#FFFFFF',
            card: '#FFFFFF',
            primary: '#171717',
            secondary: '#737373',
            accent: '#E5E5E5',
            border: '#E5E5E5',
        },
        darkPreview: {
            bg: '#141414',
            card: '#1D1D1D',
            primary: '#FAFAFA',
            secondary: '#A3A3A3',
            accent: '#2E2E2E',
            border: '#2E2E2E',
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
const VALID_APPEARANCES = new Set<AppearanceMode>(['light', 'dark', 'system']);

export function isValidPanelTheme(value: string | null | undefined): value is PanelThemeId {
    return Boolean(value && VALID_THEMES.has(value as PanelThemeId));
}

export function isValidAppearance(value: string | null | undefined): value is AppearanceMode {
    return Boolean(value && VALID_APPEARANCES.has(value as AppearanceMode));
}

export function getStoredTheme(): PanelThemeId {
    if (typeof window === 'undefined') return DEFAULT_PANEL_THEME;
    try {
        const stored = window.localStorage.getItem(THEME_STORAGE_KEY);
        return isValidPanelTheme(stored) ? stored : DEFAULT_PANEL_THEME;
    } catch {
        return DEFAULT_PANEL_THEME;
    }
}

export function getStoredAppearance(): AppearanceMode {
    if (typeof window === 'undefined') return 'system';
    try {
        const stored = window.localStorage.getItem(APPEARANCE_STORAGE_KEY);
        return isValidAppearance(stored) ? stored : 'system';
    } catch {
        return 'system';
    }
}

export function resolveIsDark(appearance: AppearanceMode): boolean {
    if (appearance === 'dark') return true;
    if (appearance === 'light') return false;
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
    return window.matchMedia('(prefers-color-scheme: dark)').matches;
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

export function applyAppearanceToDom(appearance: AppearanceMode): boolean {
    const isDark = resolveIsDark(appearance);
    if (typeof document !== 'undefined') {
        document.documentElement.classList.toggle('dark', isDark);
        document.documentElement.style.colorScheme = isDark ? 'dark' : 'light';
    }
    return isDark;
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
    applyAppearanceToDom(getStoredAppearance());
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

export function setPanelAppearance(appearance: AppearanceMode): void {
    applyAppearanceToDom(appearance);
    if (typeof window !== 'undefined') {
        try {
            window.localStorage.setItem(APPEARANCE_STORAGE_KEY, appearance);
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
    const [appearance, setAppearanceState] = useState<AppearanceMode>(() => getStoredAppearance());
    const [isDark, setIsDark] = useState<boolean>(() => resolveIsDark(getStoredAppearance()));
    const [gridEnabled, setGridState] = useState<boolean>(() => getStoredGrid());

    useEffect(() => {
        const sync = () => {
            const nextTheme = getStoredTheme();
            const nextAppearance = getStoredAppearance();
            const nextGrid = getStoredGrid();
            applyThemeToDom(nextTheme);
            const resolvedDark = applyAppearanceToDom(nextAppearance);
            applyGridToDom(nextGrid);
            setThemeState(nextTheme);
            setAppearanceState(nextAppearance);
            setIsDark(resolvedDark);
            setGridState(nextGrid);
        };

        sync();
        window.addEventListener(THEME_CHANGE_EVENT, sync);
        window.addEventListener('storage', sync);

        const media =
            typeof window.matchMedia === 'function' ? window.matchMedia('(prefers-color-scheme: dark)') : null;
        const onMediaChange = () => {
            if (getStoredAppearance() === 'system') {
                const resolvedDark = applyAppearanceToDom('system');
                setIsDark(resolvedDark);
            }
        };
        media?.addEventListener('change', onMediaChange);

        return () => {
            window.removeEventListener(THEME_CHANGE_EVENT, sync);
            window.removeEventListener('storage', sync);
            media?.removeEventListener('change', onMediaChange);
        };
    }, []);

    const updateTheme = useCallback((next: PanelThemeId) => {
        setPanelTheme(next);
        setThemeState(next);
    }, []);

    const updateAppearance = useCallback((next: AppearanceMode) => {
        setPanelAppearance(next);
        setAppearanceState(next);
        setIsDark(resolveIsDark(next));
    }, []);

    const toggleDark = useCallback(() => {
        const next: AppearanceMode = resolveIsDark(getStoredAppearance()) ? 'light' : 'dark';
        setPanelAppearance(next);
        setAppearanceState(next);
        setIsDark(next === 'dark');
    }, []);

    const updateGrid = useCallback((enabled: boolean) => {
        setPanelGrid(enabled);
        setGridState(enabled);
    }, []);

    return {
        theme,
        setTheme: updateTheme,
        appearance,
        setAppearance: updateAppearance,
        isDark,
        toggleDark,
        gridEnabled,
        setGridEnabled: updateGrid,
    };
}
