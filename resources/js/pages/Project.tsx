import { useState } from 'react';
import { Head, Link, router, useForm } from '@inertiajs/react';
import {
    AlertTriangle,
    CheckCircle2,
    Circle,
    ClipboardList,
    FolderCode,
    FolderGit2,
    Monitor,
    Plus,
    ShieldCheck,
    Terminal,
    Trash2,
    UserPlus,
    Users,
} from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { CopyButton } from '@/components/CopyButton';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { cn } from '@/lib/utils';

type Member = { user_id: string; name: string; role: string };
type Workspace = { id: string; name: string };
type Device = { id: string; display_name: string; revoked: boolean };
type Binding = { id: string; workspace_id: string; device_name: string; requested_root: string; state: string };
type Grant = { binding_id: string; user_id: string; capability: string };
type MachineMetadata = {
    device_id: string;
    display_name: string;
    alias: string | null;
    machine_role: string | null;
    environment: string | null;
    description: string | null;
};
type ProjectContext = {
    machines: (MachineMetadata & {
        online: boolean;
        workspaces: {
            binding_id: string;
            workspace_id: string;
            workspace_name: string;
            requested_root: string;
            requested_capability: string;
        }[];
    })[];
    local_approval_required: boolean;
    remote_execution_enabled: boolean;
};

type ProjectTab = 'workspaces' | 'machines' | 'members';

const selectClass =
    'h-9 rounded-md border border-input bg-background px-3 text-sm focus:outline-none focus:ring-2 focus:ring-ring/50 max-w-full';

const capabilityLabel: Record<string, string> = {
    read: 'Read only',
    write: 'Read + Write files',
    execute: 'Read + Shell execute',
};

function BindingForm({ base, workspace, devices }: { base: string; workspace: Workspace; devices: Device[] }) {
    const activeDevices = devices.filter((d) => !d.revoked);
    const form = useForm({
        device_id: activeDevices.length === 1 ? activeDevices[0].id : '',
        requested_root: '',
    });

    return (
        <form
            className="space-y-2.5 rounded-lg border border-dashed bg-muted/20 p-3.5"
            onSubmit={(e) => {
                e.preventDefault();
                form.post(base + '/workspaces/' + workspace.id + '/bindings', {
                    preserveScroll: true,
                    onSuccess: () => form.reset('requested_root'),
                });
            }}
        >
            <p className="text-xs font-medium text-muted-foreground">Bind a machine folder to this workspace</p>
            <div className="flex flex-wrap items-center gap-2">
                <select
                    aria-label="Device"
                    required
                    className={selectClass}
                    value={form.data.device_id}
                    onChange={(e) => form.setData('device_id', e.target.value)}
                >
                    <option value="">Select machine…</option>
                    {activeDevices.map((d) => (
                        <option key={d.id} value={d.id}>
                            {d.display_name}
                        </option>
                    ))}
                </select>
                <Input
                    aria-label="Local folder path"
                    className="flex-1 min-w-[220px] max-w-md bg-background font-mono text-xs"
                    required
                    placeholder="/home/user/Projects/my-app"
                    value={form.data.requested_root}
                    onChange={(e) => form.setData('requested_root', e.target.value)}
                />
                <Button type="submit" size="sm" disabled={form.processing || activeDevices.length === 0}>
                    <Plus className="size-4" />
                    Bind folder
                </Button>
            </div>
            {(form.errors.device_id || form.errors.requested_root) && (
                <p className="text-xs text-destructive">{form.errors.device_id || form.errors.requested_root}</p>
            )}
            {activeDevices.length === 0 && (
                <p className="text-xs text-amber-700 dark:text-amber-400">
                    No active machines enrolled in this organization yet. Enroll an agent first.
                </p>
            )}
        </form>
    );
}

