import { Head, Link } from '@inertiajs/react';
import { toast } from '@ui-sdk/react/toast';
import {
    ArrowRight,
    BookOpen,
    Check,
    Copy,
    Cpu,
    Eye,
    FileEdit,
    FolderLock,
    Laptop,
    Lock,
    Monitor,
    Moon,
    Palette,
    Play,
    Server,
    Settings,
    ShieldAlert,
    ShieldCheck,
    Sparkles,
    Sun,
    Terminal,
    Wifi,
} from 'lucide-react';
import { useEffect, useState } from 'react';
import { SettingsSheet } from '@/components/SettingsSheet';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Toaster } from '@/components/ui/sonner';
import { PANEL_THEMES, type PanelThemeId, usePanelTheme } from '@/lib/theme';
import { cn } from '@/lib/utils';
import laravel from '../../images/laravel.svg';
import roxiIcon from '../../images/roxicommander-icon-transparent.png';

interface Props {
    laravelVersion: string;
    registrationOpen: boolean;
}

type Capability = 'read' | 'write' | 'execute';
type DemoActionId = 'read_symbol' | 'apply_batch_edits' | 'run_verify';
type MachineId = 'omarchi' | 'joolio-dev';
type SetupStepId = 0 | 1 | 2;

const LARAVEL_DOCS_URL = 'https://laravel.com/rust/docs';

const DEMO_MACHINES: Record<
    MachineId,
    {
        alias: string;
        label: string;
        os: string;
        root: string;
        latency: string;
    }
> = {
    omarchi: {
        alias: 'omarchi',
        label: 'Work Laptop',
        os: 'Linux · Arch',
        root: '/home/dev/projects/roxi-app',
        latency: '14 ms',
    },
    'joolio-dev': {
        alias: 'joolio-dev',
        label: 'Build Server',
        os: 'Linux · Ubuntu',
        root: '/opt/roxi-remote-commander',
        latency: '8 ms',
    },
};

const DEMO_ACTIONS: Record<
    DemoActionId,
    {
        id: DemoActionId;
        tool: string;
        title: string;
        short: string;
        required: Capability;
        summary: string;
        requestPreview: (machine: string) => string;
        responseLines: (machine: string, root: string) => string[];
    }
> = {
    read_symbol: {
        id: 'read_symbol',
        tool: 'read_symbol',
        title: 'Inspect a single symbol',
        short: 'Read symbol',
        required: 'read',
        summary: 'Pulls just one function with its SHA-256 revision — up to 90% fewer tokens.',
        requestPreview: (machine) =>
            `mcp.call("read_symbol", { machine: "${machine}", path: "src/policy.rs", symbol: "check_grant" })`,
        responseLines: (machine, root) => [
            `{`,
            `  "machine": "${machine}",`,
            `  "workspace": "${root}",`,
            `  "symbol": "check_grant",`,
            `  "lines": "42..61",`,
            `  "revision": "sha256:9f4c...2a18",`,
            `  "tokens_saved": "~88% vs full file"`,
            `}`,
        ],
    },
    apply_batch_edits: {
        id: 'apply_batch_edits',
        tool: 'apply_batch_edits',
        title: 'Apply revision-guarded edit',
        short: 'Atomic edit',
        required: 'write',
        summary: 'Verifies file SHA-256 before writing so stale or conflicting edits never land.',
        requestPreview: (machine) =>
            `mcp.call("apply_batch_edits", { machine: "${machine}", edits: [{ path: "src/policy.rs", revision: "9f4c...2a18" }] })`,
        responseLines: (machine, root) => [
            `{`,
            `  "machine": "${machine}",`,
            `  "workspace": "${root}",`,
            `  "state": "succeeded",`,
            `  "files_updated": 1,`,
            `  "new_revision": "sha256:4b81...e90d",`,
            `  "journal": "committed atomically"`,
            `}`,
        ],
    },
    run_verify: {
        id: 'run_verify',
        tool: 'run_verify',
        title: 'Run structured verifier',
        short: 'Run tests',
        required: 'execute',
        summary: 'Executes cargo/tsc/pytest inside the pinned folder and returns compact diagnostics.',
        requestPreview: (machine) =>
            `mcp.call("run_verify", { machine: "${machine}", kind: "cargo_test", target: "project_workspaces" })`,
        responseLines: (machine, root) => [
            `{`,
            `  "machine": "${machine}",`,
            `  "cwd": "${root}",`,
            `  "verifier": "cargo_test",`,
            `  "passed": 14,`,
            `  "failed": 0,`,
            `  "duration_ms": 1840`,
            `}`,
        ],
    },
};

