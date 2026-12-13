import { Head, Link, router, useForm } from '@inertiajs/react';
import { ClipboardList, FileSearch, FolderCode, Gauge, ShieldAlert } from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { cn } from '@/lib/utils';

type Intent = {
    id: string;
    state: 'pending_approval' | 'cancelled' | 'claimed' | 'succeeded' | 'failed' | 'unknown';
    binding_id: string;
    request_id: string;
    operation_digest: string;
    project_target: {
        alias: string | null;
        display_name: string;
        machine_role: string | null;
        environment: string | null;
        workspace: { workspace_name: string; requested_root: string };
    } | null;
};

type Machine = {
    device_id: string;
    display_name: string;
    alias: string | null;
    machine_role: string | null;
    environment: string | null;
    online: boolean;
    workspaces: { workspace_id: string; workspace_name: string; requested_root: string }[];
};

const stateStyle: Record<Intent['state'], { label: string; className: string }> = {
    pending_approval: {
        label: 'Pending',
        className: 'bg-amber-100 text-amber-900 dark:bg-amber-950 dark:text-amber-300',
    },
    claimed: {
        label: 'Running',
        className: 'bg-blue-100 text-blue-900 dark:bg-blue-950 dark:text-blue-300',
    },
    succeeded: {
        label: 'Succeeded',
        className: 'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
    },
    failed: {
        label: 'Failed',
        className: 'bg-destructive/15 text-destructive',
    },
    cancelled: {
        label: 'Cancelled',
        className: 'bg-muted text-muted-foreground',
    },
    unknown: {
        label: 'Outcome unknown',
        className: 'bg-muted text-muted-foreground',
    },
};

const selectClass =
    'h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus:outline-none focus:ring-2 focus:ring-ring/50';

