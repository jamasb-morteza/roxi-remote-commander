import { useState } from 'react';
import { Bot, Laptop, Lock, Server, ShieldCheck } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { cn } from '@/lib/utils';

export type Lang = 'fa' | 'en';
type NodeKey = 'ai' | 'hub' | 'agent';

const nodeDetails: Record<
    NodeKey,
    {
        title: Record<Lang, string>;
        badge: Record<Lang, string>;
        summary: Record<Lang, string>;
        points: Record<Lang, string[]>;
    }
> = {
    ai: {
        title: {
            fa: '۱. کلاینت‌های هوش مصنوعی (ChatGPT، Gemini، Claude، Cursor)',
            en: '1. AI Clients (ChatGPT, Gemini, Claude, Cursor)',
        },
        badge: { fa: 'OAuth 2.1 + PKCE', en: 'OAuth 2.1 + PKCE' },
        summary: {
            fa: 'ابزارهای MCP (خواندن/ویرایش فایل و اجرای دستور) را از طریق HTTPS امن و توکن کوتاه‌عمر OAuth به هاب شما ارسال می‌کنند.',
            en: 'Call standard MCP tools (read/edit files, run shell commands) over HTTPS using short-lived OAuth 2.1 PKCE tokens.',
        },
        points: {
            fa: [
                'هیچ دسترسی مستقیمی به کامپیوتر یا کلیدهای SSH شما ندارند.',
                'فقط پروژه‌ها و پوشه‌هایی را می‌بینند که خودتان صراحتاً Grant داده‌اید.',
                'هر زمان بخواهید می‌توانید دسترسی آن‌ها را از پنل وب قطع (Revoke) کنید.',
            ],
            en: [
                'Zero direct access to your computer or SSH keys.',
                'Only see projects and folders you explicitly granted.',
                'Revoke any connected AI client instantly from the web panel.',
            ],
        },
    },
    hub: {
        title: {
            fa: '۲. سرور هاب Roxi Commander (پنل وب + گیت‌وی MCP)',
            en: '2. Roxi Commander Hub (Web Panel + MCP Gateway)',
        },
        badge: { fa: 'مسیریاب + ممیزی', en: 'Router + Audit' },
        summary: {
            fa: 'درخواست‌های MCP را احراز هویت می‌کند، دسترسی پروژه/محیط را بررسی می‌کند، و کار را از طریق تونل mTLS به کامپیوتر درست می‌رساند.',
            en: 'Authenticates MCP requests, checks project & environment rules, and routes work over mTLS to the right computer.',
        },
        points: {
            fa: [
                'نیازی نیست هیچ پورتی روی لپ‌تاپ یا کامپیوتر خانگی شما باز شود.',
                'تمام درخواست‌ها و خروجی‌ها در بخش Activity پروژه ثبت و قابل بررسی هستند.',
                'فایل نصاب رسمی (/commander/install) و گواهی‌های ۷روزه را به‌طور خودکار مدیریت می‌کند.',
            ],
            en: [
                'No inbound firewall ports or port-forwarding needed on your laptop.',
                'Every request and output is recorded in your project Activity log.',
                'Hosts the one-line installer (/commander/install) and auto-renews 7-day certificates.',
            ],
        },
    },
    agent: {
        title: {
            fa: '۳. کامپیوترهای شما (سرویس roxicommander)',
            en: '3. Your Computers (roxicommander worker)',
        },
        badge: { fa: 'mTLS 1.3 + قفل محلی', en: 'mTLS 1.3 + Local Lock' },
        summary: {
            fa: 'یک سرویس سبک Rust است که اتصال خروجی امن به هاب برقرار می‌کند و فقط داخل پوشه‌هایی کار می‌کند که خودتان با roxicommander allow تایید کرده‌اید.',
            en: 'A lightweight Rust worker that keeps an outbound mTLS 1.3 tunnel and only operates inside folders approved with `roxicommander allow`.',
        },
        points: {
            fa: [
                'پیش‌فرض کاملاً بسته (Fail-Closed): بدون تایید محلی هیچ فایلی خوانده یا تغییر داده نمی‌شود.',
                'گواهی mTLS هر ۷ روز به‌صورت خودکار در پس‌زمینه تمدید می‌شود و با قطع/وصل VPN دوباره وصل می‌گردد.',
                'اجرای شل محدود به سقف زمان (۶۰ ثانیه) و خروجی (32 KiB) با قابلیت توقف آنی است.',
            ],
            en: [
                'Fail-closed by default: nothing runs until approved locally in owner-policy.json.',
                'Auto-renews its 7-day mTLS certificate and automatically reconnects after VPN/network drops.',
                'Shell execution is bounded (60s timeout, 32 KiB output cap) with instant remote stop.',
            ],
        },
    },
};

