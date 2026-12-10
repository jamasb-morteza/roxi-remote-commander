import { Head, Link, router, useForm } from '@inertiajs/react';
import { Card, CardHeader, CardTitle, CardDescription, CardContent } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { ClipboardList, ShieldAlert } from 'lucide-react';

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
export default function JobIntents({
    organizationId,
    project,
    projectContext,
    intents,
    canSubmit,
    requestQuota,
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
}) {
    const base = '/organizations/' + organizationId + '/projects/' + project.id;
    const form = useForm({ machine: '', workspace: '', path: '', request_id: '' });
    const machines = projectContext?.machines ?? [];
    const selected = machines.find((m) => 'id:' + m.device_id === form.data.machine);
    return (
        <main className="mx-auto max-w-5xl space-y-6 p-6">
            <Head title="Job requests" />
            <Link className="text-sm underline" href={base}>
                Back to {project.name}
            </Link>
            <h1 className="flex items-center gap-2 text-2xl font-semibold">
                <ClipboardList className="size-6" />
                Job requests
            </h1>
            <div className="flex gap-2 rounded-lg border p-4 text-sm">
                <ShieldAlert className="size-5 shrink-0" />
                <p>
                    Requests require explicit device consent. The read-only lease API is restricted to testing; general
                    remote execution is disabled. Cancelling a request does not terminate any running process.
                </p>
            </div>
            {requestQuota && (
                <Card>
                    <CardHeader>
                        <CardTitle>Request quota</CardTitle>
                        <CardDescription>Account usage across this organization. Independent of machine resources.</CardDescription>
                    </CardHeader>
                    <CardContent className="space-y-2 text-sm">
                        <p>
                            {requestQuota.used.toLocaleString()} used ·{' '}
                            {requestQuota.request_limit === null
                                ? 'Unlimited'
                                : `${requestQuota.remaining?.toLocaleString()} remaining`}
                        </p>
                        {requestQuota.request_limit !== null && (
                            <p>Limit: {requestQuota.request_limit.toLocaleString()}</p>
                        )}
                        <p className="text-muted-foreground">
                            Resets {new Date(requestQuota.resets_at).toLocaleString(undefined, { timeZone: 'UTC' })} UTC
                            {' '}({requestQuota.window_unit})
                        </p>
                        {requestQuota.remaining === 0 && (
                            <p role="status" className="text-destructive">
                                Request quota exhausted. New requests are denied until the reset or a policy change.
                                Existing request retries do not consume additional quota.
                            </p>
                        )}
                    </CardContent>
                </Card>
            )}
            <Card>
                <CardHeader>
                    <CardTitle>New read request</CardTitle>
                    <CardDescription>
                        Choose the intended project machine, its granted workspace and a relative file path.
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
                                form.post(base + '/jobs/routed', { onSuccess: () => form.reset() });
                            }}
                        >
                            <select aria-label="Project machine" required
                                className="h-9 w-full rounded-md border bg-background px-3 text-sm"
                                value={form.data.machine}
                                onChange={(e) => form.setData({
                                    ...form.data, machine: e.target.value, workspace: '', request_id: crypto.randomUUID(),
                                })}>
                                <option value="">Select project machine</option>
                                {machines.map((m) => (
                                    <option key={m.device_id} value={'id:' + m.device_id} disabled={!m.online}>
                                        {m.alias ?? m.display_name} · {m.machine_role ?? 'unclassified'} · {m.environment ?? 'unconfigured'} · {m.online ? 'online' : 'offline'}
                                    </option>
                                ))}
                            </select>
                            <select aria-label="Project workspace" required disabled={!selected}
                                className="h-9 w-full rounded-md border bg-background px-3 text-sm"
                                value={form.data.workspace}
                                onChange={(e) => form.setData({
                                    ...form.data, workspace: e.target.value, request_id: crypto.randomUUID(),
                                })}>
                                <option value="">Select workspace</option>
                                {selected?.workspaces.map((w) => (
                                    <option key={w.workspace_id} value={w.workspace_id}>
                                        {w.workspace_name} · {w.requested_root}
                                    </option>
                                ))}
                            </select>
                            <Input
                                aria-label="Relative path"
                                placeholder="src/lib.rs"
                                required
                                value={form.data.path}
                                onChange={(e) =>
                                    form.setData({
                                        ...form.data,
                                        path: e.target.value,
                                        request_id: crypto.randomUUID(),
                                    })
                                }
                            />
                            <Button type="submit" disabled={form.processing || !selected?.online || !form.data.workspace || !form.data.path}>
                                Request read
                            </Button>
                            <p className="text-sm text-destructive">
                                {form.errors.machine || form.errors.workspace || form.errors.path || form.errors.request_id}
                            </p>
                        </form>
                    ) : (
                        <p className="text-sm text-muted-foreground">
                            A verified account and explicit workspace grant are required.
                        </p>
                    )}
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle>My requests</CardTitle>
                    <CardDescription>Latest 100 requests in this project, scoped to your account.</CardDescription>
                </CardHeader>
                <CardContent className="space-y-3">
                    {intents.length === 0 && <p className="text-sm text-muted-foreground">No requests yet.</p>}
                    {intents.map((i) => (
                        <div
                            key={i.id}
                            className="flex flex-wrap items-center justify-between gap-3 rounded-md border p-3"
                        >
                            <div className="min-w-0">
                                <p className="break-all font-mono text-xs">{i.id}</p>
                                {i.project_target && (
                                    <p className="mt-1 break-all text-xs">
                                        {i.project_target.alias ?? i.project_target.display_name} · {i.project_target.environment ?? 'unconfigured'} · {i.project_target.workspace.workspace_name}
                                    </p>
                                )}
                                <p className="mt-1 break-all text-xs text-muted-foreground">
                                    Digest: {i.operation_digest}
                                </p>
                            </div>
                            <div className="flex items-center gap-2">
                                <Badge variant="secondary">
                                    {
                                        {
                                            pending_approval: 'Pending approval',
                                            cancelled: 'Cancelled',
                                            claimed: 'Claimed',
                                            succeeded: 'Succeeded',
                                            failed: 'Failed',
                                            unknown: 'Outcome unknown',
                                        }[i.state]
                                    }
                                </Badge>
                                {(i.state === 'succeeded' || i.state === 'failed') && (
                                    <Link className="text-sm underline" href={base + '/jobs/' + i.id + '/result'}>
                                        Result
                                    </Link>
                                )}
                                {i.state === 'pending_approval' && (
                                    <Button
                                        variant="outline"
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
                    ))}
                </CardContent>
            </Card>
        </main>
    );
}
