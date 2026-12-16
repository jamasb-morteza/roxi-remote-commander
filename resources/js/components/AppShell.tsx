import { Link, router } from '@inertiajs/react';
import { BookOpen, ChevronRight, LogIn, LogOut, Moon, Settings, Sun } from 'lucide-react';
import { type ReactNode, useState } from 'react';
import { SettingsSheet } from '@/components/SettingsSheet';
import { Button } from '@/components/ui/button';
import { Toaster } from '@/components/ui/sonner';
import { usePanelTheme } from '@/lib/theme';
import { cn } from '@/lib/utils';
import roxiIcon from '../../images/roxicommander-icon-transparent.png';

export type BreadcrumbItem = {
    label: string;
    href?: string;
};

export type TopNavItem = {
    label: string;
    href: string;
    active?: boolean;
    icon?: ReactNode;
    badge?: string | number;
};

export function AppShell({
    breadcrumbs = [],
    title,
    subtitle,
    badges,
    actions,
    navItems,
    children,
    maxWidth = 'max-w-5xl',
    authenticated = true,
    activeHeaderLink,
}: {
    breadcrumbs?: BreadcrumbItem[];
    title?: ReactNode;
    subtitle?: ReactNode;
    badges?: ReactNode;
    actions?: ReactNode;
    navItems?: TopNavItem[];
    children: ReactNode;
    maxWidth?: string;
    authenticated?: boolean;
    activeHeaderLink?: 'docs';
}) {
    const [settingsOpen, setSettingsOpen] = useState(false);
    const { isDark, toggleDark } = usePanelTheme();

    return (
        <div className="roxi-shell-canvas min-h-screen bg-background text-foreground flex flex-col">
            <header className="sticky top-0 z-30 border-b bg-card/90 backdrop-blur supports-[backdrop-filter]:bg-card/80">
                <div className={cn('mx-auto flex h-14 items-center justify-between gap-4 px-4 sm:px-6', maxWidth)}>
                    <div className="flex min-w-0 items-center gap-2">
                        <Link
                            href={authenticated ? '/dashboard' : '/'}
                            className="flex shrink-0 items-center gap-2 font-semibold tracking-tight hover:opacity-80 transition-opacity"
                        >
                            <img
                                src={roxiIcon}
                                alt="Roxi Commander"
                                className="size-7 shrink-0 rounded-lg object-contain"
                            />
                            <span className="hidden sm:inline text-sm">Roxi Commander</span>
                        </Link>

                        {breadcrumbs.length > 0 && (
                            <nav aria-label="Breadcrumb" className="flex min-w-0 items-center gap-1 text-sm">
                                {breadcrumbs.map((item, idx) => {
                                    const isLast = idx === breadcrumbs.length - 1;
                                    return (
                                        <span key={`${item.label}-${idx}`} className="flex min-w-0 items-center gap-1">
                                            <ChevronRight className="size-3.5 shrink-0 text-muted-foreground/60" />
                                            {item.href && !isLast ? (
                                                <Link
                                                    href={item.href}
                                                    className="truncate text-muted-foreground hover:text-foreground transition-colors"
                                                >
                                                    {item.label}
                                                </Link>
                                            ) : (
                                                <span className="truncate font-medium text-foreground">
                                                    {item.label}
                                                </span>
                                            )}
                                        </span>
                                    );
                                })}
                            </nav>
                        )}
                    </div>

                    <div className="flex shrink-0 items-center gap-1.5">
                        <Button
                            type="button"
                            variant="ghost"
                            size="icon"
                            className="size-8 text-muted-foreground hover:text-foreground"
                            onClick={toggleDark}
                            aria-label={isDark ? 'Switch to light mode' : 'Switch to dark mode'}
                            title={isDark ? 'Switch to light mode' : 'Switch to dark mode'}
                        >
                            {isDark ? <Sun className="size-4" /> : <Moon className="size-4" />}
                        </Button>

                        <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            className="text-muted-foreground hover:text-foreground"
                            onClick={() => setSettingsOpen(true)}
                        >
                            <Settings className="size-4" />
                            <span className="hidden sm:inline">Settings</span>
                        </Button>

                        <Link href="/docs">
                            <Button
                                variant={activeHeaderLink === 'docs' ? 'secondary' : 'ghost'}
                                size="sm"
                                className={cn(
                                    activeHeaderLink === 'docs'
                                        ? 'text-foreground'
                                        : 'text-muted-foreground hover:text-foreground',
                                )}
                            >
                                <BookOpen className="size-4" />
                                <span>Docs</span>
                            </Button>
                        </Link>

                        {authenticated ? (
                            <Button
                                variant="ghost"
                                size="sm"
                                className="text-muted-foreground hover:text-foreground"
                                onClick={() => router.post('/logout')}
                            >
                                <LogOut className="size-4" />
                                <span className="hidden sm:inline">Sign out</span>
                            </Button>
                        ) : (
                            <Link href="/login">
                                <Button variant="default" size="sm">
                                    <LogIn className="size-4" />
                                    <span>Sign in</span>
                                </Button>
                            </Link>
                        )}
                    </div>
                </div>
            </header>

            {(title || navItems) && (
                <div className="border-b bg-card/80">
                    <div className={cn('mx-auto px-4 sm:px-6 pt-6', navItems ? 'pb-0' : 'pb-6', maxWidth)}>
                        {title && (
                            <div className="flex flex-wrap items-start justify-between gap-4">
                                <div className="min-w-0 space-y-1.5">
                                    <div className="flex flex-wrap items-center gap-2.5">
                                        <h1 className="text-2xl font-semibold tracking-tight">{title}</h1>
                                        {badges}
                                    </div>
                                    {subtitle && (
                                        <p className="text-sm text-muted-foreground max-w-2xl leading-relaxed">
                                            {subtitle}
                                        </p>
                                    )}
                                </div>
                                {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
                            </div>
                        )}

                        {navItems && navItems.length > 0 && (
                            <nav className="mt-5 -mb-px flex gap-1 overflow-x-auto" aria-label="Section navigation">
                                {navItems.map((item) => (
                                    <Link
                                        key={item.href}
                                        href={item.href}
                                        className={cn(
                                            'inline-flex items-center gap-2 whitespace-nowrap border-b-2 px-3 py-2.5 text-sm font-medium transition-colors',
                                            item.active
                                                ? 'border-primary text-foreground'
                                                : 'border-transparent text-muted-foreground hover:border-border hover:text-foreground',
                                        )}
                                    >
                                        {item.icon}
                                        <span>{item.label}</span>
                                        {item.badge !== undefined && (
                                            <span className="rounded-full bg-muted px-1.5 py-0.5 text-[11px] font-medium text-muted-foreground">
                                                {item.badge}
                                            </span>
                                        )}
                                    </Link>
                                ))}
                            </nav>
                        )}
                    </div>
                </div>
            )}

            <main className={cn('mx-auto w-full flex-1 px-4 sm:px-6 py-6 sm:py-8 space-y-6', maxWidth)}>
                {children}
            </main>
            <SettingsSheet open={settingsOpen} onOpenChange={setSettingsOpen} />
            <Toaster />
        </div>
    );
}