function buildSetupSteps(origin: string): {
    id: SetupStepId;
    num: string;
    title: string;
    desc: string;
    cmdTitle: string;
    lines: string[];
    copyValue: string;
}[] {
    const installLine = `curl -fsSL ${origin}/commander/install | bash`;
    const mcpEndpoint = `${origin}/api/mcp/projects`;
    return [
        {
            id: 0,
            num: '01',
            title: 'Install & pair in one command',
            desc: 'Downloads the verified native Rust binary, checks SHA-256, and opens a single browser approval page.',
            cmdTitle: 'Terminal · Linux or Windows',
            lines: [
                `$ ${installLine}`,
                '✓ Verified SHA-256 checksum',
                '✓ Installed ~/.local/bin/roxicommander',
                `→ Approve device in browser: ${origin}/connect?code=R8K4...`,
                '✓ Issued 7-day auto-renewing mTLS 1.3 certificate',
            ],
            copyValue: installLine,
        },
        {
            id: 1,
            num: '02',
            title: 'Pick folders & toggle permissions',
            desc: 'Choose Read, Edit, or Execute cards per folder in the web panel, then confirm locally with one short command.',
            cmdTitle: 'Terminal · Local owner confirmation',
            lines: [
                '$ roxicommander allow',
                '╭─ Pending folders for this computer ──────────────────╮',
                '│  ▸ Main App   /home/dev/projects/roxi-app            │',
                '│    Permissions: [Read] [Edit] [Execute]              │',
                '╰──────────────────────────────────────────────────────╯',
                '✓ Folder pinned in owner-policy.json (no restart needed)',
            ],
            copyValue: 'roxicommander allow',
        },
        {
            id: 2,
            num: '03',
            title: 'Connect Claude, ChatGPT, or Gemini',
            desc: 'Point any MCP-compatible AI client to your self-hosted OAuth 2.1 endpoint and start working across machines.',
            cmdTitle: 'MCP Server Endpoint · OAuth 2.1',
            lines: [
                'MCP Server URL:',
                `  ${mcpEndpoint}`,
                '',
                'Auth: OAuth 2.1 + PKCE (no static API keys)',
                'Transport: Outbound mTLS 1.3 · Zero open inbound ports',
            ],
            copyValue: mcpEndpoint,
        },
    ];
}