export default function JobIntents({
    organizationId,
    project,
    projectContext,
    intents,
    canSubmit,
    requestQuota,
    operationsEnabled = false,
}: {
    organizationId: string;
    project: { id: string; name: string };
    projectContext: { machines: Machine[] } | null;
    intents: Intent[];
    canSubmit: boolean;
    requestQuota: {
        request_limit: number | null;
        used: number;
        remaining: number | null;
        window_unit: 'day' | 'week' | 'month';
        resets_at: string;
    } | null;
    operationsEnabled?: boolean;
}) {
    const base = '/organizations/' + organizationId + '/projects/' + project.id;
    const form = useForm({ machine: '', workspace: '', path: '', request_id: '' });
    const machines = projectContext?.machines ?? [];
    const selected = machines.find((m) => 'id:' + m.device_id === form.data.machine);

    return (
        <AppShell
            breadcrumbs={[
                { label: 'Organizations', href: '/dashboard' },
                { label: 'Organization', href: '/organizations/' + organizationId },
                { label: project.name, href: base },
                { label: 'Job requests' },
            ]}
            title="Job requests"
            subtitle="Inspect recent MCP and browser job requests for this project, or run a quick file read test."
            navItems={[
                { label: 'Configuration', href: base, icon: <FolderCode className="size-4" /> },
                {
                    label: 'Job requests',
                    href: base + '/jobs',
                    active: true,
                    icon: <ClipboardList className="size-4" />,
                    badge: intents.length,
                },
            ]}
        >
            <Head title={`Job requests · ${project.name}`} />

            {!operationsEnabled && (
                <div className="flex items-start gap-2.5 rounded-xl border bg-background p-4 text-sm text-muted-foreground">
                    <ShieldAlert className="mt-0.5 size-4 shrink-0" />
                    <p>
                        Production operations are currently disabled on this server. Requests are recorded as durable
                        intents only.
                    </p>
                </div>
            )}

            <div className="grid gap-6 lg:grid-cols-3">
                {/* Left column: Quick read test + Quota */}
                <div className="space-y-6 lg:col-span-1">
                    {requestQuota && (
                        <Card>
                            <CardHeader className="pb-3">
                                <CardTitle className="flex items-center gap-2 text-base">
                                    <Gauge className="size-4 text-primary" />
                                    Request quota
                                </CardTitle>
                                <CardDescription>
                                    Organization-wide usage ({requestQuota.window_unit} window).
                                </CardDescription>
                            </CardHeader>
                            <CardContent className="space-y-2 text-sm">
                                <div className="flex items-baseline justify-between">
                                    <span className="text-2xl font-semibold">
                                        {requestQuota.used.toLocaleString()}
                                    </span>
                                    <span className="text-xs text-muted-foreground">
                                        {requestQuota.request_limit === null
                                            ? 'Unlimited'
                                            : `${requestQuota.remaining?.toLocaleString()} of ${requestQuota.request_limit.toLocaleString()} left`}
                                    </span>
                                </div>
                                <p className="text-xs text-muted-foreground">
                                    Resets {new Date(requestQuota.resets_at).toLocaleString(undefined, { timeZone: 'UTC' })}{' '}
                                    UTC
                                </p>
                                {requestQuota.remaining === 0 && (
                                    <p role="status" className="text-xs text-destructive">
                                        Quota exhausted until reset. Retries of existing requests are still allowed.
                                    </p>
                                )}
                            </CardContent>
                        </Card>
                    )}

                    <Card>
                        <CardHeader className="pb-3">
                            <CardTitle className="flex items-center gap-2 text-base">
                                <FileSearch className="size-4 text-primary" />
                                Quick read test
                            </CardTitle>
                            <CardDescription>
                                Test reading a relative file path from an online machine workspace.
                            </CardDescription>
                        </CardHeader>
                        <CardContent>
                            {canSubmit && machines.length > 0 ? (
                                <form
                                    className="space-y-3"
                                    onSubmit={(e) => {
                                        e.preventDefault();
                                        form.transform((data) => ({
                                            ...data,
                                            request_id: data.request_id || crypto.randomUUID(),
                                        }));
                                        form.post(base + '/jobs/routed', {
                                            preserveScroll: true,
                                            onSuccess: () => form.reset(),
                                        });
                                    }}
                                >
                                    <div className="space-y-1.5">
                                        <Label htmlFor="job-machine" className="text-xs">
                                            Machine
                                        </Label>
                                        <select
                                            id="job-machine"
                                            required
                                            className={selectClass}
                                            value={form.data.machine}
                                            onChange={(e) =>
                                                form.setData({
                                                    ...form.data,
                                                    machine: e.target.value,
                                                    workspace: '',
                                                    request_id: crypto.randomUUID(),
                                                })
                                            }
                                        >
                                            <option value="">Select project machine…</option>
                                            {machines.map((m) => (
                                                <option
                                                    key={m.device_id}
                                                    value={'id:' + m.device_id}
                                                    disabled={!m.online}
                                                >
                                                    {m.alias ?? m.display_name} ({m.environment ?? 'unconfigured'}) ·{' '}
                                                    {m.online ? 'online' : 'offline'}
                                                </option>
                                            ))}
                                        </select>
                                    </div>

                                    <div className="space-y-1.5">
                                        <Label htmlFor="job-workspace" className="text-xs">
                                            Workspace
                                        </Label>
                                        <select
                                            id="job-workspace"
                                            required
                                            disabled={!selected}
                                            className={selectClass}
                                            value={form.data.workspace}
                                            onChange={(e) =>
                                                form.setData({
                                                    ...form.data,
                                                    workspace: e.target.value,
                                                    request_id: crypto.randomUUID(),
                                                })
                                            }
                                        >
                                            <option value="">Select workspace…</option>
                                            {selected?.workspaces.map((w) => (
                                                <option key={w.workspace_id} value={w.workspace_id}>
                                                    {w.workspace_name} · {w.requested_root}
                                                </option>
                                            ))}
                                        </select>
                                    </div>

                                    <div className="space-y-1.5">
                                        <Label htmlFor="job-path" className="text-xs">
                                            Relative file path
                                        </Label>
                                        <Input
                                            id="job-path"
                                            placeholder="README.md"
                                            required
                                            className="font-mono text-xs"
                                            value={form.data.path}
                                            onChange={(e) =>
                                                form.setData({
                                                    ...form.data,
                                                    path: e.target.value,
                                                    request_id: crypto.randomUUID(),
                                                })
                                            }
                                        />
                                    </div>

                                    <Button
                                        type="submit"
                                        className="w-full"
                                        disabled={
                                            form.processing ||
                                            !selected?.online ||
                                            !form.data.workspace ||
                                            !form.data.path
                                        }
                                    >
                                        {form.processing ? 'Submitting…' : 'Submit read request'}
                                    </Button>

                                    {(form.errors.machine ||
                                        form.errors.workspace ||
                                        form.errors.path ||
                                        form.errors.request_id) && (
                                        <p className="text-xs text-destructive">
                                            {form.errors.machine ||
                                                form.errors.workspace ||
                                                form.errors.path ||
                                                form.errors.request_id}
                                        </p>
                                    )}
                                </form>
                            ) : (
                                <p className="text-sm text-muted-foreground">
                                    Grant yourself access to a bound workspace in{' '}
                                    <Link href={base} className="underline underline-offset-4">
                                        Configuration
                                    </Link>{' '}
                                    first.
                                </p>
                            )}
                        </CardContent>
                    </Card>
                </div>

                {/* Right column: Recent requests */}
                <Card className="lg:col-span-2">
                    <CardHeader>
                        <CardTitle>Recent requests</CardTitle>
                        <CardDescription>Latest 100 job intents in this project scoped to your account.</CardDescription>
                    </CardHeader>
                    <CardContent className="space-y-2.5">
                        {intents.length === 0 && (
                            <div className="rounded-lg border border-dashed py-12 text-center">
                                <ClipboardList className="mx-auto mb-2 size-8 text-muted-foreground/60" />
                                <p className="text-sm font-medium">No job requests yet</p>
                                <p className="mt-1 text-xs text-muted-foreground">
                                    Requests sent from your MCP client or the quick read form will appear here.
                                </p>
                            </div>
                        )}

                        {intents.map((i) => {
                            const style = stateStyle[i.state];
                            return (
                                <div
                                    key={i.id}
                                    className="flex flex-wrap items-center justify-between gap-3 rounded-lg border bg-background p-3.5"
                                >
                                    <div className="min-w-0 space-y-1">
                                        <div className="flex flex-wrap items-center gap-2">
                                            <Badge variant="secondary" className={cn(style.className)}>
                                                {style.label}
                                            </Badge>
                                            {i.project_target && (
                                                <span className="text-xs font-medium">
                                                    {i.project_target.alias ?? i.project_target.display_name} ·{' '}
                                                    {i.project_target.workspace.workspace_name}
                                                </span>
                                            )}
                                        </div>
                                        <p className="break-all font-mono text-[11px] text-muted-foreground">
                                            ID: {i.id}
                                        </p>
                                    </div>

                                    <div className="flex items-center gap-2">
                                        {(i.state === 'succeeded' || i.state === 'failed') && (
                                            <Link href={base + '/jobs/' + i.id + '/result'}>
                                                <Button size="sm" variant="outline">
                                                    View output
                                                </Button>
                                            </Link>
                                        )}
                                        {i.state === 'pending_approval' && (
                                            <Button
                                                size="sm"
                                                variant="ghost"
                                                className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                onClick={() => {
                                                    if (window.confirm('Cancel this pending request?'))
                                                        router.post(base + '/jobs/' + i.id + '/cancel');
                                                }}
                                            >
                                                Cancel
                                            </Button>
                                        )}
                                    </div>
                                </div>
                            );
                        })}
                    </CardContent>
                </Card>
            </div>
        </AppShell>
    );
}