export function ArchitectureDiagram({ lang, serverOrigin }: { lang: Lang; serverOrigin: string }) {
    const [selected, setSelected] = useState<NodeKey>('hub');
    const detail = nodeDetails[selected];
    const host = serverOrigin.replace(/^https?:\/\//, '');

    return (
        <div className="space-y-4">
            {/* Visual Interactive Diagram (always LTR coordinates for clean flow geometry) */}
            <div dir="ltr" className="rounded-xl border bg-muted/20 p-4 sm:p-5 overflow-x-auto">
                <div className="min-w-[640px]">
                    <svg
                        viewBox="0 0 860 230"
                        className="w-full h-auto select-none"
                        role="img"
                        aria-label="Roxi Commander Architecture Diagram"
                    >
                        <defs>
                            <marker
                                id="arrow-primary"
                                viewBox="0 0 10 10"
                                refX="8"
                                refY="5"
                                markerWidth="6"
                                markerHeight="6"
                                orient="auto-start-reverse"
                            >
                                <path d="M 0 1 L 10 5 L 0 9 z" className="fill-primary" />
                            </marker>
                            <marker
                                id="arrow-emerald"
                                viewBox="0 0 10 10"
                                refX="8"
                                refY="5"
                                markerWidth="6"
                                markerHeight="6"
                                orient="auto-start-reverse"
                            >
                                <path d="M 0 1 L 10 5 L 0 9 z" className="fill-emerald-600 dark:fill-emerald-400" />
                            </marker>
                        </defs>

                        {/* Connector 1: AI -> Hub */}
                        <path
                            d="M 244 106 L 318 106"
                            className="stroke-primary"
                            strokeWidth="2.2"
                            strokeDasharray="6 4"
                            markerEnd="url(#arrow-primary)"
                            markerStart="url(#arrow-primary)"
                        />
                        <rect
                            x="246"
                            y="68"
                            width="70"
                            height="26"
                            rx="6"
                            className="fill-background stroke-border"
                        />
                        <text
                            x="281"
                            y="85"
                            textAnchor="middle"
                            className="fill-foreground text-[10px] font-semibold"
                        >
                            MCP / OAuth
                        </text>
                        <text
                            x="281"
                            y="126"
                            textAnchor="middle"
                            className="fill-muted-foreground text-[9.5px]"
                        >
                            HTTPS 2.1
                        </text>

                        {/* Connector 2: Agent -> Hub (Outbound mTLS) */}
                        <path
                            d="M 544 106 L 616 106"
                            className="stroke-emerald-600 dark:stroke-emerald-400"
                            strokeWidth="2.2"
                            strokeDasharray="6 4"
                            markerStart="url(#arrow-emerald)"
                            markerEnd="url(#arrow-emerald)"
                        />
                        <rect
                            x="544"
                            y="68"
                            width="72"
                            height="26"
                            rx="6"
                            className="fill-background stroke-emerald-500/40"
                        />
                        <text
                            x="580"
                            y="85"
                            textAnchor="middle"
                            className="fill-emerald-700 dark:fill-emerald-300 text-[10px] font-semibold"
                        >
                            mTLS 1.3
                        </text>
                        <text
                            x="580"
                            y="126"
                            textAnchor="middle"
                            className="fill-muted-foreground text-[9.5px]"
                        >
                            Outbound WSS
                        </text>

                        {/* NODE 1: AI Clients */}
                        <g
                            onClick={() => setSelected('ai')}
                            className="cursor-pointer transition-opacity hover:opacity-95"
                        >
                            <rect
                                x="16"
                                y="28"
                                width="224"
                                height="162"
                                rx="14"
                                className={cn(
                                    'fill-background transition-all',
                                    selected === 'ai'
                                        ? 'stroke-primary stroke-[2.5]'
                                        : 'stroke-border stroke-[1.2]',
                                )}
                            />
                            <rect
                                x="30"
                                y="42"
                                width="32"
                                height="32"
                                rx="8"
                                className="fill-primary/10"
                            />
                            <text x="46" y="63" textAnchor="middle" className="fill-primary text-[14px] font-bold">
                                AI
                            </text>
                            <text x="72" y="56" className="fill-foreground text-[13px] font-semibold">
                                AI Assistants
                            </text>
                            <text x="72" y="71" className="fill-muted-foreground text-[10.5px]">
                                MCP Clients
                            </text>

                            <rect x="30" y="88" width="92" height="26" rx="6" className="fill-muted/70" />
                            <text x="76" y="105" textAnchor="middle" className="fill-foreground text-[11px] font-medium">
                                ChatGPT
                            </text>
                            <rect x="130" y="88" width="96" height="26" rx="6" className="fill-muted/70" />
                            <text x="178" y="105" textAnchor="middle" className="fill-foreground text-[11px] font-medium">
                                Gemini
                            </text>
                            <rect x="30" y="122" width="92" height="26" rx="6" className="fill-muted/70" />
                            <text x="76" y="139" textAnchor="middle" className="fill-foreground text-[11px] font-medium">
                                Claude
                            </text>
                            <rect x="130" y="122" width="96" height="26" rx="6" className="fill-muted/70" />
                            <text x="178" y="139" textAnchor="middle" className="fill-foreground text-[11px] font-medium">
                                Cursor / CLI
                            </text>
                            <text x="128" y="174" textAnchor="middle" className="fill-muted-foreground text-[10px]">
                                Click for details
                            </text>
                        </g>

                        {/* NODE 2: Roxi Hub */}
                        <g
                            onClick={() => setSelected('hub')}
                            className="cursor-pointer transition-opacity hover:opacity-95"
                        >
                            <rect
                                x="322"
                                y="20"
                                width="218"
                                height="178"
                                rx="14"
                                className={cn(
                                    'fill-background transition-all',
                                    selected === 'hub'
                                        ? 'stroke-primary stroke-[2.5]'
                                        : 'stroke-border stroke-[1.2]',
                                )}
                            />
                            <rect
                                x="336"
                                y="34"
                                width="190"
                                height="28"
                                rx="7"
                                className="fill-primary"
                            />
                            <text
                                x="431"
                                y="52"
                                textAnchor="middle"
                                className="fill-primary-foreground text-[12px] font-semibold"
                            >
                                Roxi Commander Hub
                            </text>
                            <text
                                x="431"
                                y="80"
                                textAnchor="middle"
                                className="fill-muted-foreground text-[10.5px] font-mono"
                            >
                                {host.slice(0, 28)}
                            </text>

                            <rect x="338" y="92" width="186" height="24" rx="5" className="fill-muted/60" />
                            <text x="431" y="108" textAnchor="middle" className="fill-foreground text-[10.5px]">
                                Web Panel · Projects · Grants
                            </text>

                            <rect x="338" y="122" width="186" height="24" rx="5" className="fill-muted/60" />
                            <text x="431" y="138" textAnchor="middle" className="fill-foreground text-[10.5px]">
                                OAuth 2.1 + /api/mcp/projects
                            </text>

                            <rect x="338" y="152" width="186" height="24" rx="5" className="fill-muted/60" />
                            <text x="431" y="168" textAnchor="middle" className="fill-foreground text-[10.5px]">
                                Private PKI + Activity Audit
                            </text>
                        </g>

                        {/* NODE 3: Your Computers */}
                        <g
                            onClick={() => setSelected('agent')}
                            className="cursor-pointer transition-opacity hover:opacity-95"
                        >
                            <rect
                                x="620"
                                y="28"
                                width="224"
                                height="162"
                                rx="14"
                                className={cn(
                                    'fill-background transition-all',
                                    selected === 'agent'
                                        ? 'stroke-emerald-600 dark:stroke-emerald-400 stroke-[2.5]'
                                        : 'stroke-border stroke-[1.2]',
                                )}
                            />
                            <rect
                                x="634"
                                y="42"
                                width="32"
                                height="32"
                                rx="8"
                                className="fill-emerald-500/15"
                            />
                            <text
                                x="650"
                                y="63"
                                textAnchor="middle"
                                className="fill-emerald-700 dark:fill-emerald-300 text-[13px] font-bold"
                            >
                                OS
                            </text>
                            <text x="676" y="56" className="fill-foreground text-[13px] font-semibold">
                                Your Computers
                            </text>
                            <text x="676" y="71" className="fill-muted-foreground text-[10.5px] font-mono">
                                roxicommander
                            </text>

                            <rect x="634" y="88" width="196" height="26" rx="6" className="fill-emerald-500/10" />
                            <text
                                x="732"
                                y="105"
                                textAnchor="middle"
                                className="fill-emerald-800 dark:fill-emerald-300 text-[10.5px] font-medium"
                            >
                                ● Laptop &amp; Linux Servers
                            </text>

                            <rect x="634" y="122" width="196" height="26" rx="6" className="fill-muted/70" />
                            <text x="732" y="139" textAnchor="middle" className="fill-foreground text-[10.5px] font-mono">
                                owner-policy.json (0600)
                            </text>

                            <text x="732" y="174" textAnchor="middle" className="fill-muted-foreground text-[10px]">
                                Only approved folders exposed
                            </text>
                        </g>
                    </svg>
                </div>

                {/* Quick selector pills for mobile / accessibility */}
                <div className="mt-3 flex flex-wrap justify-center gap-2 border-t pt-3">
                    {(
                        [
                            { key: 'ai', label: lang === 'fa' ? 'کلاینت‌های AI' : 'AI Clients', icon: Bot },
                            { key: 'hub', label: lang === 'fa' ? 'سرور هاب' : 'Roxi Hub', icon: Server },
                            {
                                key: 'agent',
                                label: lang === 'fa' ? 'کامپیوتر شما' : 'Your Computer',
                                icon: Laptop,
                            },
                        ] as const
                    ).map((item) => {
                        const Icon = item.icon;
                        const active = selected === item.key;
                        return (
                            <button
                                key={item.key}
                                type="button"
                                onClick={() => setSelected(item.key)}
                                className={cn(
                                    'inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs font-medium transition-colors',
                                    active
                                        ? 'border-primary bg-primary text-primary-foreground'
                                        : 'bg-background text-muted-foreground hover:text-foreground',
                                )}
                            >
                                <Icon className="size-3.5" />
                                {item.label}
                            </button>
                        );
                    })}
                </div>
            </div>

            {/* Detail Box for Selected Node */}
            <div className="rounded-xl border bg-background p-4 sm:p-5 space-y-2.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 font-semibold text-sm sm:text-base">
                        <ShieldCheck className="size-4 text-primary shrink-0" />
                        <span>{detail.title[lang]}</span>
                    </div>
                    <Badge variant="secondary" className="gap-1 text-xs">
                        <Lock className="size-3" />
                        {detail.badge[lang]}
                    </Badge>
                </div>
                <p className="text-sm text-muted-foreground leading-relaxed">{detail.summary[lang]}</p>
                <ul className="space-y-1.5 pt-1 text-xs sm:text-sm text-foreground/90">
                    {detail.points[lang].map((point) => (
                        <li key={point} className="flex items-start gap-2">
                            <span className="mt-1.5 size-1.5 shrink-0 rounded-full bg-primary" />
                            <span className="leading-relaxed">{point}</span>
                        </li>
                    ))}
                </ul>
            </div>
        </div>
    );
}