export default function Welcome({ laravelVersion, registrationOpen }: Props) {
    const { theme, setTheme, isDark, toggleDark } = usePanelTheme();
    const [settingsOpen, setSettingsOpen] = useState(false);

    // Interactive Install Strip OS toggle
    const [installOs, setInstallOs] = useState<'linux' | 'windows'>('linux');
    const [copiedKey, setCopiedKey] = useState<string | null>(null);

    // Interactive Permission & Flow Sandbox state
    const [caps, setCaps] = useState<Record<Capability, boolean>>({
        read: true,
        write: true,
        execute: true,
    });
    const [selectedMachine, setSelectedMachine] = useState<MachineId>('omarchi');
    const [selectedAction, setSelectedAction] = useState<DemoActionId>('apply_batch_edits');
    const [runCounter, setRunCounter] = useState(1);
    const [isPulsing, setIsPulsing] = useState(false);

    // Interactive 3-step setup showcase
    const [activeStep, setActiveStep] = useState<SetupStepId>(0);

    const origin = typeof window !== 'undefined' ? window.location.origin : '<YOUR_SERVER_ORIGIN>';
    const setupSteps = buildSetupSteps(origin);
    const installCmd =
        installOs === 'linux'
            ? `curl -fsSL ${origin}/commander/install | bash`
            : `roxicommander.exe setup ${origin}`;

    const action = DEMO_ACTIONS[selectedAction];
    const machine = DEMO_MACHINES[selectedMachine];
    const isPermitted = caps[action.required];

    useEffect(() => {
        setIsPulsing(true);
        const timer = window.setTimeout(() => setIsPulsing(false), 650);
        return () => window.clearTimeout(timer);
    }, [selectedAction, selectedMachine, caps.read, caps.write, caps.execute, runCounter]);

    const toggleCapability = (cap: Capability) => {
        setCaps((prev) => {
            if (cap === 'read') {
                if (prev.read && (prev.write || prev.execute)) {
                    toast.info('Read stays enabled while Edit or Execute is active.');
                    return prev;
                }
                return { ...prev, read: true };
            }
            const nextVal = !prev[cap];
            return {
                ...prev,
                [cap]: nextVal,
                read: nextVal ? true : prev.read,
            };
        });
    };

    const triggerAction = (id: DemoActionId) => {
        setSelectedAction(id);
        setRunCounter((c) => c + 1);
    };

    const copyText = async (value: string, key: string, label: string) => {
        try {
            await navigator.clipboard.writeText(value);
        } catch {
            const area = document.createElement('textarea');
            area.value = value;
            area.style.position = 'fixed';
            area.style.opacity = '0';
            document.body.appendChild(area);
            area.select();
            document.execCommand('copy');
            document.body.removeChild(area);
        }
        setCopiedKey(key);
        toast.success(`${label} copied`);
        window.setTimeout(() => setCopiedKey((curr) => (curr === key ? null : curr)), 1800);
    };

    const quickThemes = PANEL_THEMES.filter((t) => t.id !== 'default');

    return (
        <div className="roxi-shell-canvas min-h-screen bg-background text-foreground transition-colors duration-300">
            <Head title="Roxi Commander — Calm, safe remote control for your machines" />

            {/* Sticky Studio Header */}
            <header className="sticky top-0 z-30 border-b border-border/80 bg-card/85 backdrop-blur-md">
                <div className="mx-auto flex h-15 max-w-6xl items-center justify-between gap-4 px-4 sm:px-6">
                    <Link
                        href="/"
                        className="flex items-center gap-2.5 font-semibold tracking-tight transition-opacity hover:opacity-85"
                    >
                        <img
                            src={roxiIcon}
                            alt="Roxi Commander"
                            className="size-8 shrink-0 rounded-lg object-contain"
                        />
                        <div className="flex flex-col leading-none">
                            <span className="text-sm font-semibold text-foreground">Roxi Commander</span>
                            <span className="hidden text-[11px] font-normal text-muted-foreground sm:inline">
                                Self-hosted MCP workspace
                            </span>
                        </div>
                    </Link>

                    <nav aria-label="Primary" className="hidden items-center gap-6 text-sm md:flex">
                        <a
                            href="#playground"
                            className="text-muted-foreground transition-colors hover:text-foreground"
                        >
                            Interactive Demo
                        </a>
                        <a href="#setup" className="text-muted-foreground transition-colors hover:text-foreground">
                            How It Works
                        </a>
                        <a href="#security" className="text-muted-foreground transition-colors hover:text-foreground">
                            Security
                        </a>
                        <Link
                            href="/docs"
                            className="inline-flex items-center gap-1.5 text-muted-foreground transition-colors hover:text-foreground"
                        >
                            <BookOpen className="size-3.5" />
                            Docs
                        </Link>
                    </nav>

                    <div className="flex items-center gap-1.5">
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
                            <span className="hidden sm:inline">Theme</span>
                        </Button>

                        <Link href="/login">
                            <Button size="sm" className="shadow-2xs">
                                Sign in
                                <ArrowRight className="size-3.5" />
                            </Button>
                        </Link>
                    </div>
                </div>
            </header>

            <main>
                {/* HERO SECTION */}
                <section className="relative overflow-hidden border-b border-border/70">
                    {/* Calm drafting dot grid + soft palette wash (zero neon) */}
                    <div
                        aria-hidden="true"
                        className="roxi-drafting-paper pointer-events-none absolute inset-0 opacity-75"
                    />
                    <div
                        aria-hidden="true"
                        className="pointer-events-none absolute inset-x-0 top-0 h-72 opacity-50"
                        style={{
                            background:
                                'radial-gradient(60% 100% at 50% 0%, color-mix(in srgb, var(--primary) 13%, transparent) 0%, transparent 75%)',
                        }}
                    />

                    <div className="relative mx-auto max-w-6xl px-4 pb-16 pt-12 sm:px-6 sm:pb-20 sm:pt-18">
                        <div className="mx-auto max-w-3xl text-center roxi-fade-up">
                            {/* Calm live status pill */}
                            <div className="mb-6 inline-flex flex-wrap items-center justify-center gap-2 rounded-full border border-border bg-card/90 px-3.5 py-1.5 text-xs text-muted-foreground shadow-2xs">
                                <span className="relative flex size-2">
                                    <span className="absolute inline-flex size-full animate-ping rounded-full bg-primary/50" />
                                    <span className="relative inline-flex size-2 rounded-full bg-primary" />
                                </span>
                                <span className="font-medium text-foreground">Personal MVP Ready</span>
                                <span className="text-border">·</span>
                                <span>Linux &amp; Windows</span>
                                <span className="text-border">·</span>
                                <span>Outbound mTLS 1.3</span>
                            </div>

                            {/* Editorial Headline with animated hand-drawn underline */}
                            <h1 className="text-4xl font-semibold tracking-tight text-foreground sm:text-5xl lg:text-6xl lg:leading-[1.1]">
                                Give your AI a calm, safe desk on{' '}
                                <span className="relative inline-block font-serif font-normal italic text-primary">
                                    your own machines
                                    <svg
                                        aria-hidden="true"
                                        viewBox="0 0 220 14"
                                        fill="none"
                                        className="pointer-events-none absolute -bottom-1.5 left-0 h-3 w-full"
                                        preserveAspectRatio="none"
                                    >
                                        <path
                                            d="M3 9.5C52 3.2 148 2.8 217 8.8"
                                            stroke="var(--chart-3)"
                                            strokeWidth="3.2"
                                            strokeLinecap="round"
                                            className="roxi-draw-underline"
                                        />
                                    </svg>
                                </span>
                                .
                            </h1>

                            <p className="mx-auto mt-6 max-w-2xl text-base leading-relaxed text-muted-foreground sm:text-lg">
                                Connect laptops and servers without opening a single port. Pick{' '}
                                <strong className="font-medium text-foreground">Read</strong>,{' '}
                                <strong className="font-medium text-foreground">Edit</strong>, or{' '}
                                <strong className="font-medium text-foreground">Execute</strong> per folder — backed by
                                a local fail-closed policy file on every device.
                            </p>

                            {/* Primary CTA Row */}
                            <div className="mt-8 flex flex-wrap items-center justify-center gap-3">
                                <Link href="/login">
                                    <Button size="lg" className="h-11 px-6 shadow-xs">
                                        Open Workspace
                                        <ArrowRight className="size-4" />
                                    </Button>
                                </Link>
                                {registrationOpen && (
                                    <Link href="/register">
                                        <Button size="lg" variant="outline" className="h-11 bg-card px-5">
                                            Create account
                                        </Button>
                                    </Link>
                                )}
                                <Link href="/docs">
                                    <Button size="lg" variant="outline" className="h-11 bg-card px-5">
                                        <BookOpen className="size-4" />
                                        Read Docs
                                    </Button>
                                </Link>
                            </div>

                            {/* Interactive 1-Line Install Command Strip */}
                            <div className="mx-auto mt-8 max-w-2xl rounded-2xl border border-border bg-card/95 p-2 shadow-xs">
                                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/70 px-2 pb-2">
                                    <div className="inline-flex rounded-lg bg-muted p-0.5 text-xs">
                                        <button
                                            type="button"
                                            onClick={() => setInstallOs('linux')}
                                            className={cn(
                                                'rounded-md px-2.5 py-1 font-medium transition-colors',
                                                installOs === 'linux'
                                                    ? 'bg-card text-foreground shadow-2xs'
                                                    : 'text-muted-foreground hover:text-foreground',
                                            )}
                                        >
                                            Linux (1-line installer)
                                        </button>
                                        <button
                                            type="button"
                                            onClick={() => setInstallOs('windows')}
                                            className={cn(
                                                'rounded-md px-2.5 py-1 font-medium transition-colors',
                                                installOs === 'windows'
                                                    ? 'bg-card text-foreground shadow-2xs'
                                                    : 'text-muted-foreground hover:text-foreground',
                                            )}
                                        >
                                            Windows (Native CLI)
                                        </button>
                                    </div>
                                    <span
                                        className="hidden text-sm text-muted-foreground sm:inline"
                                        style={{ fontFamily: "'Caveat', cursive" }}
                                    >
                                        auto-verifies sha256 &amp; starts worker
                                    </span>
                                </div>
                                <div className="flex items-center justify-between gap-3 px-3 py-2.5 text-left">
                                    <code className="overflow-x-auto whitespace-nowrap font-mono text-xs text-foreground sm:text-sm">
                                        <span className="select-none text-muted-foreground">$ </span>
                                        {installCmd}
                                    </code>
                                    <Button
                                        type="button"
                                        variant="secondary"
                                        size="sm"
                                        className="shrink-0"
                                        onClick={() => void copyText(installCmd, 'install', 'Install command')}
                                    >
                                        {copiedKey === 'install' ? (
                                            <>
                                                <Check className="size-3.5" />
                                                Copied
                                            </>
                                        ) : (
                                            <>
                                                <Copy className="size-3.5" />
                                                Copy
                                            </>
                                        )}
                                    </Button>
                                </div>
                            </div>

                            {/* Live Palette & Appearance Bar right in the Hero */}
                            <div className="mt-7 flex flex-wrap items-center justify-center gap-2 text-xs">
                                <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                                    <Palette className="size-3.5" />
                                    Try our calm palettes:
                                </span>
                                {quickThemes.map((opt) => {
                                    const active = theme === opt.id;
                                    const swatch = isDark ? opt.darkPreview : opt.preview;
                                    return (
                                        <button
                                            key={opt.id}
                                            type="button"
                                            onClick={() => setTheme(opt.id as PanelThemeId)}
                                            className={cn(
                                                'inline-flex items-center gap-1.5 rounded-full border px-3 py-1 transition-all',
                                                active
                                                    ? 'border-primary bg-primary/10 font-medium text-foreground shadow-2xs'
                                                    : 'border-border bg-card/80 text-muted-foreground hover:border-primary/40 hover:text-foreground',
                                            )}
                                        >
                                            <span
                                                className="size-2.5 rounded-full border border-black/15"
                                                style={{ backgroundColor: swatch.primary }}
                                            />
                                            <span>
                                                {opt.id === 'muted-plum'
                                                    ? 'Muted Plum'
                                                    : opt.id === 'olive-stone'
                                                      ? 'Olive & Stone'
                                                      : 'Blue Ink'}
                                            </span>
                                        </button>
                                    );
                                })}
                                <button
                                    type="button"
                                    onClick={toggleDark}
                                    className="inline-flex items-center gap-1.5 rounded-full border border-border bg-card/80 px-3 py-1 text-muted-foreground transition-colors hover:border-primary/40 hover:text-foreground"
                                >
                                    {isDark ? (
                                        <Sun className="size-3.5 text-primary" />
                                    ) : (
                                        <Moon className="size-3.5 text-primary" />
                                    )}
                                    <span>{isDark ? 'Light desk' : 'Dark desk'}</span>
                                </button>
                            </div>
                        </div>
                    </div>
                </section>

                {/* INTERACTIVE PLAYGROUND: DUAL-CONTROL PERMISSIONS & ANIMATED FLOW */}
                <section id="playground" className="mx-auto max-w-6xl px-4 py-14 sm:px-6 sm:py-20">
                    <div className="mb-8 flex flex-wrap items-end justify-between gap-4">
                        <div className="max-w-2xl space-y-2">
                            <Badge variant="secondary" className="gap-1.5 font-normal">
                                <Sparkles className="size-3.5 text-primary" />
                                Interactive Sandbox
                            </Badge>
                            <h2 className="text-2xl font-semibold tracking-tight sm:text-3xl">
                                Toggle permissions and watch{' '}
                                <span className="font-serif font-normal italic text-primary">dual-control</span> work
                                live
                            </h2>
                            <p className="text-sm text-muted-foreground">
                                Click the Read, Edit, or Execute cards below, switch between machines, and test an AI
                                tool call. Uncheck a permission to see fail-closed protection stop it at the gate.
                            </p>
                        </div>

                        <div
                            className="roxi-float-gentle hidden rounded-xl border border-dashed border-border bg-card px-3.5 py-2 text-base text-muted-foreground lg:block"
                            style={{ fontFamily: "'Caveat', cursive" }}
                        >
                            Web Grant ∩ owner-policy.json = Effective Access
                        </div>
                    </div>

                    <div className="grid gap-6 lg:grid-cols-12">
                        {/* Left column: Controls (Permission Cards + Machine + Actions) */}
                        <div className="space-y-5 lg:col-span-5">
                            {/* 1. Multiselect Choice Cards */}
                            <div className="rounded-2xl border border-border bg-card p-4 shadow-2xs">
                                <div className="mb-3 flex items-center justify-between">
                                    <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                                        1. Folder Permissions (Multiselect)
                                    </span>
                                    <span className="text-[11px] text-muted-foreground">Click to toggle</span>
                                </div>

                                <div className="grid grid-cols-3 gap-2">
                                    {(
                                        [
                                            { key: 'read', label: 'Read', icon: Eye, desc: 'Inspect & search' },
                                            { key: 'write', label: 'Edit', icon: FileEdit, desc: 'Atomic writes' },
                                            { key: 'execute', label: 'Execute', icon: Terminal, desc: 'Tests & shell' },
                                        ] as const
                                    ).map((item) => {
                                        const Icon = item.icon;
                                        const active = caps[item.key];
                                        return (
                                            <button
                                                key={item.key}
                                                type="button"
                                                role="checkbox"
                                                aria-checked={active}
                                                onClick={() => toggleCapability(item.key)}
                                                className={cn(
                                                    'flex flex-col justify-between rounded-xl border p-3 text-left transition-all',
                                                    active
                                                        ? 'border-primary bg-primary/[0.08] ring-1 ring-primary/25'
                                                        : 'border-border bg-background/60 opacity-75 hover:border-primary/40 hover:opacity-100',
                                                )}
                                            >
                                                <div className="flex items-center justify-between">
                                                    <Icon
                                                        className={cn(
                                                            'size-4',
                                                            active ? 'text-primary' : 'text-muted-foreground',
                                                        )}
                                                    />
                                                    <span
                                                        className={cn(
                                                            'flex size-4 items-center justify-center rounded text-[10px] font-bold transition-colors',
                                                            active
                                                                ? 'bg-primary text-primary-foreground'
                                                                : 'border border-border bg-card text-transparent',
                                                        )}
                                                    >
                                                        ✓
                                                    </span>
                                                </div>
                                                <div className="mt-2.5">
                                                    <div className="text-xs font-semibold text-foreground">
                                                        {item.label}
                                                    </div>
                                                    <div className="text-[11px] text-muted-foreground">{item.desc}</div>
                                                </div>
                                            </button>
                                        );
                                    })}
                                </div>
                            </div>

                            {/* 2. Target Machine Switcher */}
                            <div className="rounded-2xl border border-border bg-card p-4 shadow-2xs">
                                <span className="mb-3 block text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                                    2. Target Machine
                                </span>
                                <div className="grid grid-cols-2 gap-2">
                                    {(Object.keys(DEMO_MACHINES) as MachineId[]).map((id) => {
                                        const m = DEMO_MACHINES[id];
                                        const active = selectedMachine === id;
                                        return (
                                            <button
                                                key={id}
                                                type="button"
                                                onClick={() => setSelectedMachine(id)}
                                                className={cn(
                                                    'flex items-start gap-2.5 rounded-xl border p-3 text-left transition-all',
                                                    active
                                                        ? 'border-primary bg-primary/[0.07] ring-1 ring-primary/25'
                                                        : 'border-border bg-background/60 hover:border-primary/40',
                                                )}
                                            >
                                                {id === 'omarchi' ? (
                                                    <Laptop className="mt-0.5 size-4 shrink-0 text-primary" />
                                                ) : (
                                                    <Server className="mt-0.5 size-4 shrink-0 text-primary" />
                                                )}
                                                <div className="min-w-0">
                                                    <div className="flex items-center gap-1.5">
                                                        <span className="truncate text-xs font-semibold text-foreground">
                                                            {m.alias}
                                                        </span>
                                                        <span className="size-1.5 shrink-0 rounded-full bg-emerald-500" />
                                                    </div>
                                                    <div className="text-[11px] text-muted-foreground">{m.os}</div>
                                                </div>
                                            </button>
                                        );
                                    })}
                                </div>
                            </div>

                            {/* 3. Try an MCP Tool Action */}
                            <div className="rounded-2xl border border-border bg-card p-4 shadow-2xs">
                                <span className="mb-3 block text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                                    3. Send an AI Tool Call
                                </span>
                                <div className="space-y-2">
                                    {(Object.keys(DEMO_ACTIONS) as DemoActionId[]).map((id) => {
                                        const act = DEMO_ACTIONS[id];
                                        const active = selectedAction === id;
                                        const allowed = caps[act.required];
                                        return (
                                            <button
                                                key={id}
                                                type="button"
                                                onClick={() => triggerAction(id)}
                                                className={cn(
                                                    'flex w-full items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 text-left transition-all',
                                                    active
                                                        ? 'border-primary bg-primary/[0.07] ring-1 ring-primary/25'
                                                        : 'border-border bg-background/60 hover:border-primary/40',
                                                )}
                                            >
                                                <div className="min-w-0">
                                                    <div className="flex items-center gap-2">
                                                        <code className="font-mono text-xs font-semibold text-foreground">
                                                            {act.tool}
                                                        </code>
                                                        <span
                                                            className={cn(
                                                                'rounded-full px-1.5 py-0.5 text-[10px] font-medium',
                                                                allowed
                                                                    ? 'bg-primary/15 text-primary'
                                                                    : 'bg-destructive/15 text-destructive',
                                                            )}
                                                        >
                                                            {allowed ? 'allowed' : `needs ${act.required}`}
                                                        </span>
                                                    </div>
                                                    <p className="mt-0.5 text-[11px] text-muted-foreground">
                                                        {act.summary}
                                                    </p>
                                                </div>
                                                <Play
                                                    className={cn(
                                                        'size-3.5 shrink-0 transition-transform',
                                                        active
                                                            ? 'translate-x-0.5 text-primary'
                                                            : 'text-muted-foreground',
                                                    )}
                                                />
                                            </button>
                                        );
                                    })}
                                </div>
                            </div>
                        </div>

                        {/* Right column: Animated Flow Diagram + Live Output Terminal */}
                        <div className="flex flex-col gap-5 lg:col-span-7">
                            {/* Animated Drafting Flow Diagram */}
                            <div className="relative overflow-hidden rounded-2xl border border-border bg-card p-5 shadow-2xs">
                                <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
                                    <div className="flex items-center gap-2 text-xs font-medium text-muted-foreground">
                                        <Wifi className="size-3.5 text-primary" />
                                        Live Route Preview
                                    </div>
                                    <Badge
                                        variant={isPermitted ? 'secondary' : 'destructive'}
                                        className="gap-1.5 text-[11px]"
                                    >
                                        {isPermitted ? (
                                            <>
                                                <ShieldCheck className="size-3.5" />
                                                Authorized · {machine.latency}
                                            </>
                                        ) : (
                                            <>
                                                <ShieldAlert className="size-3.5" />
                                                Blocked (Fail-Closed)
                                            </>
                                        )}
                                    </Badge>
                                </div>

                                {/* 3-Node Horizontal Flow with Lightweight Animated SVG Connectors */}
                                <div className="grid grid-cols-1 items-center gap-3 sm:grid-cols-[1fr_auto_1fr_auto_1fr]">
                                    {/* Node 1: AI Client */}
                                    <div
                                        className={cn(
                                            'rounded-xl border bg-background p-3.5 transition-all duration-300',
                                            isPulsing ? 'border-primary shadow-xs' : 'border-border',
                                        )}
                                    >
                                        <div className="flex items-center gap-2">
                                            <span className="flex size-7 items-center justify-center rounded-lg bg-primary/12 text-primary">
                                                <Sparkles className="size-3.5" />
                                            </span>
                                            <div className="min-w-0">
                                                <div className="text-xs font-semibold text-foreground">AI Client</div>
                                                <div className="truncate text-[11px] text-muted-foreground">
                                                    Claude · ChatGPT · Gemini
                                                </div>
                                            </div>
                                        </div>
                                        <div className="mt-2.5 truncate rounded bg-muted/70 px-2 py-1 font-mono text-[10px] text-muted-foreground">
                                            {action.tool}()
                                        </div>
                                    </div>

                                    {/* Connector 1 */}
                                    <div className="hidden w-14 flex-col items-center sm:flex" aria-hidden="true">
                                        <span className="mb-1 text-[10px] text-muted-foreground">OAuth 2.1</span>
                                        <svg viewBox="0 0 64 16" className="h-4 w-14">
                                            <path
                                                d="M2 8 Q 32 4, 60 8"
                                                fill="none"
                                                stroke="var(--primary)"
                                                strokeWidth="2"
                                                strokeLinecap="round"
                                                className="roxi-dash-flow"
                                            />
                                        </svg>
                                    </div>

                                    {/* Node 2: Roxi Hub */}
                                    <div
                                        className={cn(
                                            'rounded-xl border bg-background p-3.5 transition-all duration-300',
                                            !isPermitted
                                                ? 'border-destructive/60 bg-destructive/[0.04]'
                                                : isPulsing
                                                  ? 'border-primary shadow-xs'
                                                  : 'border-border',
                                        )}
                                    >
                                        <div className="flex items-center gap-2">
                                            <span
                                                className={cn(
                                                    'flex size-7 items-center justify-center rounded-lg',
                                                    isPermitted
                                                        ? 'bg-primary/12 text-primary'
                                                        : 'bg-destructive/15 text-destructive',
                                                )}
                                            >
                                                {isPermitted ? (
                                                    <ShieldCheck className="size-3.5" />
                                                ) : (
                                                    <Lock className="size-3.5" />
                                                )}
                                            </span>
                                            <div className="min-w-0">
                                                <div className="text-xs font-semibold text-foreground">Roxi Hub</div>
                                                <div className="truncate text-[11px] text-muted-foreground">
                                                    Grant &amp; quota gate
                                                </div>
                                            </div>
                                        </div>
                                        <div className="mt-2.5 flex flex-wrap gap-1">
                                            {(['read', 'write', 'execute'] as Capability[]).map((c) => (
                                                <span
                                                    key={c}
                                                    className={cn(
                                                        'rounded px-1.5 py-0.5 font-mono text-[10px]',
                                                        caps[c]
                                                            ? 'bg-primary/15 text-primary'
                                                            : 'bg-muted text-muted-foreground/60 line-through',
                                                    )}
                                                >
                                                    {c === 'write' ? 'edit' : c}
                                                </span>
                                            ))}
                                        </div>
                                    </div>

                                    {/* Connector 2 */}
                                    <div className="hidden w-14 flex-col items-center sm:flex" aria-hidden="true">
                                        <span className="mb-1 text-[10px] text-muted-foreground">mTLS 1.3</span>
                                        <svg viewBox="0 0 64 16" className="h-4 w-14">
                                            {isPermitted ? (
                                                <path
                                                    d="M2 8 Q 32 12, 60 8"
                                                    fill="none"
                                                    stroke="var(--primary)"
                                                    strokeWidth="2"
                                                    strokeLinecap="round"
                                                    className="roxi-dash-flow"
                                                />
                                            ) : (
                                                <path
                                                    d="M2 8 L 60 8"
                                                    fill="none"
                                                    stroke="var(--destructive)"
                                                    strokeWidth="2"
                                                    strokeDasharray="3 5"
                                                    opacity="0.65"
                                                />
                                            )}
                                        </svg>
                                    </div>

                                    {/* Node 3: Target Machine */}
                                    <div
                                        className={cn(
                                            'rounded-xl border bg-background p-3.5 transition-all duration-300',
                                            isPermitted
                                                ? isPulsing
                                                    ? 'border-primary shadow-xs'
                                                    : 'border-border'
                                                : 'border-dashed border-border opacity-60',
                                        )}
                                    >
                                        <div className="flex items-center gap-2">
                                            <span className="flex size-7 items-center justify-center rounded-lg bg-primary/12 text-primary">
                                                <Monitor className="size-3.5" />
                                            </span>
                                            <div className="min-w-0">
                                                <div className="truncate text-xs font-semibold text-foreground">
                                                    {machine.alias}
                                                </div>
                                                <div className="truncate text-[11px] text-muted-foreground">
                                                    owner-policy.json
                                                </div>
                                            </div>
                                        </div>
                                        <div className="mt-2.5 truncate rounded bg-muted/70 px-2 py-1 font-mono text-[10px] text-muted-foreground">
                                            {machine.root}
                                        </div>
                                    </div>
                                </div>
                            </div>

                            {/* Live Studio Terminal / Receipt Output */}
                            <div className="flex-1 overflow-hidden rounded-2xl border border-border bg-card shadow-2xs">
                                <div className="flex items-center justify-between border-b border-border bg-muted/40 px-4 py-2.5">
                                    <div className="flex items-center gap-2">
                                        <span className="size-2.5 rounded-full bg-border" />
                                        <span className="size-2.5 rounded-full bg-border" />
                                        <span className="size-2.5 rounded-full bg-border" />
                                        <span className="ml-2 font-mono text-[11px] text-muted-foreground">
                                            mcp-session · {machine.alias}
                                        </span>
                                    </div>
                                    <span className="font-mono text-[11px] text-muted-foreground">
                                        req #{runCounter.toString().padStart(2, '0')}
                                    </span>
                                </div>

                                <div
                                    key={`${selectedAction}-${selectedMachine}-${isPermitted}-${runCounter}`}
                                    className="roxi-fade-up space-y-3 p-4 font-mono text-xs"
                                >
                                    <div className="break-all rounded-lg bg-muted/50 px-3 py-2 text-muted-foreground">
                                        <span className="text-primary">→ </span>
                                        {action.requestPreview(machine.alias)}
                                    </div>

                                    {isPermitted ? (
                                        <div className="space-y-1.5">
                                            <div className="flex items-center gap-1.5 text-[11px] text-emerald-600 dark:text-emerald-400">
                                                <Check className="size-3.5" />
                                                <span>
                                                    Verified grant [{action.required}] + pinned local root on{' '}
                                                    {machine.alias}
                                                </span>
                                            </div>
                                            <pre className="overflow-x-auto rounded-lg border border-border/80 bg-background p-3 leading-relaxed text-foreground">
                                                {action.responseLines(machine.alias, machine.root).join('\n')}
                                            </pre>
                                        </div>
                                    ) : (
                                        <div className="space-y-3 rounded-xl border border-destructive/30 bg-destructive/[0.06] p-4">
                                            <div className="flex items-start gap-2.5">
                                                <ShieldAlert className="mt-0.5 size-4 shrink-0 text-destructive" />
                                                <div className="space-y-1">
                                                    <div className="font-sans text-sm font-semibold text-foreground">
                                                        Fail-Closed: <code className="font-mono">{action.tool}</code>{' '}
                                                        rejected before reaching {machine.alias}
                                                    </div>
                                                    <p className="font-sans text-xs leading-relaxed text-muted-foreground">
                                                        This folder does not currently grant{' '}
                                                        <strong className="text-foreground">
                                                            {action.required === 'write' ? 'Edit' : 'Execute'}
                                                        </strong>
                                                        . Your machine is untouched and nothing was dispatched.
                                                    </p>
                                                </div>
                                            </div>
                                            <Button
                                                type="button"
                                                size="sm"
                                                variant="outline"
                                                className="font-sans"
                                                onClick={() => toggleCapability(action.required)}
                                            >
                                                Enable {action.required === 'write' ? 'Edit' : 'Execute'} card &amp;
                                                retry
                                            </Button>
                                        </div>
                                    )}
                                </div>
                            </div>
                        </div>
                    </div>
                </section>

                {/* INTERACTIVE 3-STEP SETUP SHOWCASE */}
                <section id="setup" className="border-y border-border/70 bg-muted/30">
                    <div className="mx-auto max-w-6xl px-4 py-14 sm:px-6 sm:py-20">
                        <div className="mb-8 max-w-2xl space-y-2">
                            <Badge variant="outline" className="bg-card font-normal">
                                3-Minute Setup
                            </Badge>
                            <h2 className="text-2xl font-semibold tracking-tight sm:text-3xl">
                                Built so you never copy a UUID by hand
                            </h2>
                            <p className="text-sm text-muted-foreground">
                                No reverse tunnels, no YAML walls, no fighting firewall rules. Click a step to preview
                                the workflow.
                            </p>
                        </div>

                        <div className="grid gap-6 lg:grid-cols-12">
                            <div className="space-y-2.5 lg:col-span-5">
                                {setupSteps.map((step) => {
                                    const active = activeStep === step.id;
                                    return (
                                        <button
                                            key={step.id}
                                            type="button"
                                            onClick={() => setActiveStep(step.id)}
                                            className={cn(
                                                'flex w-full items-start gap-3.5 rounded-2xl border p-4 text-left transition-all',
                                                active
                                                    ? 'border-primary bg-card shadow-xs ring-1 ring-primary/25'
                                                    : 'border-border/80 bg-card/50 hover:border-primary/40 hover:bg-card',
                                            )}
                                        >
                                            <span
                                                className={cn(
                                                    'flex size-8 shrink-0 items-center justify-center rounded-lg font-mono text-xs font-semibold',
                                                    active
                                                        ? 'bg-primary text-primary-foreground'
                                                        : 'bg-muted text-muted-foreground',
                                                )}
                                            >
                                                {step.num}
                                            </span>
                                            <div className="space-y-1">
                                                <div className="text-sm font-semibold text-foreground">
                                                    {step.title}
                                                </div>
                                                <p className="text-xs leading-relaxed text-muted-foreground">
                                                    {step.desc}
                                                </p>
                                            </div>
                                        </button>
                                    );
                                })}
                            </div>

                            <div className="lg:col-span-7">
                                <div className="flex h-full flex-col overflow-hidden rounded-2xl border border-border bg-card shadow-xs">
                                    <div className="flex items-center justify-between border-b border-border bg-muted/40 px-4 py-3">
                                        <div className="flex items-center gap-2 text-xs font-medium text-muted-foreground">
                                            <Terminal className="size-3.5 text-primary" />
                                            <span>{setupSteps[activeStep].cmdTitle}</span>
                                        </div>
                                        <Button
                                            type="button"
                                            variant="ghost"
                                            size="sm"
                                            className="h-7 px-2.5 text-xs"
                                            onClick={() =>
                                                void copyText(
                                                    setupSteps[activeStep].copyValue,
                                                    `step-${activeStep}`,
                                                    'Command',
                                                )
                                            }
                                        >
                                            {copiedKey === `step-${activeStep}` ? (
                                                <>
                                                    <Check className="size-3.5" />
                                                    Copied
                                                </>
                                            ) : (
                                                <>
                                                    <Copy className="size-3.5" />
                                                    Copy
                                                </>
                                            )}
                                        </Button>
                                    </div>
                                    <pre
                                        key={activeStep}
                                        className="roxi-fade-up flex-1 overflow-x-auto p-5 font-mono text-xs leading-7 text-foreground sm:text-[13px]"
                                    >
                                        {setupSteps[activeStep].lines.join('\n')}
                                    </pre>
                                    <div className="flex items-center justify-between border-t border-border/70 bg-muted/20 px-4 py-2.5 text-xs text-muted-foreground">
                                        <span>Step {activeStep + 1} of 3</span>
                                        <Link
                                            href="/docs"
                                            className="inline-flex items-center gap-1 font-medium text-primary underline-offset-4 hover:underline"
                                        >
                                            Full interactive walkthrough
                                            <ArrowRight className="size-3.5" />
                                        </Link>
                                    </div>
                                </div>
                            </div>
                        </div>
                    </div>
                </section>

                {/* CALM FEATURE BENTO GRID */}
                <section id="security" className="mx-auto max-w-6xl px-4 py-14 sm:px-6 sm:py-20">
                    <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
                        {[
                            {
                                icon: FolderLock,
                                title: 'Dual-Control Fail-Closed',
                                desc: 'Both the server grant and your local owner-policy.json must agree before any file is touched.',
                            },
                            {
                                icon: ShieldCheck,
                                title: 'Zero Open Ports',
                                desc: 'Agents connect outbound over TLS 1.3 with short-lived, auto-renewing mTLS certificates.',
                            },
                            {
                                icon: Cpu,
                                title: 'Token-Smart Tools',
                                desc: 'Symbol-level reading, structured verifiers, batch edits, and multi-machine repo diffs.',
                            },
                            {
                                icon: Laptop,
                                title: 'Linux & Windows Native',
                                desc: 'Single lightweight Rust binary (~20 MB) with durable SQLite journals and low memory footprint.',
                            },
                        ].map((feat) => {
                            const Icon = feat.icon;
                            return (
                                <div
                                    key={feat.title}
                                    className="group rounded-2xl border border-border bg-card p-5 transition-all hover:-translate-y-0.5 hover:border-primary/40 hover:shadow-xs"
                                >
                                    <span className="mb-3.5 inline-flex size-10 items-center justify-center rounded-xl bg-primary/10 text-primary transition-colors group-hover:bg-primary group-hover:text-primary-foreground">
                                        <Icon className="size-5" />
                                    </span>
                                    <h3 className="text-sm font-semibold text-foreground">{feat.title}</h3>
                                    <p className="mt-1.5 text-xs leading-relaxed text-muted-foreground">{feat.desc}</p>
                                </div>
                            );
                        })}
                    </div>
                </section>
            </main>

            {/* Clean Studio Footer */}
            <footer className="border-t border-border/80 bg-card/60">
                <div className="mx-auto flex max-w-6xl flex-wrap items-center justify-between gap-4 px-4 py-6 text-xs text-muted-foreground sm:px-6">
                    <div className="flex items-center gap-3">
                        <img src={roxiIcon} alt="Roxi Commander" className="size-5 rounded object-contain" />
                        <span className="font-medium text-foreground">Roxi Remote Commander</span>
                        <span className="text-border">·</span>
                        <a
                            href={LARAVEL_DOCS_URL}
                            target="_blank"
                            rel="noreferrer"
                            className="inline-flex items-center gap-1.5 transition-colors hover:text-foreground"
                        >
                            <img
                                src={laravel}
                                alt="Laravel"
                                title={`Laravel for Rust v${laravelVersion}`}
                                className="h-4 w-auto opacity-70 dark:invert"
                            />
                            <span>Laravel Rust v{laravelVersion}</span>
                        </a>
                    </div>

                    <div className="flex flex-wrap items-center gap-4">
                        <Link href="/docs" className="transition-colors hover:text-foreground">
                            Docs
                        </Link>
                        <Link href="/login" className="transition-colors hover:text-foreground">
                            Sign in
                        </Link>
                        <button
                            type="button"
                            onClick={() => setSettingsOpen(true)}
                            className="inline-flex items-center gap-1.5 transition-colors hover:text-foreground"
                        >
                            <Palette className="size-3.5" />
                            Appearance &amp; Theme
                        </button>
                    </div>
                </div>
            </footer>

            <SettingsSheet open={settingsOpen} onOpenChange={setSettingsOpen} />
            <Toaster />
        </div>
    );
}
