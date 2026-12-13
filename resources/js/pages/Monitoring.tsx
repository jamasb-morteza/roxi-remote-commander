import { useState } from 'react';
import { Head, router, useForm } from '@inertiajs/react';
import {
    Activity,
    ChevronDown,
    ChevronRight,
    FolderCode,
    KeyRound,
    Monitor,
    RefreshCw,
    ShieldAlert,
} from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { cn } from '@/lib/utils';

type Observation = {
    observed_at_ms: number;
    cpu_usage_usec: number | null;
    memory_current_bytes: number | null;
    memory_peak_bytes: number | null;
    swap_current_bytes: number | null;
    pids_current: number | null;
    io_read_bytes: number | null;
    io_write_bytes: number | null;
    oom_kills: number | null;
    disk_available_bytes: number | null;
    disk_total_bytes: number | null;
};

type Device = {
    device_id: string;
    display_name: string;
    account_name: string;
    online: boolean;
    revoked: boolean;
    last_seen: string | null;
    certificate_not_after: number | null;
    certificate_fingerprint: string | null;
    own_profile: boolean;
    certificate_state: 'unavailable' | 'manual' | 'valid' | 'renewal_due' | 'expired' | 'revoked';
    sample: string | null;
    sample_received_at: string | null;
};

type Rollup = {
    sample_count: number;
    max_memory_bytes: number | null;
    avg_memory_bytes: number | null;
    total_oom_kills: number | null;
    latest_observed_at_ms: number | null;
};

const bytes = (v: number | null | undefined) =>
    v == null
        ? '—'
        : v >= 1073741824
          ? (v / 1073741824).toFixed(2) + ' GiB'
          : (v / 1048576).toFixed(2) + ' MiB';

const formatNum = (v: number | null | undefined) => (v == null ? '—' : v.toLocaleString());

const parse = (s: string | null): Observation | null => {
    try {
        return s ? JSON.parse(s) : null;
    } catch {
        return null;
    }
};

