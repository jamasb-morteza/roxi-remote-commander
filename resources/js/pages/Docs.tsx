import { useEffect, useState } from 'react';
import { Head, Link } from '@inertiajs/react';
import {
    BookOpen,
    Bot,
    CheckCircle2,
    ChevronDown,
    Circle,
    FolderGit2,
    Globe,
    HelpCircle,
    Laptop,
    Lock,
    Server,
    ShieldCheck,
    Sparkles,
    Terminal,
    Wrench,
} from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { CopyButton } from '@/components/CopyButton';
import { ArchitectureDiagram, type Lang } from '@/components/docs/ArchitectureDiagram';
import { WorkflowDiagram } from '@/components/docs/WorkflowDiagram';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { cn } from '@/lib/utils';

type AiProvider = 'chatgpt' | 'gemini' | 'claude' | 'cursor';

const buildHttps = (host: string, path: string) => ['https', '://', host, path].join('');
const buildLoopback = (port: number, path: string) => ['http', '://127.0.0.1:', String(port), path].join('');

const REDIRECT_CLAUDE = buildHttps('claude.ai', '/api/mcp/auth_callback');
const REDIRECT_CHATGPT = buildHttps('chatgpt.com', '/connector_platform_oauth_redirect');
const REDIRECT_CURSOR = buildHttps('www.cursor.com', '/agents/mcp/oauth/callback');
const REDIRECT_GEMINI_ENT = buildHttps('vertexaisearch.cloud.google.com', '/oauth-redirect');
const REDIRECT_LOCAL = buildLoopback(49491, '/oauth/callback');

const ALL_REDIRECT_URIS = [
    REDIRECT_CLAUDE,
    REDIRECT_CHATGPT,
    REDIRECT_CURSOR,
    REDIRECT_GEMINI_ENT,
    REDIRECT_LOCAL,
].join(',');

type CliItem = {
    cmd: string;
    category: 'setup' | 'folders' | 'worker';
    title: Record<Lang, string>;
    desc: Record<Lang, string>;
    preview: string;
};

const CLI_COMMANDS: CliItem[] = [
    {
        cmd: 'roxicommander',
        category: 'setup',
        title: { fa: 'منوی گرافیکی تعاملی', en: 'Interactive graphical menu' },
        desc: {
            fa: 'باز کردن منوی اصلی با انتخاب کلیدهای جهت‌دار (↑/↓) و نمایش وضعیت زنده.',
            en: 'Opens the main arrow-key (↑/↓) menu with live worker & connection status.',
        },
        preview: `╭────────────────────────────────────────────────────╮
│ ▸ Roxi Commander  v0.1.0                           │
│   Personal remote worker · easy interactive mode   │
╰────────────────────────────────────────────────────╯
  Status: ● Online   Profiles: 1   Allowed folders: 2

  ❯ Setup computer     Connect & start worker
    Allow folder       Approve folders (no UUIDs)
    Status             Show connection & folders`,
    },
    {
        cmd: 'roxicommander setup',
        category: 'setup',
        title: { fa: 'راه‌اندازی ۳مرحله‌ای کامپیوتر', en: '3-step computer setup wizard' },
        desc: {
            fa: 'آدرس سرور، نام کامپیوتر و حالت دسترسی را با پیش‌فرض خودکار (Enter) می‌گیرد، مرورگر را باز می‌کند و سرویس پس‌زمینه را روشن می‌کند.',
            en: 'Prompts with smart Enter defaults (server URL, hostname, access mode), opens browser approval, and starts the background worker.',
        },
        preview: `Step 1/3 Server & computer name
  › Server URL [commander.roxivia.ir]: <Enter>
  › Computer name [my-laptop]:         <Enter>
Step 2/3 Access mode
  ❯ Personal (Recommended) — Read, Edit & Shell
Step 3/3 Approve in browser → ✓ Approved!
  ✓ Background worker enabled & Online`,
    },
    {
        cmd: 'roxicommander allow',
        category: 'folders',
        title: { fa: 'تایید پوشه‌ها بدون UUID', en: 'Approve folders (zero UUIDs)' },
        desc: {
            fa: 'پوشه‌های اضافه‌شده در پنل وب را مستقیم از سرور می‌خواند، مجوز 775 را به 755 اصلاح می‌کند و بدون ریستارت فعال می‌کند.',
            en: 'Fetches folders assigned in the web panel, auto-fixes 775→755 permissions, and activates immediately with no restart.',
        },
        preview: `╭─ New folder from web panel ───────────────────────╮
│ Project:  roxi-lore                               │
│ Folder:   Main                                    │
│ Path:     /home/user/Projects/roxi-lore           │
╰───────────────────────────────────────────────────╯
  ? Allow your AI assistant to access this folder? [Y/n]: <Enter>
  ✓ Allowed roxi-lore / Main — active immediately!`,
    },
    {
        cmd: 'roxicommander status',
        category: 'worker',
        title: { fa: 'وضعیت اتصال، گواهی و پوشه‌ها', en: 'Worker, certificate & folder status' },
        desc: {
            fa: 'نمای خوانا از آنلاین بودن، اعتبار گواهی ۷روزه mTLS، برچسب مجوزها و سلامت پوشه‌ها.',
            en: 'Shows online status, 7-day mTLS certificate countdown, permission badges, and folder readiness.',
        },
        preview: `╭─ Computer: my-laptop ─────────────────────────────╮
│ Connection:   ● Online                            │
│ Certificate:  Valid (6d 17h left · auto-renews)   │
│ Permissions:  [READ] [EDIT] [SHELL]               │
│ Allowed folders (1):                              │
│   • /home/user/Projects/roxi-lore  [ready]        │
╰───────────────────────────────────────────────────╯`,
    },
    {
        cmd: 'roxicommander start',
        category: 'worker',
        title: { fa: 'روشن کردن سرویس پس‌زمینه', en: 'Start background worker' },
        desc: {
            fa: 'سرویس systemd کاربر را با تنظیمات خودکار (daemon-personal + Linger) فعال و آنلاین می‌کند.',
            en: 'Configures and starts the user systemd service (daemon-personal + Linger) and waits until online.',
        },
        preview: `  ✓ Worker running — "my-laptop" is Online`,
    },
    {
        cmd: 'roxicommander stop',
        category: 'worker',
        title: { fa: 'متوقف کردن ورکر', en: 'Stop background worker' },
        desc: {
            fa: 'سرویس پس‌زمینه را به‌صورت امن متوقف می‌کند.',
            en: 'Cleanly stops the background worker service.',
        },
        preview: `  ✓ Background worker stopped`,
    },
    {
        cmd: 'roxicommander restart',
        category: 'worker',
        title: { fa: 'راه‌اندازی مجدد ورکر', en: 'Restart background worker' },
        desc: {
            fa: 'سرویس پس‌زمینه را ریستارت می‌کند و دوباره آنلاین شدن را تایید می‌کند.',
            en: 'Restarts the background worker service and confirms reconnection.',
        },
        preview: `  ✓ Worker restarted — "my-laptop" is Online`,
    },
    {
        cmd: 'roxicommander logs',
        category: 'worker',
        title: { fa: 'مشاهده لاگ زنده', en: 'Stream live worker logs' },
        desc: {
            fa: 'گزارش لحظه‌ای فعالیت‌های ورکر را در ترمینال نمایش می‌دهد (خروج با Ctrl+C).',
            en: 'Streams real-time worker activity from systemd journal (Ctrl+C to exit).',
        },
        preview: `  {"event":"monitor_sample","online_profiles":1,"personal_operations_enabled":true}`,
    },
    {
        cmd: 'roxicommander run',
        category: 'worker',
        title: { fa: 'اجرای مستقیم در ترمینال', en: 'Run directly in foreground' },
        desc: {
            fa: 'برای سرورها یا کانتینرهایی که systemd کاربر ندارند، ورکر را مستقیم در همان پنجره اجرا می‌کند.',
            en: 'Runs the worker directly in your terminal — handy for containers or quick testing without systemd.',
        },
        preview: `  ▸ Running worker in foreground (Ctrl+C to stop)`,
    },
    {
        cmd: 'roxicommander disallow',
        category: 'folders',
        title: { fa: 'حذف محلی دسترسی یک پوشه', en: 'Revoke a folder locally' },
        desc: {
            fa: 'دسترسی هوش مصنوعی به یک پوشه را همان لحظه از روی کامپیوتر شما قطع می‌کند.',
            en: 'Immediately revokes local access to a folder on this computer without restarting.',
        },
        preview: `  ✓ Removed /home/user/Projects/demo (effective immediately)`,
    },
];