function GrantForm({
    base,
    binding,
    members,
    operationsEnabled,
}: {
    base: string;
    binding: Binding;
    members: Member[];
    operationsEnabled: boolean;
}) {
    const defaultUser = members.length === 1 ? members[0].user_id : '';
    const form = useForm({ user_id: defaultUser, capability: 'execute' });
    const member = members.find((m) => m.user_id === form.data.user_id);

    return (
        <form
            className="flex flex-wrap items-center gap-2 pt-2 border-t"
            onSubmit={(e) => {
                e.preventDefault();
                form.post(base + '/bindings/' + binding.id + '/grants', {
                    preserveScroll: true,
                    onSuccess: () => form.reset(),
                });
            }}
        >
            <select
                aria-label="Grant member"
                required
                className={selectClass}
                value={form.data.user_id}
                onChange={(e) => {
                    const nextMember = members.find((m) => m.user_id === e.target.value);
                    form.setData({
                        user_id: e.target.value,
                        capability: nextMember?.role === 'viewer' ? 'read' : form.data.capability,
                    });
                }}
            >
                <option value="">Grant access to member…</option>
                {members.map((m) => (
                    <option key={m.user_id} value={m.user_id}>
                        {m.name} ({m.role})
                    </option>
                ))}
            </select>
            <select
                aria-label="Capability"
                className={selectClass}
                value={member?.role === 'viewer' ? 'read' : form.data.capability}
                onChange={(e) => form.setData('capability', e.target.value)}
            >
                <option value="read">Read only</option>
                {member?.role !== 'viewer' && operationsEnabled && <option value="write">Read + Write files</option>}
                {member?.role !== 'viewer' && <option value="execute">Read + Shell execute</option>}
            </select>
            <Button type="submit" size="sm" variant="secondary" disabled={form.processing}>
                Save grant
            </Button>
            {(form.errors.user_id || form.errors.capability) && (
                <p className="w-full text-xs text-destructive">{form.errors.user_id || form.errors.capability}</p>
            )}
        </form>
    );
}

function MachineContextForm({
    base,
    machine,
    online,
}: {
    base: string;
    machine: MachineMetadata;
    online?: boolean;
}) {
    const suggestedAlias =
        machine.alias ??
        machine.display_name
            .toLowerCase()
            .replace(/[^a-z0-9-]+/g, '-')
            .replace(/^[^a-z]+/, 'm-')
            .replace(/-+$/, '')
            .slice(0, 63);

    const form = useForm({
        device_id: machine.device_id,
        alias: machine.alias ?? '',
        machine_role: machine.machine_role ?? '',
        environment: machine.environment ?? '',
        description: machine.description ?? '',
    });

    const isConfigured = Boolean(machine.alias && machine.machine_role && machine.environment);
    const allowsExecution = machine.environment === 'development' || machine.environment === 'testing';

    return (
        <form
            className="space-y-4 rounded-xl border bg-background p-4"
            onSubmit={(e) => {
                e.preventDefault();
                form.post(base + '/machines', { preserveScroll: true });
            }}
        >
            <div className="flex flex-wrap items-center justify-between gap-2 border-b pb-3">
                <div className="flex items-center gap-2.5">
                    <span className="flex size-8 items-center justify-center rounded-md bg-muted">
                        <Monitor className="size-4" />
                    </span>
                    <div>
                        <div className="font-medium leading-tight">{machine.display_name}</div>
                        <div className="font-mono text-[11px] text-muted-foreground">{machine.device_id}</div>
                    </div>
                </div>
                <div className="flex flex-wrap items-center gap-1.5">
                    {online !== undefined && (
                        <Badge
                            variant="outline"
                            className={cn(
                                online
                                    ? 'border-emerald-300 bg-emerald-50 text-emerald-800 dark:border-emerald-800 dark:bg-emerald-950 dark:text-emerald-300'
                                    : 'text-muted-foreground',
                            )}
                        >
                            <span
                                className={cn(
                                    'size-1.5 rounded-full',
                                    online ? 'bg-emerald-500' : 'bg-muted-foreground/50',
                                )}
                            />
                            {online ? 'Online' : 'Offline'}
                        </Badge>
                    )}
                    {isConfigured ? (
                        <Badge variant={allowsExecution ? 'secondary' : 'outline'}>
                            {allowsExecution ? 'Ready for Write / Shell' : `Read-only (${machine.environment})`}
                        </Badge>
                    ) : (
                        <Badge
                            variant="outline"
                            className="border-amber-300 bg-amber-50 text-amber-900 dark:border-amber-800 dark:bg-amber-950 dark:text-amber-300"
                        >
                            Needs setup
                        </Badge>
                    )}
                </div>
            </div>

            <div className="grid gap-3 md:grid-cols-3">
                <div className="space-y-1.5">
                    <Label htmlFor={`alias-${machine.device_id}`} className="text-xs">
                        Machine alias
                    </Label>
                    <Input
                        id={`alias-${machine.device_id}`}
                        required
                        maxLength={63}
                        pattern="[a-z][a-z0-9-]*"
                        placeholder={suggestedAlias || 'laptop-1'}
                        value={form.data.alias}
                        onChange={(e) => form.setData('alias', e.target.value)}
                    />
                    <p className="text-[11px] text-muted-foreground">Lowercase letters, numbers, hyphens.</p>
                </div>

                <div className="space-y-1.5">
                    <Label htmlFor={`role-${machine.device_id}`} className="text-xs">
                        Machine role
                    </Label>
                    <Input
                        id={`role-${machine.device_id}`}
                        required
                        maxLength={63}
                        pattern="[a-z][a-z0-9-]*"
                        placeholder="development"
                        value={form.data.machine_role}
                        onChange={(e) => form.setData('machine_role', e.target.value)}
                    />
                    <p className="text-[11px] text-muted-foreground">e.g. development, workstation, server.</p>
                </div>

                <div className="space-y-1.5">
                    <Label htmlFor={`env-${machine.device_id}`} className="text-xs">
                        Environment
                    </Label>
                    <select
                        id={`env-${machine.device_id}`}
                        className={selectClass + ' w-full'}
                        required
                        value={form.data.environment}
                        onChange={(e) => form.setData('environment', e.target.value)}
                    >
                        <option value="">Select environment…</option>
                        <option value="development">development (allows write &amp; shell)</option>
                        <option value="testing">testing (allows write &amp; shell)</option>
                        <option value="staging">staging (read-only)</option>
                        <option value="production">production (read-only)</option>
                        <option value="other">other (read-only)</option>
                    </select>
                </div>
            </div>

            <div className="space-y-1.5">
                <Label htmlFor={`desc-${machine.device_id}`} className="text-xs">
                    Description (optional)
                </Label>
                <Input
                    id={`desc-${machine.device_id}`}
                    maxLength={500}
                    placeholder="Short note on what this machine is used for (no secrets)"
                    value={form.data.description}
                    onChange={(e) => form.setData('description', e.target.value)}
                />
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-2">
                    <Button type="submit" size="sm" disabled={form.processing}>
                        {form.processing ? 'Saving…' : 'Save machine settings'}
                    </Button>
                    {!isConfigured && (
                        <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            onClick={() =>
                                form.setData({
                                    ...form.data,
                                    alias: form.data.alias || suggestedAlias || 'dev-box',
                                    machine_role: form.data.machine_role || 'development',
                                    environment: form.data.environment || 'development',
                                })
                            }
                        >
                            Fill dev defaults
                        </Button>
                    )}
                </div>
                {(form.errors.alias ||
                    form.errors.machine_role ||
                    form.errors.environment ||
                    form.errors.description ||
                    form.errors.device_id) && (
                    <p className="text-xs text-destructive">
                        {form.errors.alias ||
                            form.errors.machine_role ||
                            form.errors.environment ||
                            form.errors.description ||
                            form.errors.device_id}
                    </p>
                )}
            </div>
        </form>
    );
}