export default function Monitoring({
    organization,
    devices,
    certificateApprovalEnabled,
    operationsEnabled = false,
}: {
    organization: { id: string; name: string };
    devices: Device[];
    certificateApprovalEnabled: boolean;
    operationsEnabled?: boolean;
}) {
    const approval = useForm({ request_json: '' });
    const [showCsrApproval, setShowCsrApproval] = useState(false);
    const [rollups, setRollups] = useState<Record<string, Rollup>>({});
    const [loadingRollup, setLoadingRollup] = useState<Record<string, boolean>>({});
    const [rollupError, setRollupError] = useState<Record<string, string>>({});

    const base = '/organizations/' + organization.id;

    const loadRollup = async (deviceId: string) => {
        setLoadingRollup((prev) => ({ ...prev, [deviceId]: true }));
        setRollupError((prev) => {
            const next = { ...prev };
            delete next[deviceId];
            return next;
        });
        try {
            const res = await fetch(`/organizations/${organization.id}/monitoring/${deviceId}/rollup`, {
                headers: { Accept: 'application/json' },
            });
            if (!res.ok) throw new Error(`HTTP ${res.status}`);
            const data: Rollup = await res.json();
            setRollups((prev) => ({ ...prev, [deviceId]: data }));
        } catch {
            setRollupError((prev) => ({ ...prev, [deviceId]: 'Unable to load 24h rollup' }));
        } finally {
            setLoadingRollup((prev) => ({ ...prev, [deviceId]: false }));
        }
    };

    const onlineCount = devices.filter((d) => d.online).length;
    const certAttentionCount = devices.filter((d) => ['renewal_due', 'expired'].includes(d.certificate_state)).length;

    return (
        <AppShell
            breadcrumbs={[
                { label: 'Organizations', href: '/dashboard' },
                { label: organization.name, href: base },
                { label: 'Monitoring' },
            ]}
            title="Resource monitoring"
            subtitle="Live mTLS session state, client certificates, and agent cgroup metrics."
            actions={
                <Button size="sm" variant="outline" onClick={() => router.reload()} className="gap-1.5">
                    <RefreshCw className="size-4" />
                    Refresh
                </Button>
            }
            navItems={[
                { label: 'Overview', href: base, icon: <FolderCode className="size-4" /> },
                {
                    label: 'Resource monitoring',
                    href: base + '/monitoring',
                    active: true,
                    icon: <Activity className="size-4" />,
                },
            ]}
        >
            <Head title={`Monitoring · ${organization.name}`} />

            <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
                {[
                    { label: 'Visible agents', value: devices.length },
                    { label: 'Online now', value: onlineCount, highlight: onlineCount > 0 },
                    { label: 'Reporting metrics', value: devices.filter((d) => d.sample !== null).length },
                    { label: 'Certs needing attention', value: certAttentionCount, warn: certAttentionCount > 0 },
                ].map((s) => (
                    <Card key={s.label} className="py-4">
                        <CardHeader className="gap-1">
                            <CardDescription className="text-xs">{s.label}</CardDescription>
                            <CardTitle
                                className={cn(
                                    'text-2xl',
                                    s.highlight && 'text-emerald-600 dark:text-emerald-400',
                                    s.warn && 'text-amber-600 dark:text-amber-400',
                                )}
                            >
                                {s.value}
                            </CardTitle>
                        </CardHeader>
                    </Card>
                ))}
            </div>

            {!operationsEnabled && (
                <div className="flex items-start gap-2.5 rounded-xl border bg-background p-4 text-sm text-muted-foreground">
                    <ShieldAlert className="mt-0.5 size-4 shrink-0" />
                    <p>
                        Samples are device-reported agent cgroup observations. Missing metrics are shown as dashes,
                        never zero.
                    </p>
                </div>
            )}

            {devices.length === 0 && (
                <Card className="border-dashed">
                    <CardContent className="py-12 text-center">
                        <Monitor className="mx-auto mb-2 size-8 text-muted-foreground/60" />
                        <p className="text-sm font-medium">No enrolled agents yet</p>
                        <p className="mt-1 text-xs text-muted-foreground">
                            Enroll a device from the Devices &amp; Agents tab to see live status here.
                        </p>
                    </CardContent>
                </Card>
            )}

            {devices.map((d) => {
                const sample = parse(d.sample);
                return (
                    <Card key={d.device_id}>
                        <CardHeader className="pb-4">
                            <div className="flex flex-wrap items-center justify-between gap-2">
                                <CardTitle className="flex items-center gap-2 text-lg">
                                    <Monitor className="size-5 text-muted-foreground" />
                                    {d.display_name}
                                </CardTitle>
                                <Badge
                                    variant={d.revoked ? 'destructive' : 'outline'}
                                    className={cn(
                                        !d.revoked &&
                                            d.online &&
                                            'border-emerald-300 bg-emerald-50 text-emerald-800 dark:border-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
                                    )}
                                >
                                    <span
                                        className={cn(
                                            'size-1.5 rounded-full',
                                            d.revoked
                                                ? 'bg-white'
                                                : d.online
                                                  ? 'bg-emerald-500'
                                                  : 'bg-muted-foreground/50',
                                        )}
                                    />
                                    {d.revoked ? 'Revoked' : d.online ? 'Online' : 'Offline'}
                                </Badge>
                            </div>
                            <CardDescription>
                                {d.account_name} · Last heartbeat: {d.last_seen ?? 'Never'}
                            </CardDescription>
                        </CardHeader>

                        <CardContent className="space-y-4">
                            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border bg-muted/25 p-3.5 text-sm">
                                <div className="min-w-0 space-y-0.5">
                                    <p className="font-medium text-xs uppercase tracking-wide text-muted-foreground">
                                        mTLS client certificate
                                    </p>
                                    {d.certificate_fingerprint && (
                                        <p className="break-all font-mono text-xs">{d.certificate_fingerprint}</p>
                                    )}
                                    <p className="text-xs text-muted-foreground">
                                        Expires:{' '}
                                        {d.certificate_not_after == null
                                            ? 'Not available'
                                            : new Date(d.certificate_not_after * 1000).toLocaleString()}
                                    </p>
                                </div>
                                <div className="flex items-center gap-2">
                                    <Badge
                                        variant={
                                            d.certificate_state === 'expired' || d.certificate_state === 'revoked'
                                                ? 'destructive'
                                                : 'secondary'
                                        }
                                    >
                                        {
                                            {
                                                unavailable: 'Not provisioned',
                                                manual: 'Manual cert',
                                                valid: 'Valid',
                                                renewal_due: 'Renewal due',
                                                expired: 'Expired',
                                                revoked: 'Revoked',
                                            }[d.certificate_state]
                                        }
                                    </Badge>
                                    {certificateApprovalEnabled &&
                                        d.own_profile &&
                                        d.certificate_fingerprint &&
                                        !d.revoked && (
                                            <Button
                                                size="sm"
                                                variant="ghost"
                                                className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                onClick={() => {
                                                    if (
                                                        window.confirm(
                                                            'Revoke this certificate and terminate its connection?',
                                                        )
                                                    )
                                                        router.post(
                                                            '/organizations/' +
                                                                organization.id +
                                                                '/certificates/' +
                                                                d.device_id +
                                                                '/' +
                                                                d.certificate_fingerprint +
                                                                '/revoke',
                                                        );
                                                }}
                                            >
                                                Revoke cert
                                            </Button>
                                        )}
                                </div>
                            </div>

                            <div className="flex flex-wrap items-center justify-between gap-2">
                                <p className="text-xs text-muted-foreground">
                                    Last sample: {d.sample_received_at ?? 'No sample received'}
                                </p>
                                <Button
                                    size="sm"
                                    variant="outline"
                                    disabled={Boolean(loadingRollup[d.device_id])}
                                    onClick={() => void loadRollup(d.device_id)}
                                >
                                    {loadingRollup[d.device_id] ? 'Loading 24h rollup…' : 'Load 24h rollup'}
                                </Button>
                            </div>

                            {rollupError[d.device_id] && (
                                <p className="text-xs text-destructive">{rollupError[d.device_id]}</p>
                            )}

                            {rollups[d.device_id] && (
                                <div className="grid gap-3 sm:grid-cols-4 rounded-lg border bg-muted/30 p-3">
                                    <div>
                                        <p className="text-xs text-muted-foreground">24h samples</p>
                                        <p className="font-semibold">{formatNum(rollups[d.device_id].sample_count)}</p>
                                    </div>
                                    <div>
                                        <p className="text-xs text-muted-foreground">24h max RAM</p>
                                        <p className="font-semibold">{bytes(rollups[d.device_id].max_memory_bytes)}</p>
                                    </div>
                                    <div>
                                        <p className="text-xs text-muted-foreground">24h avg RAM</p>
                                        <p className="font-semibold">
                                            {bytes(
                                                rollups[d.device_id].avg_memory_bytes != null
                                                    ? Math.round(rollups[d.device_id].avg_memory_bytes!)
                                                    : null,
                                            )}
                                        </p>
                                    </div>
                                    <div>
                                        <p className="text-xs text-muted-foreground">24h OOM kills</p>
                                        <p className="font-semibold">
                                            {formatNum(rollups[d.device_id].total_oom_kills)}
                                        </p>
                                    </div>
                                </div>
                            )}

                            <div className="grid gap-2.5 sm:grid-cols-3">
                                {[
                                    { label: 'RAM', value: bytes(sample?.memory_current_bytes) },
                                    { label: 'Peak RAM', value: bytes(sample?.memory_peak_bytes) },
                                    { label: 'Swap', value: bytes(sample?.swap_current_bytes) },
                                    { label: 'CPU time (µs)', value: formatNum(sample?.cpu_usage_usec) },
                                    { label: 'Processes', value: formatNum(sample?.pids_current) },
                                    { label: 'OOM kills', value: formatNum(sample?.oom_kills) },
                                    { label: 'Disk available', value: bytes(sample?.disk_available_bytes) },
                                    { label: 'Disk read total', value: bytes(sample?.io_read_bytes) },
                                    { label: 'Disk write total', value: bytes(sample?.io_write_bytes) },
                                ].map((v) => (
                                    <div className="rounded-lg border bg-background p-3" key={v.label}>
                                        <p className="text-[11px] text-muted-foreground">{v.label}</p>
                                        <p className="mt-0.5 font-medium text-sm">{v.value}</p>
                                    </div>
                                ))}
                            </div>
                        </CardContent>
                    </Card>
                );
            })}

            {certificateApprovalEnabled && (
                <div className="rounded-xl border bg-card">
                    <button
                        type="button"
                        onClick={() => setShowCsrApproval((prev) => !prev)}
                        className="flex w-full items-center justify-between gap-2 px-6 py-4 text-left text-sm font-medium hover:bg-muted/40 transition-colors rounded-xl"
                    >
                        <span className="flex items-center gap-2">
                            <KeyRound className="size-4 text-muted-foreground" />
                            Advanced: Approve a manual device CSR
                        </span>
                        {showCsrApproval ? (
                            <ChevronDown className="size-4 text-muted-foreground" />
                        ) : (
                            <ChevronRight className="size-4 text-muted-foreground" />
                        )}
                    </button>

                    {showCsrApproval && (
                        <div className="border-t px-6 py-5">
                            <p className="mb-3 text-xs text-muted-foreground">
                                Paste the signed CSR JSON printed by your agent. Grants expire in 15 minutes.
                            </p>
                            <form
                                className="space-y-3"
                                onSubmit={(event) => {
                                    event.preventDefault();
                                    if (window.confirm('Approve this exact device certificate request?'))
                                        approval.post('/organizations/' + organization.id + '/certificates/approve', {
                                            onSuccess: () => approval.reset(),
                                        });
                                }}
                            >
                                <textarea
                                    required
                                    maxLength={20000}
                                    aria-label="Signed certificate request JSON"
                                    placeholder='{"csr_pem": "...", ...}'
                                    className="min-h-32 w-full rounded-md border bg-background p-3 font-mono text-xs"
                                    value={approval.data.request_json}
                                    onChange={(e) => approval.setData('request_json', e.target.value)}
                                />
                                <Button type="submit" size="sm" disabled={approval.processing || !approval.data.request_json}>
                                    Approve CSR
                                </Button>
                                {approval.errors.request_json && (
                                    <p className="text-xs text-destructive">{approval.errors.request_json}</p>
                                )}
                            </form>
                        </div>
                    )}
                </div>
            )}
        </AppShell>
    );
}
