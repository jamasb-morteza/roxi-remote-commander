import { useState } from 'react';
import { Head, Link, router, useForm } from '@inertiajs/react';
import {
    Activity,
    ArrowRight,
    ChevronDown,
    ChevronRight,
    FolderCode,
    KeyRound,
    Monitor,
    Plus,
    ShieldCheck,
    Terminal,
    UserPlus,
    UserRound,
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

type Device = { id: string; display_name: string; fingerprint: string; revoked: boolean };
type Profile = {
    id: string;
    installation_id: string;
    display_name: string;
    account_name: string;
    own_profile: boolean;
    device_id: string;
    revoked: boolean;
};

type TabKey = 'projects' | 'devices' | 'members';

export default function Organization({
    organization,
    devices,
    canManage,
    canManageMembers,
    members,
    projects,
    profiles,
    verified,
    status,
}: {
    organization: { id: string; name: string; role: string };
    devices: Device[];
    canManage: boolean;
    canManageMembers: boolean;
    members: { user_id: string; name: string; role: string }[];
    projects: { id: string; name: string; role: string }[];
    profiles: Profile[];
    verified: boolean;
    status?: string;
}) {
    const [activeTab, setActiveTab] = useState<TabKey>('projects');
    const [showAdvancedPairing, setShowAdvancedPairing] = useState(false);

    const form = useForm({ code: '', fingerprint: '' });
    const profileForm = useForm({ code: '', fingerprint: '' });
    const invite = useForm({ email: '', role: 'member' });
    const projectForm = useForm({ name: '' });

    const legacyDevices = devices.filter((device) => !profiles.some((profile) => profile.device_id === device.id));
    const installations = [...new Set(profiles.map((profile) => profile.installation_id))];
    const activeProfilesCount = profiles.filter((p) => !p.revoked).length;
    const base = '/organizations/' + organization.id;

    const origin = typeof window !== 'undefined' ? window.location.origin : '<SERVER_ORIGIN>';
    const connectCmd = `roxi-agent connect ~/.local/state/roxi-agent ${origin} "my-device"`;

    return (
        <AppShell
            breadcrumbs={[{ label: 'Organizations', href: '/dashboard' }, { label: organization.name }]}
            title={organization.name}
            subtitle="Manage projects, enrolled machines, and team access for this organization."
            badges={
                <Badge variant="secondary" className="capitalize">
                    {organization.role}
                </Badge>
            }
            actions={
                <>
                    <CopyButton value={organization.id} label="Copy Org UUID" copiedLabel="UUID Copied" />
                    <Link href={base + '/monitoring'}>
                        <Button size="sm" variant="outline" className="gap-1.5">
                            <Activity className="size-4" />
                            Monitoring
                        </Button>
                    </Link>
                </>
            }
            navItems={[
                { label: 'Overview', href: base, active: true, icon: <FolderCode className="size-4" /> },
                {
                    label: 'Resource monitoring',
                    href: base + '/monitoring',
                    icon: <Activity className="size-4" />,
                },
            ]}
        >
            <Head title={organization.name} />

            {status && (
                <div
                    role="status"
                    className="rounded-lg border border-emerald-200 bg-emerald-50/70 px-4 py-3 text-sm text-emerald-900 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200"
                >
                    {status}
                </div>
            )}

            {/* Quick overview stats that also act as tab shortcuts */}
            <div className="grid gap-3 sm:grid-cols-3">
                {[
                    {
                        key: 'projects' as const,
                        label: 'Projects',
                        value: projects.length,
                        hint: 'Workspaces & folder bindings',
                        icon: FolderCode,
                    },
                    {
                        key: 'devices' as const,
                        label: 'Enrolled agents',
                        value: activeProfilesCount,
                        hint: `${installations.length} machine${installations.length === 1 ? '' : 's'} reported`,
                        icon: Monitor,
                    },
                    {
                        key: 'members' as const,
                        label: 'Members',
                        value: members.length,
                        hint: 'Organization accounts',
                        icon: Users,
                    },
                ].map((stat) => {
                    const Icon = stat.icon;
                    const isActive = activeTab === stat.key;
                    return (
                        <button
                            key={stat.key}
                            type="button"
                            onClick={() => setActiveTab(stat.key)}
                            className={cn(
                                'flex items-center gap-3.5 rounded-xl border bg-card p-4 text-left transition-all hover:border-primary/40',
                                isActive && 'border-primary ring-1 ring-primary/20 shadow-xs',
                            )}
                        >
                            <span
                                className={cn(
                                    'flex size-10 shrink-0 items-center justify-center rounded-lg',
                                    isActive
                                        ? 'bg-primary text-primary-foreground'
                                        : 'bg-muted text-muted-foreground',
                                )}
                            >
                                <Icon className="size-5" />
                            </span>
                            <div className="min-w-0">
                                <p className="text-xs font-medium text-muted-foreground">{stat.label}</p>
                                <p className="text-2xl font-semibold leading-tight">{stat.value}</p>
                                <p className="truncate text-xs text-muted-foreground">{stat.hint}</p>
                            </div>
                        </button>
                    );
                })}
            </div>

            {/* Section Tabs */}
            <div className="inline-flex rounded-lg border bg-background p-1 shadow-2xs">
                {(
                    [
                        { key: 'projects', label: 'Projects', count: projects.length },
                        { key: 'devices', label: 'Devices & Agents', count: activeProfilesCount },
                        { key: 'members', label: 'Members', count: members.length },
                    ] as const
                ).map((tab) => (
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
                        <span>{tab.label}</span>
                        <span
                            className={cn(
                                'rounded-full px-1.5 py-0.2 text-[11px]',
                                activeTab === tab.key ? 'bg-primary-foreground/20' : 'bg-muted text-muted-foreground',
                            )}
                        >
                            {tab.count}
                        </span>
                    </button>
                ))}
            </div>

            {/* TAB 1: PROJECTS */}
            {activeTab === 'projects' && (
                <div className="space-y-4">
                    <Card>
                        <CardHeader className="pb-4">
                            <div className="flex flex-wrap items-start justify-between gap-4">
                                <div>
                                    <CardTitle>Projects</CardTitle>
                                    <CardDescription>
                                        Each project connects one or more local folders on your machines to MCP clients.
                                    </CardDescription>
                                </div>
                                {canManageMembers && (
                                    <form
                                        className="flex flex-wrap items-start gap-2"
                                        onSubmit={(e) => {
                                            e.preventDefault();
                                            projectForm.post(base + '/projects', {
                                                onSuccess: () => projectForm.reset(),
                                            });
                                        }}
                                    >
                                        <div className="space-y-1">
                                            <Input
                                                aria-label="Project name"
                                                className="w-56"
                                                required
                                                maxLength={120}
                                                placeholder="New project name…"
                                                value={projectForm.data.name}
                                                onChange={(e) => projectForm.setData('name', e.target.value)}
                                            />
                                            {projectForm.errors.name && (
                                                <p className="text-xs text-destructive">{projectForm.errors.name}</p>
                                            )}
                                        </div>
                                        <Button type="submit" disabled={projectForm.processing} className="gap-1.5">
                                            <Plus className="size-4" />
                                            Create project
                                        </Button>
                                    </form>
                                )}
                            </div>
                        </CardHeader>
                        <CardContent>
                            {projects.length > 0 ? (
                                <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
                                    {projects.map((project) => (
                                        <Link
                                            key={project.id}
                                            href={base + '/projects/' + project.id}
                                            className="group flex flex-col justify-between gap-4 rounded-xl border bg-background p-4 transition-all hover:border-primary/50 hover:shadow-sm"
                                        >
                                            <div className="flex items-start justify-between gap-2">
                                                <span className="flex size-9 items-center justify-center rounded-lg bg-primary/10 text-primary">
                                                    <FolderCode className="size-4" />
                                                </span>
                                                <Badge variant="secondary" className="capitalize">
                                                    {project.role}
                                                </Badge>
                                            </div>
                                            <div>
                                                <div className="flex items-center justify-between gap-2 font-semibold">
                                                    <span className="truncate">{project.name}</span>
                                                    <ArrowRight className="size-4 shrink-0 text-muted-foreground transition-transform group-hover:translate-x-0.5 group-hover:text-foreground" />
                                                </div>
                                                <p className="mt-1 text-xs text-muted-foreground">
                                                    Configure workspaces, machines &amp; permissions
                                                </p>
                                            </div>
                                        </Link>
                                    ))}
                                </div>
                            ) : (
                                <div className="rounded-lg border border-dashed py-10 text-center">
                                    <FolderCode className="mx-auto mb-2.5 size-8 text-muted-foreground/60" />
                                    <p className="font-medium">No projects yet</p>
                                    <p className="mt-1 text-sm text-muted-foreground">
                                        Create your first project above, then bind a workspace folder from an enrolled
                                        machine.
                                    </p>
                                </div>
                            )}
                        </CardContent>
                    </Card>
                </div>
            )}

            {/* TAB 2: DEVICES & AGENTS */}
            {activeTab === 'devices' && (
                <div className="space-y-4">
                    <Card className="bg-muted/30">
                        <CardHeader className="pb-3">
                            <CardTitle className="flex items-center gap-2 text-base">
                                <Terminal className="size-4 text-primary" />
                                Connect a new machine
                            </CardTitle>
                            <CardDescription>
                                Run this command on the target Linux machine, then open the authorization URL it prints
                                to enroll it in one click.
                            </CardDescription>
                        </CardHeader>
                        <CardContent>
                            <div className="flex flex-wrap items-center gap-2 rounded-lg border bg-background px-3 py-2">
                                <code className="flex-1 overflow-x-auto font-mono text-xs text-foreground">
                                    {connectCmd}
                                </code>
                                <CopyButton value={connectCmd} label="Copy command" />
                            </div>
                        </CardContent>
                    </Card>

                    <Card>
                        <CardHeader>
                            <div>
                                <CardTitle>Enrolled agents</CardTitle>
                                <CardDescription>
                                    Machines paired with this organization. View live connectivity in{' '}
                                    <Link href={base + '/monitoring'} className="underline underline-offset-4">
                                        Resource monitoring
                                    </Link>
                                    .
                                </CardDescription>
                            </div>
                        </CardHeader>
                        <CardContent className="space-y-4">
                            {installations.length === 0 && (
                                <div className="rounded-lg border border-dashed py-8 text-center">
                                    <Monitor className="mx-auto mb-2 size-8 text-muted-foreground/60" />
                                    <p className="text-sm font-medium">No agents enrolled yet</p>
                                    <p className="mt-1 text-xs text-muted-foreground">
                                        Use the connect command above on your laptop or server to pair it.
                                    </p>
                                </div>
                            )}

                            {installations.map((installation) => (
                                <section key={installation} className="rounded-xl border bg-background p-4 space-y-3">
                                    <div className="flex flex-wrap items-center justify-between gap-2 border-b pb-3">
                                        <div className="flex items-center gap-2.5 min-w-0">
                                            <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-muted text-foreground">
                                                <Monitor className="size-4" />
                                            </span>
                                            <div className="min-w-0">
                                                <div className="text-xs font-medium text-muted-foreground">
                                                    Agent Installation
                                                </div>
                                                <div className="truncate font-mono text-xs">{installation}</div>
                                            </div>
                                        </div>
                                        <CopyButton value={installation} label="Copy ID" size="sm" variant="ghost" />
                                    </div>

                                    <div className="grid gap-3 sm:grid-cols-2">
                                        {profiles
                                            .filter((profile) => profile.installation_id === installation)
                                            .map((profile) => (
                                                <div
                                                    key={profile.id}
                                                    className="flex items-start justify-between gap-3 rounded-lg border bg-muted/20 p-3.5"
                                                >
                                                    <div className="flex items-start gap-2.5 min-w-0">
                                                        <UserRound className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                                                        <div className="min-w-0 space-y-1">
                                                            <div className="font-medium break-words leading-snug">
                                                                {profile.display_name}
                                                            </div>
                                                            <div className="text-xs text-muted-foreground">
                                                                {profile.account_name}
                                                                {profile.own_profile ? ' (you)' : ''}
                                                            </div>
                                                            <div className="pt-1 flex items-center gap-2">
                                                                <Badge
                                                                    variant={
                                                                        profile.revoked ? 'destructive' : 'secondary'
                                                                    }
                                                                    className={cn(
                                                                        !profile.revoked &&
                                                                            'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
                                                                    )}
                                                                >
                                                                    {profile.revoked ? 'Revoked' : 'Enrolled'}
                                                                </Badge>
                                                            </div>
                                                        </div>
                                                    </div>

                                                    {verified && (profile.own_profile || canManage) && !profile.revoked && (
                                                        <Button
                                                            size="sm"
                                                            variant="ghost"
                                                            className="shrink-0 text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                            onClick={() => {
                                                                if (
                                                                    window.confirm(
                                                                        'Revoke only this account profile? Other profiles on the installation will remain enrolled.',
                                                                    )
                                                                )
                                                                    router.post(
                                                                        base + '/profiles/' + profile.id + '/revoke',
                                                                    );
                                                            }}
                                                        >
                                                            Revoke
                                                        </Button>
                                                    )}
                                                </div>
                                            ))}
                                    </div>
                                </section>
                            ))}
                        </CardContent>
                    </Card>

                    {/* Collapsible Advanced / Manual Pairing & Legacy Devices */}
                    <div className="rounded-xl border bg-card">
                        <button
                            type="button"
                            onClick={() => setShowAdvancedPairing((prev) => !prev)}
                            className="flex w-full items-center justify-between gap-2 px-6 py-4 text-left text-sm font-medium hover:bg-muted/40 transition-colors rounded-xl"
                        >
                            <span className="flex items-center gap-2">
                                <KeyRound className="size-4 text-muted-foreground" />
                                Advanced: Manual pairing codes &amp; legacy devices
                                {legacyDevices.length > 0 && (
                                    <Badge variant="secondary">{legacyDevices.length} legacy</Badge>
                                )}
                            </span>
                            {showAdvancedPairing ? (
                                <ChevronDown className="size-4 text-muted-foreground" />
                            ) : (
                                <ChevronRight className="size-4 text-muted-foreground" />
                            )}
                        </button>

                        {showAdvancedPairing && (
                            <div className="space-y-6 border-t px-6 py-5">
                                {verified ? (
                                    <form
                                        className="space-y-3"
                                        onSubmit={(e) => {
                                            e.preventDefault();
                                            profileForm.post(base + '/profiles/approve', {
                                                onSuccess: () => profileForm.reset(),
                                            });
                                        }}
                                    >
                                        <div className="flex items-center gap-2 font-medium text-sm">
                                            <ShieldCheck className="size-4 text-primary" />
                                            Approve account profile manually
                                        </div>
                                        <p className="text-xs text-muted-foreground">
                                            Only needed if you cannot open the browser link printed by your agent.
                                        </p>
                                        <div className="grid gap-3 sm:grid-cols-2">
                                            <div className="space-y-1.5">
                                                <Label htmlFor="profile-code">Pairing code (24 chars)</Label>
                                                <Input
                                                    id="profile-code"
                                                    required
                                                    minLength={24}
                                                    maxLength={24}
                                                    autoComplete="off"
                                                    className="font-mono text-xs"
                                                    value={profileForm.data.code}
                                                    onChange={(e) => profileForm.setData('code', e.target.value)}
                                                />
                                                {profileForm.errors.code && (
                                                    <p className="text-xs text-destructive">
                                                        {profileForm.errors.code}
                                                    </p>
                                                )}
                                            </div>
                                            <div className="space-y-1.5">
                                                <Label htmlFor="profile-fingerprint">
                                                    Public key fingerprint (64 chars)
                                                </Label>
                                                <Input
                                                    id="profile-fingerprint"
                                                    required
                                                    minLength={64}
                                                    maxLength={64}
                                                    autoComplete="off"
                                                    className="font-mono text-xs"
                                                    value={profileForm.data.fingerprint}
                                                    onChange={(e) =>
                                                        profileForm.setData('fingerprint', e.target.value)
                                                    }
                                                />
                                                {profileForm.errors.fingerprint && (
                                                    <p className="text-xs text-destructive">
                                                        {profileForm.errors.fingerprint}
                                                    </p>
                                                )}
                                            </div>
                                        </div>
                                        <Button type="submit" size="sm" disabled={profileForm.processing}>
                                            Approve my profile
                                        </Button>
                                    </form>
                                ) : (
                                    <Link href="/verify-email" className="text-sm underline">
                                        Verify your email to enroll a profile
                                    </Link>
                                )}

                                {legacyDevices.length > 0 && (
                                    <div className="space-y-3 border-t pt-5">
                                        <h3 className="text-sm font-medium">Legacy devices</h3>
                                        {legacyDevices.map((device) => (
                                            <div
                                                key={device.id}
                                                className="flex flex-wrap items-center gap-3 rounded-lg border p-3"
                                            >
                                                <Monitor className="size-4 text-muted-foreground" />
                                                <div className="min-w-0 flex-1">
                                                    <div className="text-sm font-medium">{device.display_name}</div>
                                                    <p className="break-all font-mono text-xs text-muted-foreground">
                                                        {device.fingerprint}
                                                    </p>
                                                </div>
                                                <Badge variant={device.revoked ? 'destructive' : 'secondary'}>
                                                    {device.revoked ? 'Revoked' : 'Enrolled'}
                                                </Badge>
                                                {canManage && !device.revoked && (
                                                    <Button
                                                        size="sm"
                                                        variant="destructive"
                                                        onClick={() => {
                                                            if (window.confirm('Revoke this device identity?'))
                                                                router.post(base + '/devices/' + device.id + '/revoke');
                                                        }}
                                                    >
                                                        Revoke
                                                    </Button>
                                                )}
                                            </div>
                                        ))}
                                    </div>
                                )}

                                {canManage && (
                                    <form
                                        className="space-y-3 border-t pt-5"
                                        onSubmit={(e) => {
                                            e.preventDefault();
                                            form.post(base + '/pairing/approve', {
                                                onSuccess: () => form.reset(),
                                            });
                                        }}
                                    >
                                        <h3 className="text-sm font-medium">Approve legacy device pairing</h3>
                                        <div className="grid gap-3 sm:grid-cols-2">
                                            <div className="space-y-1.5">
                                                <Label htmlFor="code">Pairing code</Label>
                                                <Input
                                                    id="code"
                                                    required
                                                    maxLength={24}
                                                    minLength={24}
                                                    autoComplete="off"
                                                    className="font-mono text-xs"
                                                    value={form.data.code}
                                                    onChange={(e) => form.setData('code', e.target.value)}
                                                />
                                                {form.errors.code && (
                                                    <p className="text-xs text-destructive">{form.errors.code}</p>
                                                )}
                                            </div>
                                            <div className="space-y-1.5">
                                                <Label htmlFor="fingerprint">Public key fingerprint</Label>
                                                <Input
                                                    id="fingerprint"
                                                    required
                                                    maxLength={64}
                                                    minLength={64}
                                                    autoComplete="off"
                                                    className="font-mono text-xs"
                                                    value={form.data.fingerprint}
                                                    onChange={(e) => form.setData('fingerprint', e.target.value)}
                                                />
                                                {form.errors.fingerprint && (
                                                    <p className="text-xs text-destructive">
                                                        {form.errors.fingerprint}
                                                    </p>
                                                )}
                                            </div>
                                        </div>
                                        <Button type="submit" size="sm" variant="outline" disabled={form.processing}>
                                            Approve legacy pairing
                                        </Button>
                                    </form>
                                )}
                            </div>
                        )}
                    </div>
                </div>
            )}

            {/* TAB 3: MEMBERS */}
            {activeTab === 'members' && (
                <Card>
                    <CardHeader>
                        <CardTitle>Organization members</CardTitle>
                        <CardDescription>
                            Manage roles for people in {organization.name}. Project access is granted separately per
                            project.
                        </CardDescription>
                    </CardHeader>
                    <CardContent className="space-y-4">
                        <div className="divide-y rounded-lg border">
                            {members.map((member) => (
                                <div
                                    key={member.user_id}
                                    className="flex flex-wrap items-center justify-between gap-3 p-3.5"
                                >
                                    <div className="flex items-center gap-2.5">
                                        <span className="flex size-8 items-center justify-center rounded-full bg-muted text-xs font-semibold uppercase">
                                            {member.name.slice(0, 2)}
                                        </span>
                                        <span className="font-medium text-sm">{member.name}</span>
                                        <Badge variant="secondary" className="capitalize">
                                            {member.role}
                                        </Badge>
                                    </div>
                                    {canManageMembers && member.role !== 'owner' && (
                                        <div className="flex items-center gap-2">
                                            <Button
                                                size="sm"
                                                variant="outline"
                                                onClick={() =>
                                                    router.post(base + '/members/' + member.user_id + '/role', {
                                                        role: member.role === 'admin' ? 'member' : 'admin',
                                                    })
                                                }
                                            >
                                                {member.role === 'admin' ? 'Make member' : 'Make admin'}
                                            </Button>
                                            <Button
                                                size="sm"
                                                variant="ghost"
                                                className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                onClick={() => {
                                                    if (window.confirm('Remove this member?'))
                                                        router.post(base + '/members/' + member.user_id + '/remove');
                                                }}
                                            >
                                                Remove
                                            </Button>
                                        </div>
                                    )}
                                </div>
                            ))}
                        </div>

                        {canManageMembers && (
                            <form
                                className="space-y-2.5 rounded-lg border bg-muted/30 p-4"
                                onSubmit={(e) => {
                                    e.preventDefault();
                                    invite.post(base + '/invitations', { onSuccess: () => invite.reset() });
                                }}
                            >
                                <Label htmlFor="invite-email" className="flex items-center gap-1.5 text-sm font-medium">
                                    <UserPlus className="size-4 text-muted-foreground" />
                                    Invite a verified account
                                </Label>
                                <div className="flex flex-wrap gap-2">
                                    <Input
                                        id="invite-email"
                                        className="max-w-xs bg-background"
                                        type="email"
                                        required
                                        placeholder="teammate@example.com"
                                        value={invite.data.email}
                                        onChange={(e) => invite.setData('email', e.target.value)}
                                    />
                                    <select
                                        aria-label="Role"
                                        className="h-9 rounded-md border bg-background px-3 text-sm"
                                        value={invite.data.role}
                                        onChange={(e) => invite.setData('role', e.target.value)}
                                    >
                                        <option value="member">Member</option>
                                        <option value="admin">Admin</option>
                                    </select>
                                    <Button type="submit" disabled={invite.processing}>
                                        Send invite
                                    </Button>
                                </div>
                                {(invite.errors.email || invite.errors.role) && (
                                    <p className="text-xs text-destructive">
                                        {invite.errors.email || invite.errors.role}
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