export default function Project({
    organizationId,
    detail,
    canManage,
    eligibleMembers,
    devices,
    machines,
    projectContext,
    operationsEnabled = false,
}: {
    organizationId: string;
    detail: {
        project: { id: string; name: string; role: string };
        workspaces: Workspace[];
        members: Member[];
        bindings: Binding[];
        grants: Grant[];
    };
    canManage: boolean;
    eligibleMembers: Member[];
    devices: Device[];
    machines: MachineMetadata[];
    projectContext: ProjectContext | null;
    operationsEnabled?: boolean;
}) {
    const { project, workspaces, members, bindings, grants } = detail;
    const base = '/organizations/' + organizationId + '/projects/' + project.id;
    const workspaceForm = useForm({ name: '' });
    const memberForm = useForm({ user_id: '', role: 'developer' });
    const [activeTab, setActiveTab] = useState<ProjectTab>('workspaces');

    const activeBindings = bindings.filter((b) => b.state === 'pending');
    const hasWorkspace = workspaces.length > 0;
    const hasBinding = activeBindings.length > 0;
    const hasGrant = grants.length > 0;
    const machinesConfigured =
        machines.length > 0 && machines.every((m) => Boolean(m.alias && m.machine_role && m.environment));
    const setupComplete = hasWorkspace && hasBinding && hasGrant && machinesConfigured;

    const onlineByDeviceId = new Map((projectContext?.machines ?? []).map((m) => [m.device_id, m.online]));
    const unconfiguredMachinesCount = machines.filter((m) => !(m.alias && m.machine_role && m.environment)).length;

    const setupSteps = [
        {
            num: 1,
            title: 'Create workspace',
            done: hasWorkspace,
            tab: 'workspaces' as ProjectTab,
            detail: hasWorkspace ? `${workspaces.length} created` : 'Name a workspace below',
        },
        {
            num: 2,
            title: 'Bind machine folder',
            done: hasBinding,
            tab: 'workspaces' as ProjectTab,
            detail: hasBinding ? `${activeBindings.length} bound` : 'Link a local path to a device',
        },
        {
            num: 3,
            title: 'Grant member access',
            done: hasGrant,
            tab: 'workspaces' as ProjectTab,
            detail: hasGrant ? `${grants.length} grant${grants.length === 1 ? '' : 's'}` : 'Choose Read / Write / Shell',
        },
        {
            num: 4,
            title: 'Set machine environment',
            done: machinesConfigured,
            tab: 'machines' as ProjectTab,
            detail: machinesConfigured
                ? 'Configured'
                : hasBinding
                  ? 'Pick alias & development env'
                  : 'Available after step 2',
        },
    ];

    return (
        <AppShell
            breadcrumbs={[
                { label: 'Organizations', href: '/dashboard' },
                { label: 'Organization', href: '/organizations/' + organizationId },
                { label: project.name },
            ]}
            title={project.name}
            subtitle="Configure local workspace roots, machine environments, and member permissions for MCP access."
            badges={
                <>
                    <Badge variant="secondary" className="capitalize">
                        {project.role}
                    </Badge>
                    {operationsEnabled && (
                        <Badge className="bg-emerald-600 text-white hover:bg-emerald-600">Operations enabled</Badge>
                    )}
                </>
            }
            actions={
                <>
                    <CopyButton value={project.id} label="Copy Project UUID" copiedLabel="UUID Copied" />
                    <Link href={base + '/jobs'}>
                        <Button size="sm" variant="outline" className="gap-1.5">
                            <ClipboardList className="size-4" />
                            Job requests
                        </Button>
                    </Link>
                </>
            }
            navItems={[
                { label: 'Configuration', href: base, active: true, icon: <FolderCode className="size-4" /> },
                { label: 'Job requests', href: base + '/jobs', icon: <ClipboardList className="size-4" /> },
            ]}
        >
            <Head title={project.name} />

            {/* Guided Setup Checklist (shown prominently until complete, compact when done) */}
            {canManage && !setupComplete && (
                <Card className="border-primary/25 bg-primary/[0.03]">
                    <CardHeader className="pb-3">
                        <CardTitle className="flex items-center gap-2 text-base">
                            <ShieldCheck className="size-4 text-primary" />
                            Project setup checklist
                        </CardTitle>
                        <CardDescription>
                            Complete these 4 steps so your MCP client can read, edit, or run commands on your machine.
                        </CardDescription>
                    </CardHeader>
                    <CardContent>
                        <div className="grid gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
                            {setupSteps.map((step) => (
                                <button
                                    key={step.num}
                                    type="button"
                                    onClick={() => setActiveTab(step.tab)}
                                    className={cn(
                                        'flex items-start gap-2.5 rounded-lg border bg-background p-3 text-left transition-colors hover:border-primary/40',
                                        step.done && 'border-emerald-200 bg-emerald-50/40 dark:border-emerald-900 dark:bg-emerald-950/20',
                                    )}
                                >
                                    {step.done ? (
                                        <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-emerald-600" />
                                    ) : (
                                        <Circle className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                                    )}
                                    <div className="min-w-0">
                                        <div className="text-xs font-semibold">
                                            {step.num}. {step.title}
                                        </div>
                                        <div className="mt-0.5 text-[11px] text-muted-foreground">{step.detail}</div>
                                    </div>
                                </button>
                            ))}
                        </div>
                    </CardContent>
                </Card>
            )}

            {/* Warning if machines still need environment configured */}
            {canManage && unconfiguredMachinesCount > 0 && activeTab !== 'machines' && (
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-200 bg-amber-50/70 px-4 py-3 text-sm text-amber-950 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
                    <div className="flex items-center gap-2.5">
                        <AlertTriangle className="size-4 shrink-0 text-amber-600" />
                        <span>
                            <strong>{unconfiguredMachinesCount} bound machine</strong> still needs an alias and{' '}
                            <code className="rounded bg-amber-100 px-1 py-0.5 text-xs dark:bg-amber-900/60">
                                development
                            </code>{' '}
                            environment before Write or Shell commands are allowed.
                        </span>
                    </div>
                    <Button size="sm" variant="outline" onClick={() => setActiveTab('machines')}>
                        Configure machine
                    </Button>
                </div>
            )}

            {/* Tabs */}
            <div className="inline-flex flex-wrap rounded-lg border bg-background p-1 shadow-2xs">
                {(
                    [
                        { key: 'workspaces', label: 'Workspaces & Access', count: workspaces.length, icon: FolderGit2 },
                        {
                            key: 'machines',
                            label: 'Machines',
                            count: Math.max(machines.length, projectContext?.machines.length ?? 0),
                            icon: Monitor,
                            alert: unconfiguredMachinesCount > 0,
                        },
                        { key: 'members', label: 'Members', count: members.length, icon: Users },
                    ] as const
                ).map((tab) => {
                    const Icon = tab.icon;
                    return (
                        <button
                            key={tab.key}
                            type="button"
                            onClick={() => setActiveTab(tab.key)}
                            className={cn(
                                'inline-flex items-center gap-2 rounded-md px-3.5 py-1.5 text-sm font-medium transition-colors',
                                activeTab === tab.key
                                    ? 'bg-primary text-primary-foreground shadow-2xs'
                                    : 'text-muted-foreground hover:text-foreground',
                            )}
                        >
                            <Icon className="size-4" />
                            <span>{tab.label}</span>
                            <span
                                className={cn(
                                    'rounded-full px-1.5 text-[11px]',
                                    activeTab === tab.key
                                        ? 'bg-primary-foreground/20'
                                        : 'bg-muted text-muted-foreground',
                                )}
                            >
                                {tab.count}
                            </span>
                            {'alert' in tab && tab.alert && (
                                <span className="size-2 rounded-full bg-amber-500" title="Needs configuration" />
                            )}
                        </button>
                    );
                })}
            </div>

            {/* TAB 1: WORKSPACES & ACCESS */}
            {activeTab === 'workspaces' && (
                <div className="space-y-4">
                    <Card>
                        <CardHeader className="pb-4">
                            <div className="flex flex-wrap items-start justify-between gap-4">
                                <div>
                                    <CardTitle>Workspaces</CardTitle>
                                    <CardDescription>
                                        Group local directories on your enrolled machines and control who can read,
                                        write, or run shell commands.
                                    </CardDescription>
                                </div>
                                {canManage && (
                                    <form
                                        className="flex flex-wrap items-start gap-2"
                                        onSubmit={(e) => {
                                            e.preventDefault();
                                            workspaceForm.post(base + '/workspaces', {
                                                preserveScroll: true,
                                                onSuccess: () => workspaceForm.reset(),
                                            });
                                        }}
                                    >
                                        <div className="space-y-1">
                                            <Input
                                                aria-label="Workspace name"
                                                className="w-52"
                                                required
                                                maxLength={120}
                                                placeholder="Workspace name (e.g. Main)"
                                                value={workspaceForm.data.name}
                                                onChange={(e) => workspaceForm.setData('name', e.target.value)}
                                            />
                                            {workspaceForm.errors.name && (
                                                <p className="text-xs text-destructive">{workspaceForm.errors.name}</p>
                                            )}
                                        </div>
                                        <Button type="submit" disabled={workspaceForm.processing} className="gap-1.5">
                                            <Plus className="size-4" />
                                            Create workspace
                                        </Button>
                                    </form>
                                )}
                            </div>
                        </CardHeader>

                        <CardContent className="space-y-4">
                            {workspaces.length === 0 && (
                                <div className="rounded-lg border border-dashed py-10 text-center">
                                    <FolderGit2 className="mx-auto mb-2.5 size-8 text-muted-foreground/60" />
                                    <p className="font-medium">No workspaces yet</p>
                                    <p className="mt-1 text-sm text-muted-foreground">
                                        Create a workspace above (for example{' '}
                                        <code className="rounded bg-muted px-1 py-0.5 text-xs">Main</code>), then bind a
                                        folder path on your machine.
                                    </p>
                                </div>
                            )}

                            {workspaces.map((w) => {
                                const wsBindings = bindings.filter((b) => b.workspace_id === w.id);
                                return (
                                    <div key={w.id} className="rounded-xl border bg-background p-4 space-y-4">
                                        <div className="flex flex-wrap items-center justify-between gap-2 border-b pb-3">
                                            <div className="flex items-center gap-2">
                                                <FolderGit2 className="size-4 text-primary" />
                                                <h2 className="font-semibold">{w.name}</h2>
                                                <Badge variant="outline" className="font-mono text-[11px]">
                                                    {w.id.slice(0, 8)}
                                                </Badge>
                                            </div>
                                            <CopyButton value={w.id} label="Copy Workspace ID" variant="ghost" />
                                        </div>

                                        {wsBindings.length === 0 && (
                                            <p className="text-xs text-muted-foreground">
                                                No machine folders bound to this workspace yet.
                                            </p>
                                        )}

                                        {wsBindings.map((b) => {
                                            const bindingGrants = grants.filter((g) => g.binding_id === b.id);
                                            const policyCmd = `roxi-agent owner-policy-set-root ~/.local/state/roxi-agent <PROFILE_ID> ${project.id} ${w.id} ${b.id} "${b.requested_root}"`;
                                            const isRevoked = b.state === 'revoked';

                                            return (
                                                <div
                                                    key={b.id}
                                                    className="rounded-lg border bg-muted/25 p-3.5 space-y-3"
                                                >
                                                    <div className="flex flex-wrap items-start justify-between gap-3">
                                                        <div className="flex items-start gap-2.5 min-w-0">
                                                            <Monitor className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                                                            <div className="min-w-0 space-y-0.5">
                                                                <div className="flex flex-wrap items-center gap-2">
                                                                    <span className="font-medium text-sm">
                                                                        {b.device_name}
                                                                    </span>
                                                                    <Badge
                                                                        variant={isRevoked ? 'destructive' : 'secondary'}
                                                                        className={cn(
                                                                            !isRevoked &&
                                                                                operationsEnabled &&
                                                                                'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
                                                                        )}
                                                                    >
                                                                        {isRevoked
                                                                            ? 'Revoked'
                                                                            : operationsEnabled
                                                                              ? 'Active binding'
                                                                              : b.state}
                                                                    </Badge>
                                                                </div>
                                                                <p className="break-all font-mono text-xs text-muted-foreground">
                                                                    {b.requested_root}
                                                                </p>
                                                            </div>
                                                        </div>

                                                        {canManage && !isRevoked && (
                                                            <Button
                                                                size="sm"
                                                                variant="ghost"
                                                                className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                                onClick={() => {
                                                                    if (window.confirm('Revoke this folder binding?'))
                                                                        router.post(
                                                                            base + '/bindings/' + b.id + '/revoke',
                                                                        );
                                                                }}
                                                            >
                                                                <Trash2 className="size-3.5" />
                                                                Revoke
                                                            </Button>
                                                        )}
                                                    </div>

                                                    {/* Local Agent Policy Command helper */}
                                                    {!isRevoked && operationsEnabled && (
                                                        <div className="rounded-md border bg-background p-2.5 space-y-1.5">
                                                            <div className="flex items-center justify-between gap-2">
                                                                <span className="flex items-center gap-1.5 text-[11px] font-medium text-muted-foreground">
                                                                    <Terminal className="size-3.5" />
                                                                    Register this folder on your agent (owner-policy)
                                                                </span>
                                                                <CopyButton
                                                                    value={policyCmd}
                                                                    label="Copy CLI command"
                                                                    size="sm"
                                                                    variant="outline"
                                                                />
                                                            </div>
                                                            <code className="block overflow-x-auto whitespace-nowrap font-mono text-[11px] text-muted-foreground">
                                                                {policyCmd}
                                                            </code>
                                                        </div>
                                                    )}

                                                    {/* Member Grants */}
                                                    <div className="space-y-2">
                                                        <p className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground">
                                                            Access grants
                                                        </p>
                                                        {bindingGrants.length === 0 && (
                                                            <p className="text-xs text-amber-700 dark:text-amber-400">
                                                                No member has access yet — add a grant below.
                                                            </p>
                                                        )}
                                                        {bindingGrants.map((g) => (
                                                            <div
                                                                key={g.user_id}
                                                                className="flex flex-wrap items-center justify-between gap-2 rounded-md border bg-background px-3 py-2 text-sm"
                                                            >
                                                                <div className="flex items-center gap-2">
                                                                    <span className="font-medium">
                                                                        {members.find((m) => m.user_id === g.user_id)
                                                                            ?.name ?? g.user_id}
                                                                    </span>
                                                                    <Badge variant="secondary">
                                                                        {capabilityLabel[g.capability] ?? g.capability}
                                                                    </Badge>
                                                                </div>
                                                                {canManage && (
                                                                    <Button
                                                                        size="sm"
                                                                        variant="ghost"
                                                                        className="h-7 text-xs text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                                        onClick={() =>
                                                                            router.post(
                                                                                base +
                                                                                    '/bindings/' +
                                                                                    b.id +
                                                                                    '/grants/' +
                                                                                    g.user_id +
                                                                                    '/remove',
                                                                            )
                                                                        }
                                                                    >
                                                                        Remove
                                                                    </Button>
                                                                )}
                                                            </div>
                                                        ))}

                                                        {canManage && !isRevoked && (
                                                            <GrantForm
                                                                base={base}
                                                                binding={b}
                                                                members={members}
                                                                operationsEnabled={operationsEnabled}
                                                            />
                                                        )}
                                                    </div>
                                                </div>
                                            );
                                        })}

                                        {canManage && (
                                            <BindingForm base={base} workspace={w} devices={devices} />
                                        )}
                                    </div>
                                );
                            })}
                        </CardContent>
                    </Card>
                </div>
            )}

            {/* TAB 2: MACHINES */}
            {activeTab === 'machines' && (
                <div className="space-y-4">
                    {canManage && (
                        <Card>
                            <CardHeader>
                                <CardTitle>Machine context &amp; environments</CardTitle>
                                <CardDescription>
                                    Give each bound machine a short alias and environment. Set environment to{' '}
                                    <code className="rounded bg-muted px-1 py-0.5 text-xs">development</code> or{' '}
                                    <code className="rounded bg-muted px-1 py-0.5 text-xs">testing</code> to enable
                                    file writes and shell execution.
                                </CardDescription>
                            </CardHeader>
                            <CardContent className="space-y-4">
                                {machines.length === 0 ? (
                                    <div className="rounded-lg border border-dashed py-8 text-center">
                                        <Monitor className="mx-auto mb-2 size-8 text-muted-foreground/60" />
                                        <p className="text-sm font-medium">No bound machines yet</p>
                                        <p className="mt-1 text-xs text-muted-foreground">
                                            Bind a machine to a workspace in the{' '}
                                            <button
                                                type="button"
                                                onClick={() => setActiveTab('workspaces')}
                                                className="underline underline-offset-4"
                                            >
                                                Workspaces &amp; Access
                                            </button>{' '}
                                            tab first.
                                        </p>
                                    </div>
                                ) : (
                                    machines.map((machine) => (
                                        <MachineContextForm
                                            key={machine.device_id}
                                            base={base}
                                            machine={machine}
                                            online={onlineByDeviceId.get(machine.device_id)}
                                        />
                                    ))
                                )}
                            </CardContent>
                        </Card>
                    )}

                    {/* Live MCP routing summary */}
                    <Card>
                        <CardHeader>
                            <CardTitle className="text-base">Effective MCP routing view</CardTitle>
                            <CardDescription>
                                Exact machines and workspaces visible to your account over MCP right now.
                            </CardDescription>
                        </CardHeader>
                        <CardContent className="space-y-3">
                            {!projectContext?.machines.length && (
                                <p className="text-sm text-muted-foreground">
                                    No machines with granted workspaces are visible to your account yet.
                                </p>
                            )}
                            {projectContext?.machines.map((machine) => (
                                <div key={machine.device_id} className="rounded-lg border bg-background p-3.5 space-y-2">
                                    <div className="flex flex-wrap items-center gap-2">
                                        <Monitor className="size-4 text-muted-foreground" />
                                        <span className="font-medium text-sm">
                                            {machine.alias ?? machine.display_name}
                                        </span>
                                        <Badge variant="secondary">{machine.machine_role ?? 'Unclassified'}</Badge>
                                        <Badge variant="secondary">{machine.environment ?? 'Unconfigured'}</Badge>
                                        <Badge
                                            variant="outline"
                                            className={cn(
                                                machine.online &&
                                                    'border-emerald-300 bg-emerald-50 text-emerald-800 dark:border-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
                                            )}
                                        >
                                            {machine.online ? 'Online' : 'Offline'}
                                        </Badge>
                                    </div>
                                    {machine.description && (
                                        <p className="text-xs text-muted-foreground">{machine.description}</p>
                                    )}
                                    <div className="space-y-1 pt-1">
                                        {machine.workspaces.map((w) => (
                                            <div
                                                key={w.binding_id}
                                                className="flex flex-wrap items-center gap-2 rounded bg-muted/40 px-2.5 py-1.5 text-xs"
                                            >
                                                <span className="font-medium">{w.workspace_name}</span>
                                                <code className="text-muted-foreground break-all">
                                                    {w.requested_root}
                                                </code>
                                                <Badge variant="secondary" className="ml-auto text-[11px]">
                                                    {capabilityLabel[w.requested_capability] ?? w.requested_capability}
                                                </Badge>
                                            </div>
                                        ))}
                                    </div>
                                </div>
                            ))}
                        </CardContent>
                    </Card>
                </div>
            )}

            {/* TAB 3: MEMBERS */}
            {activeTab === 'members' && (
                <Card>
                    <CardHeader>
                        <CardTitle>Project members</CardTitle>
                        <CardDescription>
                            Organization members must be explicitly added here before they can be granted workspace
                            access.
                        </CardDescription>
                    </CardHeader>
                    <CardContent className="space-y-4">
                        <div className="divide-y rounded-lg border">
                            {members.map((m) => (
                                <div
                                    key={m.user_id}
                                    className="flex flex-wrap items-center justify-between gap-3 p-3.5"
                                >
                                    <div className="flex items-center gap-2.5">
                                        <span className="flex size-8 items-center justify-center rounded-full bg-muted text-xs font-semibold uppercase">
                                            {m.name.slice(0, 2)}
                                        </span>
                                        <span className="text-sm font-medium">{m.name}</span>
                                        <Badge variant="secondary" className="capitalize">
                                            {m.role}
                                        </Badge>
                                    </div>
                                    {canManage && m.role !== 'owner' && (
                                        <div className="flex items-center gap-2">
                                            <Button
                                                size="sm"
                                                variant="outline"
                                                onClick={() => {
                                                    if (
                                                        window.confirm(
                                                            'Change role and clear existing workspace grants?',
                                                        )
                                                    )
                                                        router.post(base + '/members', {
                                                            user_id: m.user_id,
                                                            role: m.role === 'developer' ? 'viewer' : 'developer',
                                                        });
                                                }}
                                            >
                                                Make {m.role === 'developer' ? 'viewer' : 'developer'}
                                            </Button>
                                            <Button
                                                size="sm"
                                                variant="ghost"
                                                className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                onClick={() => {
                                                    if (window.confirm('Remove project member and grants?'))
                                                        router.post(base + '/members/' + m.user_id + '/remove');
                                                }}
                                            >
                                                Remove
                                            </Button>
                                        </div>
                                    )}
                                </div>
                            ))}
                        </div>

                        {canManage && (
                            <form
                                className="space-y-2.5 rounded-lg border bg-muted/30 p-4"
                                onSubmit={(e) => {
                                    e.preventDefault();
                                    memberForm.post(base + '/members', {
                                        preserveScroll: true,
                                        onSuccess: () => memberForm.reset(),
                                    });
                                }}
                            >
                                <Label className="flex items-center gap-1.5 text-sm font-medium">
                                    <UserPlus className="size-4 text-muted-foreground" />
                                    Add organization member to project
                                </Label>
                                <div className="flex flex-wrap gap-2">
                                    <select
                                        aria-label="Organization member"
                                        required
                                        className={selectClass}
                                        value={memberForm.data.user_id}
                                        onChange={(e) => memberForm.setData('user_id', e.target.value)}
                                    >
                                        <option value="">Select member…</option>
                                        {eligibleMembers
                                            .filter((m) => !members.some((p) => p.user_id === m.user_id))
                                            .map((m) => (
                                                <option key={m.user_id} value={m.user_id}>
                                                    {m.name}
                                                </option>
                                            ))}
                                    </select>
                                    <select
                                        aria-label="Project role"
                                        className={selectClass}
                                        value={memberForm.data.role}
                                        onChange={(e) => memberForm.setData('role', e.target.value)}
                                    >
                                        <option value="developer">Developer</option>
                                        <option value="viewer">Viewer</option>
                                    </select>
                                    <Button type="submit" size="sm" disabled={memberForm.processing}>
                                        Add member
                                    </Button>
                                </div>
                                {(memberForm.errors.user_id || memberForm.errors.role) && (
                                    <p className="text-xs text-destructive">
                                        {memberForm.errors.user_id || memberForm.errors.role}
                                    </p>
                                )}
                            </form>
                        )}
                    </CardContent>
                </Card>
            )}
        </AppShell>
    );
}