function CodeBox({
    code,
    copyLabel,
    className,
}: {
    code: string;
    copyLabel?: string;
    className?: string;
}) {
    return (
        <div
            dir="ltr"
            className={cn(
                'flex items-start justify-between gap-3 rounded-xl border bg-muted/40 px-3.5 py-2.5 text-left',
                className,
            )}
        >
            <pre className="overflow-x-auto font-mono text-xs leading-relaxed text-foreground whitespace-pre-wrap break-all">
                <code>{code}</code>
            </pre>
            <CopyButton value={code} label={copyLabel ?? 'Copy'} size="sm" variant="outline" className="shrink-0" />
        </div>
    );
}

export default function Docs({
    authenticated,
    serverOrigin,
    mcpUrl,
    operationsEnabled,
}: {
    authenticated: boolean;
    serverOrigin: string;
    mcpUrl: string;
    operationsEnabled: boolean;
}) {
    const [lang, setLang] = useState<Lang>(() => {
        if (typeof window === 'undefined') return 'fa';
        const saved = window.localStorage.getItem('roxi_docs_lang');
        return saved === 'en' ? 'en' : 'fa';
    });

    const [activeStep, setActiveStep] = useState<number>(1);
    const [completedSteps, setCompletedSteps] = useState<number[]>(() => {
        if (typeof window === 'undefined') return [];
        try {
            const raw = window.localStorage.getItem('roxi_docs_done');
            const parsed = raw ? JSON.parse(raw) : [];
            return Array.isArray(parsed) ? parsed.filter((n): n is number => typeof n === 'number') : [];
        } catch {
            return [];
        }
    });

    const [selectedCmd, setSelectedCmd] = useState<string>('roxicommander setup');
    const [cmdFilter, setCmdFilter] = useState<'all' | 'setup' | 'folders' | 'worker'>('all');
    const [aiProvider, setAiProvider] = useState<AiProvider>('chatgpt');
    const [clientId, setClientId] = useState<string>('');
    const [adminOpen, setAdminOpen] = useState<boolean>(false);

    useEffect(() => {
        window.localStorage.setItem('roxi_docs_lang', lang);
    }, [lang]);

    useEffect(() => {
        window.localStorage.setItem('roxi_docs_done', JSON.stringify(completedSteps));
    }, [completedSteps]);

    const toggleStepDone = (stepNum: number) => {
        setCompletedSteps((prev) =>
            prev.includes(stepNum) ? prev.filter((n) => n !== stepNum) : [...prev, stepNum],
        );
    };

    const isFa = lang === 'fa';
    const origin =
        serverOrigin ||
        (typeof window !== 'undefined' ? window.location.origin : buildHttps('commander.roxivia.ir', ''));
    const endpoint = mcpUrl || `${origin}/api/mcp/projects`;
    const installCmd = `curl -fsSL ${origin}/commander/install | bash`;
    const effectiveClientId = clientId.trim() || '<YOUR_CLIENT_ID>';

    const filteredCommands =
        cmdFilter === 'all' ? CLI_COMMANDS : CLI_COMMANDS.filter((c) => c.category === cmdFilter);
    const activeCommandObj = CLI_COMMANDS.find((c) => c.cmd === selectedCmd) ?? CLI_COMMANDS[0];

    const steps = [
        {
            num: 1,
            title: isFa ? 'ساخت سازمان و پروژه در پنل وب' : 'Create Organization & Project',
            short: isFa ? 'سازمان و پروژه' : 'Org & Project',
            icon: FolderGit2,
        },
        {
            num: 2,
            title: isFa ? 'نصب و اتصال کامپیوتر (یک خط)' : 'Install & Connect Computer (1 Line)',
            short: isFa ? 'نصب روی کامپیوتر' : 'Install Agent',
            icon: Laptop,
        },
        {
            num: 3,
            title: isFa ? 'افزودن پوشه (Workspace) در یک مرحله' : 'Add Folder (Workspace) in 1 Step',
            short: isFa ? 'افزودن پوشه' : 'Add Folder',
            icon: Wrench,
        },
        {
            num: 4,
            title: isFa ? 'تایید پوشه روی کامپیوتر بدون UUID' : 'Approve Folder Locally (Zero UUIDs)',
            short: isFa ? 'تایید محلی' : 'Local Allow',
            icon: Terminal,
        },
        {
            num: 5,
            title: isFa ? 'ثبت MCP در ChatGPT، Gemini، Claude و Cursor' : 'Connect ChatGPT, Gemini, Claude & Cursor',
            short: isFa ? 'اتصال به AI' : 'Connect AI',
            icon: Bot,
        },
    ];

    const t = {
        pageTitle: isFa ? 'مستندات و راهنمای جامع' : 'Documentation & Quick Guide',
        pageSubtitle: isFa
            ? 'از صفر تا صد راه‌اندازی Roxi Commander: نصب یک‌خطی روی کامپیوتر، ساخت Workspace، تایید پوشه‌ها و اتصال به ChatGPT، Gemini، Claude و Cursor.'
            : 'Complete A–Z interactive guide: one-line Linux install, workspaces, local folder approval, and connecting ChatGPT, Gemini, Claude & Cursor via MCP.',
        howItWorks: isFa ? '۱. چطور کار می‌کند؟ (نمای تصویری)' : '1. How It Works (Interactive Architecture)',
        howItWorksDesc: isFa
            ? 'روی هر بخش از نمودار کلیک کنید تا نقش و لایه امنیتی آن را به زبان ساده ببینید.'
            : 'Click any block in the diagram below to see what it does and how your machine stays protected.',
        conceptsTitle: isFa ? '۴ مفهوم کلیدی به زبان ساده' : '4 Core Concepts in Plain Language',
        walkthroughTitle: isFa ? '۲. راهنمای گام‌به‌گام از A تا Z' : '2. Interactive A–Z Setup Walkthrough',
        walkthroughDesc: isFa
            ? 'روی هر مرحله کلیک کنید و با انجام آن تیکش را بزنید (وضعیت شما در مرورگر ذخیره می‌شود).'
            : 'Click through each step and check them off as you go (saved in your browser).',
        cliTitle: isFa ? '۳. مرجع تعاملی دستورات roxicommander' : '3. Interactive roxicommander CLI Reference',
        cliDesc: isFa
            ? 'روی هر دستور کلیک کنید تا کاربرد و پیش‌نمایش خروجی آن را ببینید.'
            : 'Click any command to inspect what it does and preview its terminal output.',
        mcpTitle: isFa ? '۴. ثبت MCP در ChatGPT، Gemini، Claude و Cursor' : '4. Connect AI Assistants (MCP Setup)',
        mcpDesc: isFa
            ? 'پلتفرم هوش مصنوعی خود را انتخاب کنید تا آدرس دقیق، Redirect URI و تنظیمات آماده را کپی کنید.'
            : 'Pick your AI platform below for exact steps, OAuth Redirect URIs, and copy-paste snippets.',
        toolsTitle: isFa ? '۵. ابزارهای MCP در دسترس و امنیت' : '5. Available MCP Tools & Safety',
        faqTitle: isFa ? '۶. رفع مشکلات رایج (FAQ)' : '6. Quick Troubleshooting',
    };

    return (
        <AppShell
            authenticated={authenticated}
            activeHeaderLink="docs"
            breadcrumbs={[
                { label: authenticated ? 'Organizations' : 'Home', href: authenticated ? '/dashboard' : '/' },
                { label: 'Docs' },
            ]}
            title={
                <span className="inline-flex items-center gap-2.5">
                    <BookOpen className="size-6 text-primary" />
                    <span>{t.pageTitle}</span>
                </span>
            }
            subtitle={t.pageSubtitle}
            badges={
                operationsEnabled ? (
                    <Badge className="bg-emerald-600 text-white hover:bg-emerald-600">
                        {isFa ? 'MCP فعال است' : 'MCP Active'}
                    </Badge>
                ) : (
                    <Badge variant="secondary">{isFa ? 'حالت استاندارد' : 'Standard mode'}</Badge>
                )
            }
            actions={
                <div className="inline-flex items-center rounded-lg border bg-muted/40 p-1">
                    <button
                        type="button"
                        onClick={() => setLang('fa')}
                        className={cn(
                            'inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition-colors',
                            isFa
                                ? 'bg-primary text-primary-foreground shadow-2xs'
                                : 'text-muted-foreground hover:text-foreground',
                        )}
                        style={{ fontFamily: 'Vazirmatn, sans-serif' }}
                    >
                        <Globe className="size-3.5" />
                        فارسی
                    </button>
                    <button
                        type="button"
                        onClick={() => setLang('en')}
                        className={cn(
                            'inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition-colors',
                            !isFa
                                ? 'bg-primary text-primary-foreground shadow-2xs'
                                : 'text-muted-foreground hover:text-foreground',
                        )}
                    >
                        English
                    </button>
                </div>
            }
        >
            <Head title={isFa ? 'مستندات Roxi Commander' : 'Roxi Commander Docs'} />

            <div
                dir={isFa ? 'rtl' : 'ltr'}
                style={isFa ? { fontFamily: 'Vazirmatn, Instrument Sans, system-ui, sans-serif' } : undefined}
                className="space-y-8"
            >
                {/* Quick Jump Navigation + Live Setup Progress */}
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border bg-background p-3.5">
                    <div className="flex flex-wrap items-center gap-1.5">
                        {[
                            { href: '#architecture', label: isFa ? 'معماری' : 'Architecture' },
                            { href: '#walkthrough', label: isFa ? 'راهنمای A–Z' : 'A–Z Setup' },
                            { href: '#cli', label: isFa ? 'دستورات CLI' : 'CLI Reference' },
                            { href: '#mcp-clients', label: isFa ? 'اتصال ChatGPT / Gemini / Claude' : 'AI Clients (MCP)' },
                            { href: '#tools', label: isFa ? 'ابزارها و امنیت' : 'Tools & Safety' },
                            { href: '#faq', label: isFa ? 'رفع خطا' : 'FAQ' },
                        ].map((nav) => (
                            <a
                                key={nav.href}
                                href={nav.href}
                                className="rounded-md px-2.5 py-1 text-xs font-medium text-muted-foreground hover:bg-muted hover:text-foreground transition-colors"
                            >
                                {nav.label}
                            </a>
                        ))}
                    </div>
                    <div className="flex items-center gap-2 text-xs text-muted-foreground">
                        <Sparkles className="size-3.5 text-primary" />
                        <span>
                            {isFa
                                ? `پیشرفت شما: ${completedSteps.length} از ۵ مرحله`
                                : `Progress: ${completedSteps.length} / 5 steps`}
                        </span>
                    </div>
                </div>

                {/* SECTION 1: INTERACTIVE ARCHITECTURE DIAGRAM & CORE CONCEPTS */}
                <section id="architecture" className="scroll-mt-20 space-y-4">
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.howItWorks}</CardTitle>
                            <CardDescription>{t.howItWorksDesc}</CardDescription>
                        </CardHeader>
                        <CardContent className="space-y-6">
                            <ArchitectureDiagram lang={lang} serverOrigin={origin} />

                            <div className="space-y-3 pt-2 border-t">
                                <h3 className="text-sm font-semibold">{t.conceptsTitle}</h3>
                                <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
                                    {[
                                        {
                                            title: isFa ? 'سازمان (Organization)' : 'Organization',
                                            body: isFa
                                                ? 'فضای کاری شما یا تیمتان که کامپیوترها و پروژه‌ها زیرمجموعه آن هستند.'
                                                : 'Your personal or team space that owns connected computers and projects.',
                                        },
                                        {
                                            title: isFa ? 'پروژه (Project)' : 'Project',
                                            body: isFa
                                                ? 'مثلاً «وب‌سایت» یا «پروژه‌های شخصی». هر پروژه می‌تواند به چندین پوشه و کامپیوتر وصل باشد.'
                                                : 'Groups related folders across one or more computers (e.g. Backend, Personal).',
                                        },
                                        {
                                            title: isFa ? 'پوشه / Workspace' : 'Folder (Workspace)',
                                            body: isFa
                                                ? 'یک پوشه مشخص روی یک کامپیوتر (مثلاً /home/user/Projects) به همراه سطح دسترسی خواندن/ویرایش/شل.'
                                                : 'A specific folder path on a computer plus who can read, edit, or run commands.',
                                        },
                                        {
                                            title: isFa ? 'قفل محلی (owner-policy)' : 'Local Lock (owner-policy)',
                                            body: isFa
                                                ? 'تایید نهایی روی خود کامپیوتر شما با دستور roxicommander allow. بدون آن هیچ دسترسی باز نمی‌شود.'
                                                : 'Final approval stored on your own machine via `roxicommander allow`. Fail-closed.',
                                        },
                                    ].map((c) => (
                                        <div key={c.title} className="rounded-lg border bg-muted/20 p-3.5 space-y-1">
                                            <div className="text-xs font-semibold text-foreground">{c.title}</div>
                                            <p className="text-xs text-muted-foreground leading-relaxed">{c.body}</p>
                                        </div>
                                    ))}
                                </div>
                            </div>
                        </CardContent>
                    </Card>
                </section>

                {/* SECTION 2: A-Z INTERACTIVE WALKTHROUGH */}
                <section id="walkthrough" className="scroll-mt-20 space-y-4">
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.walkthroughTitle}</CardTitle>
                            <CardDescription>{t.walkthroughDesc}</CardDescription>
                        </CardHeader>
                        <CardContent className="space-y-5">
                            <WorkflowDiagram lang={lang} />

                            {/* Interactive Step Tabs */}
                            <div className="grid gap-2 sm:grid-cols-5">
                                {steps.map((s) => {
                                    const done = completedSteps.includes(s.num);
                                    const active = activeStep === s.num;
                                    const Icon = s.icon;
                                    return (
                                        <button
                                            key={s.num}
                                            type="button"
                                            onClick={() => setActiveStep(s.num)}
                                            className={cn(
                                                'flex items-center gap-2 rounded-lg border p-2.5 text-start transition-all',
                                                active
                                                    ? 'border-primary bg-primary/[0.06] ring-1 ring-primary/20'
                                                    : 'bg-background hover:border-primary/40',
                                            )}
                                        >
                                            {done ? (
                                                <CheckCircle2 className="size-4 shrink-0 text-emerald-600" />
                                            ) : (
                                                <Icon
                                                    className={cn(
                                                        'size-4 shrink-0',
                                                        active ? 'text-primary' : 'text-muted-foreground',
                                                    )}
                                                />
                                            )}
                                            <div className="min-w-0">
                                                <div className="text-[11px] text-muted-foreground">
                                                    {isFa ? `گام ${s.num}` : `Step ${s.num}`}
                                                </div>
                                                <div className="truncate text-xs font-semibold">{s.short}</div>
                                            </div>
                                        </button>
                                    );
                                })}
                            </div>

                            {/* Active Step Content */}
                            <div className="rounded-xl border bg-background p-5 space-y-4">
                                <div className="flex flex-wrap items-center justify-between gap-3 border-b pb-3">
                                    <h3 className="text-base font-semibold">
                                        {steps[activeStep - 1].num}. {steps[activeStep - 1].title}
                                    </h3>
                                    <Button
                                        size="sm"
                                        variant={completedSteps.includes(activeStep) ? 'secondary' : 'outline'}
                                        onClick={() => toggleStepDone(activeStep)}
                                    >
                                        {completedSteps.includes(activeStep) ? (
                                            <>
                                                <CheckCircle2 className="size-4 text-emerald-600" />
                                                {isFa ? 'انجام شد' : 'Completed'}
                                            </>
                                        ) : (
                                            <>
                                                <Circle className="size-4" />
                                                {isFa ? 'علامت به‌عنوان انجام‌شده' : 'Mark step done'}
                                            </>
                                        )}
                                    </Button>
                                </div>

                                {activeStep === 1 && (
                                    <div className="space-y-3 text-sm leading-relaxed">
                                        <p className="text-muted-foreground">
                                            {isFa
                                                ? 'وارد پنل وب شوید، سازمان خود را باز کنید (یا بسازید) و روی دکمه «+ New project» کلیک کنید.'
                                                : 'Sign in to the web panel, open (or create) your Organization, and click "+ New project".'}
                                        </p>
                                        <ul className="space-y-1.5 text-xs sm:text-sm">
                                            <li>
                                                •{' '}
                                                {isFa
                                                    ? 'هر پروژه می‌تواند نام دلخواه داشته باشد و هر زمان از منوی ••• قابل تغییر نام (Rename) است بدون اینکه اتصال‌ها قطع شوند.'
                                                    : 'Give your project any friendly name — you can rename it anytime via the ••• menu without breaking links.'}
                                            </li>
                                            <li>
                                                •{' '}
                                                {isFa
                                                    ? 'برای مثال: یک پروژه به نام «Personal» یا نام مخزن کدتان بسازید.'
                                                    : 'Example: create a project named "Personal" or your repository name.'}
                                            </li>
                                        </ul>
                                        {authenticated && (
                                            <Link href="/dashboard">
                                                <Button size="sm" variant="outline">
                                                    {isFa ? 'رفتن به صفحه سازمان‌ها' : 'Open Organizations'}
                                                </Button>
                                            </Link>
                                        )}
                                    </div>
                                )}

                                {activeStep === 2 && (
                                    <div className="space-y-4 text-sm leading-relaxed">
                                        <p className="text-muted-foreground">
                                            {isFa
                                                ? 'روی هر لپ‌تاپ یا سرور لینوکسی (x86_64) فقط این یک خط را در ترمینال بزنید. به‌صورت خودکار باینری معتبر را دانلود و SHA-256 آن را چک می‌کند، دستور roxicommander را نصب می‌کند و ویزارد تعاملی را باز می‌کند:'
                                                : 'On any Linux computer (x86_64), run this single line. It downloads the verified binary, checks SHA-256, installs `roxicommander`, and launches the interactive wizard:'}
                                        </p>
                                        <CodeBox
                                            code={installCmd}
                                            copyLabel={isFa ? 'کپی دستور نصب' : 'Copy install command'}
                                        />
                                        <div className="grid gap-3 sm:grid-cols-3 text-xs">
                                            <div className="rounded-lg border bg-muted/20 p-3 space-y-1">
                                                <div className="font-semibold">
                                                    {isFa ? '۱. فقط Enter بزنید' : '1. Just press Enter'}
                                                </div>
                                                <p className="text-muted-foreground">
                                                    {isFa
                                                        ? 'آدرس سرور، نام کامپیوتر و حالت Personal به‌طور پیش‌فرض انتخاب شده‌اند.'
                                                        : 'Server URL, hostname, and Personal mode are pre-filled as defaults.'}
                                                </p>
                                            </div>
                                            <div className="rounded-lg border bg-muted/20 p-3 space-y-1">
                                                <div className="font-semibold">
                                                    {isFa ? '۲. تایید در مرورگر' : '2. Approve in browser'}
                                                </div>
                                                <p className="text-muted-foreground">
                                                    {isFa
                                                        ? 'مرورگر خودکار باز می‌شود؛ کد کوتاه را ببینید و روی Approve کلیک کنید.'
                                                        : 'Your browser opens automatically; match the short code and click Approve.'}
                                                </p>
                                            </div>
                                            <div className="rounded-lg border bg-muted/20 p-3 space-y-1">
                                                <div className="font-semibold">
                                                    {isFa ? '۳. ورکر خودکار روشن می‌شود' : '3. Worker auto-starts'}
                                                </div>
                                                <p className="text-muted-foreground">
                                                    {isFa
                                                        ? 'سرویس پس‌زمینه خودکار نصب و آنلاین می‌شود و پس از ریبوت هم بالا می‌آید.'
                                                        : 'The background systemd worker starts automatically and survives reboots.'}
                                                </p>
                                            </div>
                                        </div>
                                    </div>
                                )}

                                {activeStep === 3 && (
                                    <div className="space-y-4 text-sm leading-relaxed">
                                        <p className="text-muted-foreground">
                                            {isFa
                                                ? 'وارد پروژه خود در پنل وب شوید و روی دکمه «+ Add folder» کلیک کنید. در یک فرم ساده ۳ مورد را مشخص می‌کنید و باقی تنظیمات (Workspace، Binding، Grant و حالت پیش‌فرض کامپیوتر) خودکار ساخته می‌شوند:'
                                                : 'Open your Project in the web panel and click "+ Add folder". Pick 3 simple fields — Workspace, Binding, Grant, and default computer mode are configured automatically:'}
                                        </p>
                                        <div className="grid gap-3 sm:grid-cols-3 text-xs">
                                            <div className="rounded-lg border bg-muted/20 p-3 space-y-1">
                                                <div className="font-semibold">
                                                    {isFa ? 'Read only (فقط خواندن)' : 'Read only'}
                                                </div>
                                                <p className="text-muted-foreground">
                                                    {isFa
                                                        ? 'مشاهده و جستجوی فایل‌ها بدون هیچ تغییری.'
                                                        : 'Inspect and search files safely without modifying anything.'}
                                                </p>
                                            </div>
                                            <div className="rounded-lg border bg-muted/20 p-3 space-y-1">
                                                <div className="font-semibold">
                                                    {isFa ? 'Read & Edit files (ویرایش)' : 'Read & Edit files'}
                                                </div>
                                                <p className="text-muted-foreground">
                                                    {isFa
                                                        ? 'خواندن، ساختن، ویرایش و جابه‌جایی فایل‌ها داخل همین پوشه.'
                                                        : 'Read, create, edit, and move files strictly inside this folder.'}
                                                </p>
                                            </div>
                                            <div className="rounded-lg border bg-muted/20 p-3 space-y-1">
                                                <div className="font-semibold">
                                                    {isFa ? 'Read & Run commands (شل)' : 'Read & Run commands'}
                                                </div>
                                                <p className="text-muted-foreground">
                                                    {isFa
                                                        ? 'خواندن فایل‌ها و اجرای مستقیم دستورات ترمینال (owner_shell_v1).'
                                                        : 'Read files and execute bounded terminal commands (owner_shell_v1).'}
                                                </p>
                                            </div>
                                        </div>
                                        <Alert>
                                            <ShieldCheck className="size-4 text-primary" />
                                            <AlertTitle>
                                                {isFa ? 'حالت کامپیوتر (تب Computers)' : 'Computer mode (Computers tab)'}
                                            </AlertTitle>
                                            <AlertDescription>
                                                {isFa
                                                    ? 'برای ویرایش فایل یا اجرای دستور، حالت کامپیوتر باید روی «Personal / Development» باشد (به صورت خودکار هنگام Add folder ست می‌شود). اگر سروری حساس است آن را روی «Read-only / Protected server» بگذارید.'
                                                    : 'File editing and shell commands require "Personal / Development" mode (set automatically by Add folder). Switch sensitive servers to "Read-only / Protected server" to block writes.'}
                                            </AlertDescription>
                                        </Alert>
                                    </div>
                                )}

                                {activeStep === 4 && (
                                    <div className="space-y-4 text-sm leading-relaxed">
                                        <p className="text-muted-foreground">
                                            {isFa
                                                ? 'برای امنیت کامل، هر پوشه‌ای که در پنل اضافه می‌کنید باید یک بار روی خود آن کامپیوتر تایید شود. هیچ نیازی به کپی کردن UUID یا توقف سرویس نیست — فقط بزنید:'
                                                : 'For local safety, every folder added in the web panel is approved once on that computer. No UUIDs and no worker restart needed — just run:'}
                                        </p>
                                        <CodeBox
                                            code="roxicommander allow"
                                            copyLabel={isFa ? 'کپی دستور' : 'Copy'}
                                        />
                                        <ul className="space-y-1.5 text-xs sm:text-sm text-muted-foreground">
                                            <li>
                                                •{' '}
                                                {isFa
                                                    ? 'لیست پوشه‌های منتظر تایید مستقیم از سرور گرفته می‌شود و فقط با یک Enter مجاز می‌شوند.'
                                                    : 'Pending folders are fetched automatically from the server — press Enter to allow.'}
                                            </li>
                                            <li>
                                                •{' '}
                                                {isFa
                                                    ? 'اگر مجوز پوشه 775 (group-writable) باشد، خودش به شما پیشنهاد اصلاح خودکار به 755 می‌دهد.'
                                                    : 'If a folder is group-writable (775), it offers to fix it to 755 automatically.'}
                                            </li>
                                            <li>
                                                •{' '}
                                                {isFa
                                                    ? 'بلافاصله بدون قطع شدن اتصال آنلاین فعال می‌شود.'
                                                    : 'Takes effect immediately without restarting the background worker.'}
                                            </li>
                                        </ul>
                                    </div>
                                )}

                                {activeStep === 5 && (
                                    <div className="space-y-4 text-sm leading-relaxed">
                                        <p className="text-muted-foreground">
                                            {isFa
                                                ? 'حالا آدرس سرور MCP شما آماده است. کافی است آن را در ChatGPT، Gemini، Claude یا Cursor وارد کنید و در مرورگر با حساب خود لاگین کنید:'
                                                : 'Your MCP server is ready. Paste this URL into ChatGPT, Gemini, Claude, or Cursor and sign in via browser OAuth:'}
                                        </p>
                                        <CodeBox code={endpoint} copyLabel={isFa ? 'کپی آدرس MCP' : 'Copy MCP URL'} />
                                        <div>
                                            <a href="#mcp-clients">
                                                <Button size="sm">
                                                    <Bot className="size-4" />
                                                    {isFa
                                                        ? 'مشاهده راهنمای دقیق ChatGPT، Gemini، Claude و Cursor ↓'
                                                        : 'Jump to ChatGPT, Gemini, Claude & Cursor guide ↓'}
                                                </Button>
                                            </a>
                                        </div>
                                    </div>
                                )}

                                {/* Prev / Next step buttons */}
                                <div className="flex items-center justify-between border-t pt-3">
                                    <Button
                                        size="sm"
                                        variant="ghost"
                                        disabled={activeStep <= 1}
                                        onClick={() => setActiveStep((s) => Math.max(1, s - 1))}
                                    >
                                        {isFa ? '→ مرحله قبلی' : '← Previous'}
                                    </Button>
                                    <Button
                                        size="sm"
                                        variant="outline"
                                        disabled={activeStep >= 5}
                                        onClick={() => setActiveStep((s) => Math.min(5, s + 1))}
                                    >
                                        {isFa ? 'مرحله بعدی ←' : 'Next →'}
                                    </Button>
                                </div>
                            </div>
                        </CardContent>
                    </Card>
                </section>

                {/* SECTION 3: INTERACTIVE CLI REFERENCE */}
                <section id="cli" className="scroll-mt-20 space-y-4">
                    <Card>
                        <CardHeader>
                            <div className="flex flex-wrap items-start justify-between gap-3">
                                <div>
                                    <CardTitle>{t.cliTitle}</CardTitle>
                                    <CardDescription>{t.cliDesc}</CardDescription>
                                </div>
                                <div className="inline-flex rounded-lg border bg-muted/30 p-0.5 text-xs">
                                    {(
                                        [
                                            { key: 'all', label: isFa ? 'همه' : 'All' },
                                            { key: 'setup', label: isFa ? 'نصب و اتصال' : 'Setup' },
                                            { key: 'folders', label: isFa ? 'پوشه‌ها' : 'Folders' },
                                            { key: 'worker', label: isFa ? 'ورکر' : 'Worker' },
                                        ] as const
                                    ).map((f) => (
                                        <button
                                            key={f.key}
                                            type="button"
                                            onClick={() => setCmdFilter(f.key)}
                                            className={cn(
                                                'rounded-md px-2.5 py-1 font-medium transition-colors',
                                                cmdFilter === f.key
                                                    ? 'bg-background text-foreground shadow-2xs'
                                                    : 'text-muted-foreground hover:text-foreground',
                                            )}
                                        >
                                            {f.label}
                                        </button>
                                    ))}
                                </div>
                            </div>
                        </CardHeader>
                        <CardContent className="space-y-4">
                            <div className="grid gap-4 lg:grid-cols-12">
                                {/* Command list */}
                                <div className="lg:col-span-5 space-y-1.5">
                                    {filteredCommands.map((item) => {
                                        const active = activeCommandObj.cmd === item.cmd;
                                        return (
                                            <button
                                                key={item.cmd}
                                                type="button"
                                                onClick={() => setSelectedCmd(item.cmd)}
                                                className={cn(
                                                    'flex w-full items-center justify-between gap-2 rounded-lg border px-3 py-2 text-start transition-all',
                                                    active
                                                        ? 'border-primary bg-primary/[0.05] ring-1 ring-primary/20'
                                                        : 'bg-background hover:border-primary/40',
                                                )}
                                            >
                                                <div className="min-w-0">
                                                    <code dir="ltr" className="block font-mono text-xs font-semibold">
                                                        {item.cmd}
                                                    </code>
                                                    <span className="block truncate text-[11px] text-muted-foreground">
                                                        {item.title[lang]}
                                                    </span>
                                                </div>
                                            </button>
                                        );
                                    })}
                                </div>

                                {/* Command details & live terminal preview */}
                                <div className="lg:col-span-7 rounded-xl border bg-background p-4 space-y-3.5">
                                    <div className="flex flex-wrap items-center justify-between gap-2">
                                        <div>
                                            <h3 className="text-sm font-semibold">{activeCommandObj.title[lang]}</h3>
                                            <p className="mt-0.5 text-xs text-muted-foreground leading-relaxed">
                                                {activeCommandObj.desc[lang]}
                                            </p>
                                        </div>
                                        <CopyButton
                                            value={activeCommandObj.cmd}
                                            label={isFa ? 'کپی دستور' : 'Copy'}
                                        />
                                    </div>

                                    <div dir="ltr" className="rounded-lg bg-zinc-950 p-3.5 text-zinc-100 overflow-x-auto">
                                        <div className="mb-2 flex items-center gap-1.5 text-[11px] text-zinc-400">
                                            <span className="size-2 rounded-full bg-rose-500/80" />
                                            <span className="size-2 rounded-full bg-amber-400/80" />
                                            <span className="size-2 rounded-full bg-emerald-500/80" />
                                            <span className="ml-2 font-mono">$ {activeCommandObj.cmd}</span>
                                        </div>
                                        <pre className="font-mono text-[11px] leading-relaxed text-emerald-300/95 whitespace-pre">
                                            {activeCommandObj.preview}
                                        </pre>
                                    </div>
                                </div>
                            </div>

                            {/* Server Admin Commands (Collapsible) */}
                            <Collapsible open={adminOpen} onOpenChange={setAdminOpen}>
                                <div className="rounded-xl border bg-muted/20">
                                    <CollapsibleTrigger className="flex w-full items-center justify-between gap-2 px-4 py-3 text-xs font-medium text-muted-foreground hover:text-foreground">
                                        <span className="flex items-center gap-2">
                                            <Server className="size-4" />
                                            {isFa
                                                ? 'دستورات مدیریت سرور (فقط برای مدیر/مالک سرور)'
                                                : 'Server Operator Commands (Self-hosting Admin Only)'}
                                        </span>
                                        <ChevronDown
                                            className={cn('size-4 transition-transform', adminOpen && 'rotate-180')}
                                        />
                                    </CollapsibleTrigger>
                                    <CollapsibleContent>
                                        <div className="space-y-3 border-t p-4 text-xs">
                                            <div className="space-y-1">
                                                <p className="font-medium">
                                                    {isFa
                                                        ? '۱. تایید حساب کاربری (در حالت Local Auth):'
                                                        : '1. Verify a local user account:'}
                                                </p>
                                                <CodeBox code="sudo bash /opt/roxi-remote-commander/deploy/scripts/install-alpha-web.sh console roxi:user:verify" />
                                            </div>
                                            <div className="space-y-1">
                                                <p className="font-medium">
                                                    {isFa
                                                        ? '۲. فعال‌سازی دسترسی کامل MCP برای اکانت مالک (Read + Write + Process):'
                                                        : '2. Admit owner account for full MCP scopes (Read + Write + Process):'}
                                                </p>
                                                <CodeBox code="sudo bash /opt/roxi-remote-commander/deploy/scripts/install-alpha-web.sh console roxi:mcp:admit-owner" />
                                            </div>
                                            <div className="space-y-1">
                                                <p className="font-medium">
                                                    {isFa
                                                        ? '۳. ثبت کلاینت OAuth (دریافت Client ID برای ChatGPT / Gemini / Claude / Cursor):'
                                                        : '3. Register an OAuth MCP client (generates Client ID):'}
                                                </p>
                                                <CodeBox code="sudo bash /opt/roxi-remote-commander/deploy/scripts/install-alpha-web.sh console roxi:mcp:client:register" />
                                            </div>
                                            <div className="space-y-1">
                                                <p className="font-medium">
                                                    {isFa
                                                        ? '۴. رشته آماده Redirect URIها برای ثبت هم‌زمان همه کلاینت‌ها:'
                                                        : '4. Combined Redirect URIs (paste directly when registering):'}
                                                </p>
                                                <CodeBox code={ALL_REDIRECT_URIS} />
                                            </div>
                                        </div>
                                    </CollapsibleContent>
                                </div>
                            </Collapsible>
                        </CardContent>
                    </Card>
                </section>

                {/* SECTION 4: INTERACTIVE AI CLIENTS (MCP) SETUP */}
                <section id="mcp-clients" className="scroll-mt-20 space-y-4">
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.mcpTitle}</CardTitle>
                            <CardDescription>{t.mcpDesc}</CardDescription>
                        </CardHeader>
                        <CardContent className="space-y-5">
                            {/* Live MCP Endpoint + Optional Client ID Helper */}
                            <div className="grid gap-3 rounded-xl border bg-muted/20 p-4 sm:grid-cols-2">
                                <div className="space-y-1.5">
                                    <Label className="text-xs">
                                        {isFa ? 'آدرس سرور MCP شما (MCP Server URL)' : 'Your MCP Server URL'}
                                    </Label>
                                    <CodeBox code={endpoint} copyLabel={isFa ? 'کپی' : 'Copy'} className="bg-background" />
                                </div>
                                <div className="space-y-1.5">
                                    <Label htmlFor="docs-client-id" className="text-xs">
                                        {isFa
                                            ? 'اختیاری: OAuth Client ID را وارد کنید تا در نمونه‌ها پر شود'
                                            : 'Optional: paste your OAuth Client ID to pre-fill snippets'}
                                    </Label>
                                    <Input
                                        id="docs-client-id"
                                        dir="ltr"
                                        className="h-10 bg-background font-mono text-xs"
                                        placeholder="e.g. client_abc123..."
                                        value={clientId}
                                        onChange={(e) => setClientId(e.target.value)}
                                    />
                                </div>
                            </div>

                            {/* Provider Tabs */}
                            <div className="inline-flex flex-wrap rounded-lg border bg-background p-1 shadow-2xs">
                                {(
                                    [
                                        { key: 'chatgpt', label: 'ChatGPT' },
                                        { key: 'gemini', label: 'Gemini' },
                                        { key: 'claude', label: 'Claude' },
                                        { key: 'cursor', label: 'Cursor / Local CLI' },
                                    ] as const
                                ).map((tab) => (
                                    <button
                                        key={tab.key}
                                        type="button"
                                        onClick={() => setAiProvider(tab.key)}
                                        className={cn(
                                            'rounded-md px-3.5 py-1.5 text-sm font-medium transition-colors',
                                            aiProvider === tab.key
                                                ? 'bg-primary text-primary-foreground shadow-2xs'
                                                : 'text-muted-foreground hover:text-foreground',
                                        )}
                                    >
                                        {tab.label}
                                    </button>
                                ))}
                            </div>

                            {/* Provider Instructions */}
                            {aiProvider === 'chatgpt' && (
                                <div className="rounded-xl border bg-background p-5 space-y-4 text-sm">
                                    <div className="flex flex-wrap items-center justify-between gap-2">
                                        <h3 className="font-semibold">
                                            {isFa ? 'اتصال به ChatGPT (وب — Custom MCP)' : 'Connect ChatGPT (Web Custom MCP)'}
                                        </h3>
                                        <Badge variant="secondary">OAuth 2.1 + PKCE</Badge>
                                    </div>
                                    <ol className="space-y-2 text-xs sm:text-sm text-muted-foreground list-decimal list-inside leading-relaxed">
                                        <li>
                                            {isFa
                                                ? 'در نسخه وب ChatGPT (پلن Plus / Pro / Business / Enterprise) به Settings → Connectors بروید و در صورت نیاز در Advanced گزینه Developer Mode را روشن کنید.'
                                                : 'In ChatGPT Web (Plus/Pro/Business/Enterprise), open Settings → Connectors (enable Developer Mode under Advanced if needed).'}
                                        </li>
                                        <li>
                                            {isFa
                                                ? 'روی Create / Add custom MCP server کلیک کنید و نام دلخواه (مثلاً Roxi Commander) بگذارید.'
                                                : 'Click Create / Add custom MCP server and give it a name (e.g. Roxi Commander).'}
                                        </li>
                                        <li>
                                            {isFa
                                                ? 'آدرس MCP Server URL بالا را وارد کنید، Authentication را روی OAuth بگذارید و OAuth Client ID خود را وارد کنید (Client Secret را خالی بگذارید).'
                                                : 'Paste your MCP Server URL above, choose OAuth, and enter your OAuth Client ID (leave Client Secret empty).'}
                                        </li>
                                        <li>
                                            {isFa
                                                ? 'روی Create بزنید، در صفحه بازشده با حساب Roxi Commander لاگین و Approve کنید و در چت از منوی + آن را فعال کنید.'
                                                : 'Click Create, sign in & approve on Roxi Commander, then enable the connector in any chat.'}
                                        </li>
                                    </ol>
                                    <div className="space-y-1.5">
                                        <p className="text-xs font-medium">
                                            {isFa ? 'Redirect URI ثبت‌شده در سرور:' : 'Required Redirect URI on server:'}
                                        </p>
                                        <CodeBox code={REDIRECT_CHATGPT} />
                                    </div>
                                </div>
                            )}

                            {aiProvider === 'gemini' && (
                                <div className="rounded-xl border bg-background p-5 space-y-4 text-sm">
                                    <div className="flex flex-wrap items-center justify-between gap-2">
                                        <h3 className="font-semibold">
                                            {isFa
                                                ? 'اتصال به Gemini (وب Custom Apps + Gemini CLI)'
                                                : 'Connect Gemini (Web Custom Apps & Gemini CLI)'}
                                        </h3>
                                        <Badge variant="secondary">Web · CLI · Enterprise</Badge>
                                    </div>
                                    <div className="space-y-2">
                                        <div className="text-xs font-semibold text-foreground">
                                            {isFa ? 'الف) Gemini Web (Custom Apps):' : 'A) Gemini Web (Custom Apps):'}
                                        </div>
                                        <ol className="space-y-1.5 text-xs sm:text-sm text-muted-foreground list-decimal list-inside leading-relaxed">
                                            <li>
                                                {isFa
                                                    ? 'در مرورگر صفحه gemini.google.com/customize/connectors را باز کنید و روی + Custom کلیک کنید.'
                                                    : 'Open gemini.google.com/customize/connectors and click + Custom (Create custom app).'}
                                            </li>
                                            <li>
                                                {isFa
                                                    ? 'آدرس MCP Server URL را وارد کنید، بخش Additional settings را باز کنید و OAuth Client ID خود را وارد کنید (Client Secret خالی باشد).'
                                                    : 'Paste the MCP Server URL, expand Additional settings, enter your OAuth Client ID (leave secret empty), and click Next.'}
                                            </li>
                                            <li>
                                                {isFa
                                                    ? 'وارد حساب Roxi Commander شوید، دسترسی‌ها را تایید کنید و روی Connect کلیک کنید.'
                                                    : 'Sign in on Roxi Commander, review actions, and click Connect.'}
                                            </li>
                                        </ol>
                                    </div>
                                    <div className="space-y-2 border-t pt-3">
                                        <div className="text-xs font-semibold text-foreground">
                                            {isFa
                                                ? 'ب) Gemini CLI (در فایل ~/.gemini/settings.json):'
                                                : 'B) Gemini CLI (~/.gemini/settings.json):'}
                                        </div>
                                        <CodeBox
                                            code={JSON.stringify(
                                                {
                                                    mcpServers: {
                                                        'roxi-commander': {
                                                            httpUrl: endpoint,
                                                            oauth: {
                                                                enabled: true,
                                                                clientId: effectiveClientId,
                                                            },
                                                        },
                                                    },
                                                },
                                                null,
                                                2,
                                            )}
                                        />
                                        <p className="text-xs text-muted-foreground">
                                            {isFa
                                                ? 'Redirect URI برای Gemini Enterprise:'
                                                : 'Gemini Enterprise Redirect URI:'}{' '}
                                            <code dir="ltr" className="rounded bg-muted px-1 font-mono">
                                                {REDIRECT_GEMINI_ENT}
                                            </code>
                                        </p>
                                    </div>
                                </div>
                            )}

                            {aiProvider === 'claude' && (
                                <div className="rounded-xl border bg-background p-5 space-y-4 text-sm">
                                    <div className="flex flex-wrap items-center justify-between gap-2">
                                        <h3 className="font-semibold">
                                            {isFa
                                                ? 'اتصال به Claude (وب، دسکتاپ و Claude Code)'
                                                : 'Connect Claude (Web, Desktop & Claude Code)'}
                                        </h3>
                                        <Badge variant="secondary">OAuth 2.1 + PKCE</Badge>
                                    </div>
                                    <div className="space-y-2">
                                        <div className="text-xs font-semibold text-foreground">
                                            {isFa ? 'الف) Claude Web / Desktop:' : 'A) Claude Web / Desktop:'}
                                        </div>
                                        <ol className="space-y-1.5 text-xs sm:text-sm text-muted-foreground list-decimal list-inside leading-relaxed">
                                            <li>
                                                {isFa
                                                    ? 'به Settings → Connectors بروید و روی Add custom connector کلیک کنید.'
                                                    : 'Open Settings → Connectors and click Add custom connector.'}
                                            </li>
                                            <li>
                                                {isFa
                                                    ? 'آدرس MCP Server URL را وارد کنید و در بخش Advanced مقدار OAuth Client ID را قرار دهید.'
                                                    : 'Enter the MCP Server URL and put your OAuth Client ID under Advanced settings.'}
                                            </li>
                                            <li>
                                                {isFa
                                                    ? 'روی Connect بزنید و در صفحه بازشده تایید کنید.'
                                                    : 'Click Connect and approve access in the browser.'}
                                            </li>
                                        </ol>
                                        <CodeBox code={REDIRECT_CLAUDE} />
                                    </div>
                                    <div className="space-y-2 border-t pt-3">
                                        <div className="text-xs font-semibold text-foreground">
                                            {isFa ? 'ب) Claude Code (ترمینال):' : 'B) Claude Code (CLI):'}
                                        </div>
                                        <CodeBox code={`claude mcp add --transport http roxi-commander ${endpoint}`} />
                                    </div>
                                </div>
                            )}

                            {aiProvider === 'cursor' && (
                                <div className="rounded-xl border bg-background p-5 space-y-4 text-sm">
                                    <div className="flex flex-wrap items-center justify-between gap-2">
                                        <h3 className="font-semibold">
                                            {isFa
                                                ? 'اتصال به Cursor و کلاینت‌های لوکال MCP'
                                                : 'Connect Cursor & Local MCP Clients'}
                                        </h3>
                                        <Badge variant="secondary">Streamable HTTP</Badge>
                                    </div>
                                    <div className="space-y-2">
                                        <p className="text-xs sm:text-sm text-muted-foreground">
                                            {isFa
                                                ? 'در Cursor فایل ~/.cursor/mcp.json را باز کنید و این بلوک را اضافه کنید:'
                                                : 'Add this block to ~/.cursor/mcp.json in Cursor:'}
                                        </p>
                                        <CodeBox
                                            code={JSON.stringify(
                                                {
                                                    mcpServers: {
                                                        'roxi-commander': {
                                                            url: endpoint,
                                                            auth: {
                                                                CLIENT_ID: effectiveClientId,
                                                            },
                                                        },
                                                    },
                                                },
                                                null,
                                                2,
                                            )}
                                        />
                                    </div>
                                    <div className="space-y-1.5 text-xs">
                                        <p className="font-medium">
                                            {isFa
                                                ? 'Redirect URIهای سازگار (دقت کنید برای لوکال باید 127.0.0.1 باشد نه localhost):'
                                                : 'Supported Redirect URIs (local clients must use 127.0.0.1, not localhost):'}
                                        </p>
                                        <CodeBox code={REDIRECT_CURSOR} />
                                        <CodeBox code={REDIRECT_LOCAL} />
                                    </div>
                                </div>
                            )}
                        </CardContent>
                    </Card>
                </section>

                {/* SECTION 5: MCP TOOLS & SECURITY */}
                <section id="tools" className="scroll-mt-20 space-y-4">
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.toolsTitle}</CardTitle>
                            <CardDescription>
                                {isFa
                                    ? 'فهرست ابزارهایی که پس از اتصال MCP در اختیار هوش مصنوعی قرار می‌گیرد (کاملاً محدود به پوشه‌های مجاز شما).'
                                    : 'Tools exposed to your AI client once connected — strictly confined to your approved folders.'}
                            </CardDescription>
                        </CardHeader>
                        <CardContent className="space-y-4">
                            <div className="grid gap-3 md:grid-cols-3">
                                {[
                                    {
                                        title: isFa ? 'کشف پروژه و ماشین‌ها' : 'Project & Machine Discovery',
                                        badge: 'Read',
                                        tools: ['list_projects', 'get_project_context', 'list_project_machines'],
                                    },
                                    {
                                        title: isFa ? 'مدیریت فایل و پوشه' : 'Confined Filesystem',
                                        badge: 'Read / Write',
                                        tools: [
                                            'read_file',
                                            'search_files',
                                            'list_directory',
                                            'write_file',
                                            'edit_file',
                                            'create_directory',
                                            'move_file',
                                        ],
                                    },
                                    {
                                        title: isFa ? 'اجرای دستور و ترمینال' : 'Bounded Process & Shell',
                                        badge: 'Execute',
                                        tools: [
                                            'start_process (owner_shell_v1)',
                                            'read_process_output',
                                            'list_processes',
                                            'kill_process',
                                        ],
                                    },
                                ].map((group) => (
                                    <div key={group.title} className="rounded-xl border bg-background p-4 space-y-2.5">
                                        <div className="flex items-center justify-between gap-2">
                                            <span className="text-xs font-semibold">{group.title}</span>
                                            <Badge variant="secondary" className="text-[11px]">
                                                {group.badge}
                                            </Badge>
                                        </div>
                                        <div dir="ltr" className="flex flex-wrap gap-1.5">
                                            {group.tools.map((tool) => (
                                                <code
                                                    key={tool}
                                                    className="rounded-md bg-muted px-2 py-0.5 font-mono text-[11px]"
                                                >
                                                    {tool}
                                                </code>
                                            ))}
                                        </div>
                                    </div>
                                ))}
                            </div>

                            <div className="flex flex-wrap items-center gap-2 rounded-xl border bg-muted/20 p-3.5 text-xs">
                                <Lock className="size-4 text-emerald-600 shrink-0" />
                                <span className="font-semibold">
                                    {isFa ? 'ضمانت‌های امنیتی داخلی:' : 'Built-in safety guarantees:'}
                                </span>
                                {(isFa
                                    ? [
                                          'بدون ابزار delete (حذف فایل عمداً بسته است)',
                                          'سقف ۶۰ ثانیه و 32 KiB برای هر دستور شل',
                                          'جلوگیری از خروج Symlink از پوشه مجاز',
                                          'گواهی mTLS هفت‌روزه با تمدید خودکار',
                                          'ثبت کامل گزارش در Activity',
                                      ]
                                    : [
                                          'No file delete tool by design',
                                          'Hard 60s timeout & 32 KiB cap per shell command',
                                          'Symlink & path-traversal confinement',
                                          'Auto-renewing 7-day mTLS client cert',
                                          'Full Activity audit trail',
                                      ]
                                ).map((pill) => (
                                    <Badge key={pill} variant="outline" className="bg-background font-normal">
                                        {pill}
                                    </Badge>
                                ))}
                            </div>
                        </CardContent>
                    </Card>
                </section>

                {/* SECTION 6: TROUBLESHOOTING FAQ */}
                <section id="faq" className="scroll-mt-20 space-y-4">
                    <Card>
                        <CardHeader>
                            <CardTitle className="flex items-center gap-2">
                                <HelpCircle className="size-5 text-primary" />
                                {t.faqTitle}
                            </CardTitle>
                        </CardHeader>
                        <CardContent className="space-y-2.5">
                            {[
                                {
                                    q: isFa
                                        ? 'چرا هنگام ویرایش فایل خطای مجوز 775 یا Isolation می‌دهد؟'
                                        : 'Why do file edits fail on a 775 (group-writable) folder?',
                                    a: isFa
                                        ? 'Roxi برای امنیت، اجازه نوشتن در پوشه‌هایی که گروه یا دیگران حق نوشتن دارند (775 یا 777) را نمی‌دهد. کافی است roxicommander allow را بزنید تا خودش به 755 اصلاح کند یا دستور chmod g-w /path را اجرا کنید.'
                                        : 'Roxi blocks mutations in group/world-writable directories (775/777). Run `roxicommander allow` to auto-fix to 755, or run `chmod g-w /your/folder`.',
                                },
                                {
                                    q: isFa
                                        ? 'چرا خواندن فایل کار می‌کند ولی ویرایش یا اجرای دستور خطای 404 می‌دهد؟'
                                        : 'Read works, but Edit or Shell returns 404 — why?',
                                    a: isFa
                                        ? 'دو مورد را چک کنید: ۱) در تب Computers پروژه، حالت کامپیوتر روی Personal / Development ذخیره شده باشد؛ ۲) سطح دسترسی (Grant) برای آن پوشه روی Write یا Execute تنظیم شده باشد.'
                                        : 'Check two things: (1) Under Project → Computers, the machine is saved in "Personal / Development" mode, and (2) your folder grant is set to Write or Execute.',
                                },
                                {
                                    q: isFa
                                        ? 'وضعیت کامپیوتر Offline است یا VPN را قطع و وصل کردم.'
                                        : 'My computer shows Offline (or I toggled a VPN).',
                                    a: isFa
                                        ? 'نسخه جدید roxicommander پس از قطع/وصل VPN به‌صورت خودکار دوباره وصل می‌شود. برای بررسی فوری بزنید: roxicommander status و در صورت نیاز roxicommander restart.'
                                        : 'The current `roxicommander` automatically reconnects after VPN/network drops. Run `roxicommander status` to check, or `roxicommander restart` to refresh immediately.',
                                },
                                {
                                    q: isFa
                                        ? 'چطور roxicommander را به آخرین نسخه آپدیت کنم؟'
                                        : 'How do I update roxicommander to the latest version?',
                                    a: isFa
                                        ? 'دقیقاً همان دستور نصب یک‌خطی (curl -fsSL .../commander/install | bash) را دوباره اجرا کنید. کلیدها، پروفایل و پوشه‌های مجاز شما دست‌نخورده می‌مانند و سرویس خودکار با نسخه جدید ریستارت می‌شود.'
                                        : 'Re-run the exact same one-line installer command. Your keys, profile, and allowed folders are preserved and the worker restarts seamlessly.',
                                },
                            ].map((item) => (
                                <Collapsible key={item.q}>
                                    <div className="rounded-lg border bg-background">
                                        <CollapsibleTrigger className="flex w-full items-center justify-between gap-3 px-4 py-3 text-start text-sm font-medium hover:bg-muted/30 transition-colors">
                                            <span>{item.q}</span>
                                            <ChevronDown className="size-4 shrink-0 text-muted-foreground" />
                                        </CollapsibleTrigger>
                                        <CollapsibleContent>
                                            <p className="border-t px-4 py-3 text-xs sm:text-sm text-muted-foreground leading-relaxed">
                                                {item.a}
                                            </p>
                                        </CollapsibleContent>
                                    </div>
                                </Collapsible>
                            ))}
                        </CardContent>
                    </Card>
                </section>
            </div>
        </AppShell>
    );
}
