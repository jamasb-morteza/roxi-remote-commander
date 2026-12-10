import { Head, Link, router, useForm } from '@inertiajs/react';
import { Card, CardHeader, CardTitle, CardDescription, CardContent } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { FolderCode, Monitor, Users, ShieldCheck } from 'lucide-react';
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

const selectClass = 'h-9 border rounded-md bg-background px-3 text-sm max-w-full';
function BindingForm({ base, workspace, devices }: { base: string; workspace: Workspace; devices: Device[] }) {
    const form = useForm({ device_id: '', requested_root: '' });
    return (
        <form
            className="space-y-2 border-t pt-3"
            onSubmit={(e) => {
                e.preventDefault();
                form.post(base + '/workspaces/' + workspace.id + '/bindings', { onSuccess: () => form.reset() });
            }}
        >
            <div className="flex flex-wrap gap-2">
                <select
                    aria-label="Device"
                    required
                    className={selectClass}
                    value={form.data.device_id}
                    onChange={(e) => form.setData('device_id', e.target.value)}
                >
                    <option value="">Select device</option>
                    {devices
                        .filter((d) => !d.revoked)
                        .map((d) => (
                            <option key={d.id} value={d.id}>
                                {d.display_name}
                            </option>
                        ))}
                </select>
                <Input
                    aria-label="Requested root"
                    className="max-w-xs"
                    required
                    placeholder="/opt/my-project"
                    value={form.data.requested_root}
                    onChange={(e) => form.setData('requested_root', e.target.value)}
                />
                <Button type="submit" disabled={form.processing}>Request binding</Button>
            </div>
            <p className="text-xs text-destructive">{form.errors.device_id || form.errors.requested_root}</p>
        </form>
    );
}
function GrantForm({ base, binding, members }: { base: string; binding: Binding; members: Member[] }) {
    const form = useForm({ user_id: '', capability: 'read' });
    const member = members.find((m) => m.user_id === form.data.user_id);
    return (
        <form
            className="flex flex-wrap gap-2"
            onSubmit={(e) => {
                e.preventDefault();
                form.post(base + '/bindings/' + binding.id + '/grants', { onSuccess: () => form.reset() });
            }}
        >
            <select
                aria-label="Grant member"
                required
                className={selectClass}
                value={form.data.user_id}
                onChange={(e) => {
                    form.setData({ user_id: e.target.value, capability: 'read' });
                }}
            >
                <option value="">Select project member</option>
                {members.map((m) => (
                    <option key={m.user_id} value={m.user_id}>
                        {m.name} ({m.role})
                    </option>
                ))}
            </select>
            <select
                aria-label="Requested capability"
                className={selectClass}
                value={form.data.capability}
                onChange={(e) => form.setData('capability', e.target.value)}
            >
                <option value="read">Read</option>
                {member?.role !== 'viewer' && <option value="execute">Execute</option>}
            </select>
            <Button type="submit" variant="outline" disabled={form.processing}>
                Request grant
            </Button>
            <p className="text-xs text-destructive">{form.errors.user_id || form.errors.capability}</p>
        </form>
    );
}
function MachineContextForm({ base, machine }: { base: string; machine: MachineMetadata }) {
    const form = useForm({
        device_id: machine.device_id,
        alias: machine.alias ?? '',
        machine_role: machine.machine_role ?? '',
        environment: machine.environment ?? '',
        description: machine.description ?? '',
    });
    return (
        <form className="space-y-3 rounded-lg border p-4" onSubmit={(e) => {
            e.preventDefault();
            form.post(base + '/machines', { preserveScroll: true });
        }}>
            <div className="flex items-center gap-2">
                <Monitor className="size-5" />
                <span className="font-medium">{machine.display_name}</span>
            </div>
            <div className="grid gap-3 md:grid-cols-3">
                <label className="space-y-1 text-sm">
                    <span>Machine alias</span>
                    <Input required maxLength={63} pattern="[a-z][a-z0-9-]*" placeholder="app-1"
                        value={form.data.alias} onChange={(e) => form.setData('alias', e.target.value)} />
                </label>
                <label className="space-y-1 text-sm">
                    <span>Machine role</span>
                    <Input required maxLength={63} pattern="[a-z][a-z0-9-]*" placeholder="application"
                        value={form.data.machine_role} onChange={(e) => form.setData('machine_role', e.target.value)} />
                </label>
                <label className="space-y-1 text-sm">
                    <span>Environment</span>
                    <select className={selectClass + ' w-full'} required value={form.data.environment}
                        onChange={(e) => form.setData('environment', e.target.value)}>
                        <option value="">Select environment</option>
                        {['development', 'testing', 'staging', 'production', 'other'].map((env) =>
                            <option key={env} value={env}>{env}</option>)}
                    </select>
                </label>
            </div>
            <Input aria-label="Machine description" maxLength={500}
                placeholder="Purpose of this machine in this project (no secrets)"
                value={form.data.description} onChange={(e) => form.setData('description', e.target.value)} />
            <Button type="submit" variant="outline" disabled={form.processing}>Save machine context</Button>
            <p className="text-xs text-destructive">{form.errors.alias || form.errors.machine_role || form.errors.environment || form.errors.description || form.errors.device_id}</p>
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
}) {
    const { project, workspaces, members, bindings, grants } = detail;
    const base = '/organizations/' + organizationId + '/projects/' + project.id;
    const workspace = useForm({ name: '' });
    const member = useForm({ user_id: '', role: 'developer' });
    return (
        <main className="mx-auto max-w-6xl p-6 space-y-6">
            <Head title={project.name} />
            <Link href={'/organizations/' + organizationId} className="text-sm underline">
                Back to organization
            </Link>
            <div className="flex flex-wrap justify-between items-center gap-2">
                <div>
                    <h1 className="text-2xl font-semibold flex items-center gap-2">
                        <FolderCode className="size-6" />
                        {project.name}
                    </h1>
                    <p className="text-muted-foreground text-sm">
                        Independent project workspace and access configuration
                    </p>
                </div>
                <div className="flex items-center gap-3">
                    <Link className="text-sm underline" href={base + '/jobs'}>
                        Job requests
                    </Link>
                    <Badge variant="secondary">{project.role}</Badge>
                </div>
            </div>
            <div className="grid grid-cols-3 gap-3">
                {[
                    { label: 'Workspaces', value: workspaces.length },
                    { label: 'Members', value: members.length },
                    { label: 'Visible bindings', value: bindings.length },
                ].map((s) => (
                    <Card key={s.label}>
                        <CardHeader>
                            <CardDescription>{s.label}</CardDescription>
                            <CardTitle className="text-2xl">{s.value}</CardTitle>
                        </CardHeader>
                    </Card>
                ))}
            </div>
            <div className="border rounded-lg p-4 flex gap-3 text-sm">
                <ShieldCheck className="size-5 shrink-0" />
                <p>
                    Bindings and grants are requests only. No filesystem access or command execution is enabled until
                    local agent approval and isolation are implemented.
                </p>
            </div>
            <Card>
                <CardHeader>
                    <CardTitle>Project machine context</CardTitle>
                    <CardDescription>
                        Machine aliases and roles are scoped to this project. A role never grants access.
                        Online indicates a recent authenticated session, not execution approval.
                    </CardDescription>
                </CardHeader>
                <CardContent className="space-y-4">
                    {projectContext?.machines.map((machine) => (
                        <div className="space-y-2 rounded-lg border p-3" key={machine.device_id}>
                            <div className="flex flex-wrap items-center gap-2">
                                <Monitor className="size-5" />
                                <span className="font-medium">{machine.alias ?? machine.display_name}</span>
                                <Badge variant="secondary">{machine.machine_role ?? 'Unclassified'}</Badge>
                                <Badge variant="secondary">{machine.environment ?? 'Unconfigured'}</Badge>
                                <Badge variant="outline">{machine.online ? 'Online' : 'Offline'}</Badge>
                            </div>
                            {machine.description && <p className="text-sm">{machine.description}</p>}
                            {machine.workspaces.map((w) => (
                                <div key={w.binding_id} className="text-xs text-muted-foreground break-all">
                                    {w.workspace_name} · {w.requested_root} · {w.requested_capability} (approval required)
                                </div>
                            ))}
                        </div>
                    ))}
                    {!projectContext?.machines.length && <p className="text-sm text-muted-foreground">
                        No explicitly granted machine workspaces yet.
                    </p>}
                    {canManage && machines.map((machine) =>
                        <MachineContextForm key={machine.device_id} base={base} machine={machine} />)}
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle className="flex gap-2 items-center">
                        <Users className="size-5" />
                        Project members
                    </CardTitle>
                    <CardDescription>
                        Organization membership does not automatically grant project access.
                    </CardDescription>
                </CardHeader>
                <CardContent className="space-y-3">
                    {members.map((m) => (
                        <div key={m.user_id} className="flex items-center gap-2 rounded-md border p-3">
                            <span className="flex-1">{m.name}</span>
                            <Badge variant="secondary">{m.role}</Badge>
                            {canManage && m.role !== 'owner' && (
                                <>
                                    <Button
                                        variant="outline"
                                        onClick={() => {
                                            if (window.confirm('Change role and clear existing workspace grants?'))
                                                router.post(base + '/members', {
                                                    user_id: m.user_id,
                                                    role: m.role === 'developer' ? 'viewer' : 'developer',
                                                });
                                        }}
                                    >
                                        Make {m.role === 'developer' ? 'viewer' : 'developer'}
                                    </Button>
                                    <Button
                                        variant="destructive"
                                        onClick={() => {
                                            if (window.confirm('Remove project member and grants?'))
                                                router.post(base + '/members/' + m.user_id + '/remove');
                                        }}
                                    >
                                        Remove
                                    </Button>
                                </>
                            )}
                        </div>
                    ))}
                    {canManage && (
                        <form
                            className="flex flex-wrap gap-2"
                            onSubmit={(e) => {
                                e.preventDefault();
                                member.post(base + '/members', { onSuccess: () => member.reset() });
                            }}
                        >
                            <select
                                aria-label="Organization member"
                                required
                                className={selectClass}
                                value={member.data.user_id}
                                onChange={(e) => member.setData('user_id', e.target.value)}
                            >
                                <option value="">Select member</option>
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
                                value={member.data.role}
                                onChange={(e) => member.setData('role', e.target.value)}
                            >
                                <option value="developer">Developer</option>
                                <option value="viewer">Viewer</option>
                            </select>
                            <Button type="submit" disabled={member.processing}>Add member</Button>
                            <p className="text-xs text-destructive">{member.errors.user_id || member.errors.role}</p>
                        </form>
                    )}
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle>Workspaces</CardTitle>
                    <CardDescription>
                        Bind a workspace to an enrolled device and request actor-specific grants.
                    </CardDescription>
                </CardHeader>
                <CardContent className="space-y-4">
                    {workspaces.length === 0 && <p className="text-sm text-muted-foreground">No workspaces yet.</p>}
                    {workspaces.map((w) => (
                        <div className="rounded-lg border p-4 space-y-3" key={w.id}>
                            <h2 className="font-medium">{w.name}</h2>
                            {bindings
                                .filter((b) => b.workspace_id === w.id)
                                .map((b) => (
                                    <div key={b.id} className="rounded-lg bg-muted/40 p-3 space-y-3">
                                        <div className="flex items-center gap-2">
                                            <Monitor className="size-5" />
                                            <div className="flex-1 min-w-0">
                                                <div className="font-medium">{b.device_name}</div>
                                                <p className="text-xs break-all text-muted-foreground">
                                                    {b.requested_root}
                                                </p>
                                            </div>
                                            <Badge variant="secondary">{b.state}</Badge>
                                            {canManage && b.state === 'pending' && (
                                                <Button
                                                    variant="destructive"
                                                    onClick={() => {
                                                        if (window.confirm('Revoke binding?'))
                                                            router.post(base + '/bindings/' + b.id + '/revoke');
                                                    }}
                                                >
                                                    Revoke
                                                </Button>
                                            )}
                                        </div>
                                        {grants
                                            .filter((g) => g.binding_id === b.id)
                                            .map((g) => (
                                                <div key={g.user_id} className="flex items-center gap-2 text-sm">
                                                    <span className="flex-1">
                                                        {members.find((m) => m.user_id === g.user_id)?.name ??
                                                            g.user_id}{' '}
                                                        — {g.capability} (requested)
                                                    </span>
                                                    {canManage && (
                                                        <Button
                                                            size="sm"
                                                            variant="outline"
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
                                                            Remove grant
                                                        </Button>
                                                    )}
                                                </div>
                                            ))}
                                        {canManage && b.state === 'pending' && (
                                            <GrantForm base={base} binding={b} members={members} />
                                        )}
                                    </div>
                                ))}
                            {canManage && <BindingForm base={base} workspace={w} devices={devices} />}
                        </div>
                    ))}
                    {canManage && (
                        <form
                            className="flex flex-wrap gap-2"
                            onSubmit={(e) => {
                                e.preventDefault();
                                workspace.post(base + '/workspaces', { onSuccess: () => workspace.reset() });
                            }}
                        >
                            <Input
                                aria-label="Workspace name"
                                className="max-w-xs"
                                required
                                maxLength={120}
                                placeholder="Workspace name"
                                value={workspace.data.name}
                                onChange={(e) => workspace.setData('name', e.target.value)}
                            />
                            <Button type="submit" disabled={workspace.processing}>Create workspace</Button>
                            <p className="text-xs text-destructive">{workspace.errors.name}</p>
                        </form>
                    )}
                </CardContent>
            </Card>
        </main>
    );
}
