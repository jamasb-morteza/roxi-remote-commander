import { toast } from '@ui-sdk/react/toast';
import { Check, Grid2X2, Palette, RotateCcw } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
    Sheet,
    SheetContent,
    SheetDescription,
    SheetHeader,
    SheetTitle,
} from '@/components/ui/sheet';
import { PANEL_THEMES, type PanelThemeId, usePanelTheme } from '@/lib/theme';
import { cn } from '@/lib/utils';

export function SettingsSheet({
    open,
    onOpenChange,
}: {
    open: boolean;
    onOpenChange: (open: boolean) => void;
}) {
    const { theme, setTheme, gridEnabled, setGridEnabled } = usePanelTheme();

    const selectTheme = (next: PanelThemeId, label: string) => {
        if (next === theme) return;
        setTheme(next);
        toast.success(`Theme switched to ${label}`);
    };

    const toggleGrid = () => {
        const next = !gridEnabled;
        setGridEnabled(next);
        toast.success(next ? 'Notebook grid enabled' : 'Notebook grid hidden');
    };

    return (
        <Sheet open={open} onOpenChange={onOpenChange} side="right">
            <SheetContent className="w-full sm:max-w-md overflow-y-auto p-6">
                <SheetHeader className="p-0">
                    <SheetTitle className="flex items-center gap-2 text-lg">
                        <Palette className="size-5 text-primary" />
                        Settings
                    </SheetTitle>
                    <SheetDescription>
                        Choose a calm, comfortable color theme for the Roxi Commander panel. Changes apply live and are
                        saved in this browser.
                    </SheetDescription>
                </SheetHeader>

                <div className="mt-6 space-y-6">
                    {/* Theme Palette Selector */}
                    <div className="space-y-3">
                        <div className="flex items-center justify-between gap-2">
                            <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                                Color Theme · تم پنل
                            </span>
                            {theme !== 'default' && (
                                <Button
                                    type="button"
                                    variant="ghost"
                                    size="sm"
                                    className="h-7 px-2 text-xs text-muted-foreground"
                                    onClick={() => selectTheme('default', 'Classic Neutral')}
                                >
                                    <RotateCcw className="size-3.5" />
                                    Reset
                                </Button>
                            )}
                        </div>

                        <div className="space-y-2.5" role="radiogroup" aria-label="Panel color theme">
                            {PANEL_THEMES.map((option) => {
                                const selected = theme === option.id;
                                return (
                                    <button
                                        key={option.id}
                                        type="button"
                                        role="radio"
                                        aria-checked={selected}
                                        onClick={() => selectTheme(option.id, option.name)}
                                        className={cn(
                                            'group w-full rounded-xl border p-3.5 text-left transition-all',
                                            selected
                                                ? 'border-primary bg-primary/[0.05] ring-1 ring-primary/30 shadow-2xs'
                                                : 'border-border bg-card hover:border-primary/40 hover:bg-accent/30',
                                        )}
                                    >
                                        <div className="flex items-start justify-between gap-3">
                                            <div className="min-w-0 space-y-0.5">
                                                <div className="flex flex-wrap items-center gap-2">
                                                    <span className="text-sm font-semibold text-foreground">
                                                        {option.name}
                                                    </span>
                                                    <span
                                                        dir="rtl"
                                                        className="rounded-md bg-muted px-1.5 py-0.5 text-[11px] font-medium text-muted-foreground"
                                                        style={{ fontFamily: "'Vazirmatn', sans-serif" }}
                                                    >
                                                        {option.faName}
                                                    </span>
                                                </div>
                                                <p className="text-xs leading-relaxed text-muted-foreground">
                                                    {option.description}
                                                </p>
                                            </div>
                                            <span
                                                className={cn(
                                                    'mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full border transition-colors',
                                                    selected
                                                        ? 'border-primary bg-primary text-primary-foreground'
                                                        : 'border-input bg-background text-transparent',
                                                )}
                                            >
                                                <Check className="size-3 stroke-[3]" />
                                            </span>
                                        </div>

                                        {/* Mini UI preview + exact color swatches */}
                                        <div className="mt-3 flex items-center justify-between gap-3">
                                            <div
                                                className="flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5"
                                                style={{
                                                    backgroundColor: option.preview.bg,
                                                    borderColor: option.preview.border,
                                                }}
                                                aria-hidden="true"
                                            >
                                                <span
                                                    className="h-3 w-7 rounded-sm"
                                                    style={{ backgroundColor: option.preview.primary }}
                                                />
                                                <span
                                                    className="h-3 w-5 rounded-sm border"
                                                    style={{
                                                        backgroundColor: option.preview.card,
                                                        borderColor: option.preview.border,
                                                    }}
                                                />
                                                <span
                                                    className="size-3 rounded-full"
                                                    style={{ backgroundColor: option.preview.accent }}
                                                />
                                            </div>

                                            <div className="flex items-center gap-1.5">
                                                {option.swatches.map((swatch) => (
                                                    <span
                                                        key={swatch.hex}
                                                        title={`${swatch.label}: ${swatch.hex}`}
                                                        className="size-4 rounded-full border border-black/15 shadow-2xs"
                                                        style={{ backgroundColor: swatch.hex }}
                                                    />
                                                ))}
                                            </div>
                                        </div>
                                    </button>
                                );
                            })}
                        </div>
                    </div>

                    {/* Optional Notebook Grid Surface */}
                    <div className="space-y-2.5 border-t pt-5">
                        <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                            Paper Texture · بافت پس‌زمینه
                        </span>
                        <button
                            type="button"
                            role="switch"
                            aria-checked={gridEnabled}
                            onClick={toggleGrid}
                            className={cn(
                                'flex w-full items-start justify-between gap-3 rounded-xl border p-3.5 text-left transition-all',
                                gridEnabled
                                    ? 'border-primary bg-primary/[0.05] ring-1 ring-primary/25'
                                    : 'border-border bg-card hover:border-primary/40',
                            )}
                        >
                            <div className="flex items-start gap-3">
                                <span
                                    className={cn(
                                        'mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-lg border',
                                        gridEnabled
                                            ? 'border-primary/30 bg-primary text-primary-foreground'
                                            : 'border-border bg-muted text-muted-foreground',
                                    )}
                                >
                                    <Grid2X2 className="size-4" />
                                </span>
                                <div className="space-y-0.5">
                                    <div className="flex flex-wrap items-center gap-2">
                                        <span className="text-sm font-medium text-foreground">
                                            Engineering notebook grid
                                        </span>
                                        <span
                                            dir="rtl"
                                            className="text-[11px] text-muted-foreground"
                                            style={{ fontFamily: "'Vazirmatn', sans-serif" }}
                                        >
                                            کاغذ شطرنجی ملایم
                                        </span>
                                    </div>
                                    <p className="text-xs text-muted-foreground">
                                        Adds faint 24px drafting grid lines to the workspace canvas.
                                    </p>
                                </div>
                            </div>
                            <span
                                className={cn(
                                    'mt-1 inline-flex h-5 w-9 shrink-0 items-center rounded-full p-0.5 transition-colors',
                                    gridEnabled ? 'bg-primary' : 'bg-muted-foreground/30',
                                )}
                            >
                                <span
                                    className={cn(
                                        'size-4 rounded-full bg-white shadow-xs transition-transform',
                                        gridEnabled ? 'translate-x-4' : 'translate-x-0',
                                    )}
                                />
                            </span>
                        </button>
                    </div>
                </div>
            </SheetContent>
        </Sheet>
    );
}
