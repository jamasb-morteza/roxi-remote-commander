import { useState } from 'react';
import { Head, Link, router, useForm } from '@inertiajs/react';
import { toast } from '@ui-sdk/react/toast';
import {
    Activity,
    ArrowLeftRight,
    ArrowRight,
    ChevronDown,
    Copy,
    FolderCode,
    KeyRound,
    Laptop,
    Monitor,
    MoreHorizontal,
    Pencil,
    Plus,
    ShieldCheck,
    Terminal,
    Trash2,
    UserPlus,
    UserRound,
    Users,
} from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { CopyButton } from '@/components/CopyButton';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button, buttonVariants } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
    Sheet,
    SheetContent,
    SheetDescription,
    SheetFooter,
    SheetHeader,
    SheetTitle,
} from '@/components/ui/sheet';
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
type ProjectSummary = { id: string; name: string; role: string };
type MemberSummary = { user_id: string; name: string; role: string };
type TransferOrganization = { id: string; name: string; role: string };
type McpBinding = {
    id: string;
    organization_id: string;
    organization_name: string;
    can_submit: boolean;
    can_mutate: boolean;
    can_request_process: boolean;
};

type TabKey = 'projects' | 'computers' | 'team';

type ConfirmState = {
    title: string;
    description: string;
    confirmLabel: string;
    onConfirm: () => void;
} | null;

export default function Organization({
    organization,
    devices,
    canManage,
    canManageMembers,
    members,
    projects,
    transferOrganizations = [],
    profiles,
    verified,
    mcpOAuthEnabled = false,
    mcpBinding = null,
    mcpResourceUrl = null,
    status,
}: {
    organization: { id: string; name: string; role: string };
    devices: Device[];
    canManage: boolean;
    canManageMembers: boolean;
    members: MemberSummary[];
    projects: ProjectSummary[];
    transferOrganizations?: TransferOrganization[];
    profiles: Profile[];
    verified: boolean;
    mcpOAuthEnabled?: boolean;
    mcpBinding?: McpBinding | null;
    mcpResourceUrl?: string | null;
    status?: string;
}) {
    const [activeTab, setActiveTab] = useState<TabKey>('projects');
    const [mcpProcessing, setMcpProcessing] = useState(false);
    const [createProjectOpen, setCreateProjectOpen] = useState(false);
    const [connectSheetOpen, setConnectSheetOpen] = useState(false);
    const [inviteOpen, setInviteOpen] = useState(false);
    const [renamingProject, setRenamingProject] = useState<ProjectSummary | null>(null);
    const [transferringProject, setTransferringProject] = useState<ProjectSummary | null>(null);
    const [deletingProject, setDeletingProject] = useState<ProjectSummary | null>(null);
    const [confirmAction, setConfirmAction] = useState<ConfirmState>(null);
    const [deviceLabel, setDeviceLabel] = useState('my-computer');
    const [advancedOpen, setAdvancedOpen] = useState(false);

    const legacyForm = useForm({ code: '', fingerprint: '' });
    const profileForm = useForm({ code: '', fingerprint: '' });
    const inviteForm = useForm({ email: '', role: 'member' });
    const projectForm = useForm({ name: '' });
    const renameForm = useForm({ name: '' });
    const transferForm = useForm({
        target_organization_id: transferOrganizations.length === 1 ? transferOrganizations[0].id : '',
    });

    const legacyDevices = devices.filter((device) => !profiles.some((profile) => profile.device_id === device.id));
    const installations = [...new Set(profiles.map((profile) => profile.installation_id))];
    const activeProfilesCount = profiles.filter((p) => !p.revoked).length;
    const base = '/organizations/' + organization.id;

    const origin = typeof window !== 'undefined' ? window.location.origin : '<SERVER_ORIGIN>';
    const installCmd = `curl -fsSL ${origin}/commander/install | bash`;
    const cleanLabel = (deviceLabel.trim() || 'my-computer').replace(/"/g, '');
    const connectCmd = `roxi-agent connect ~/.local/state/roxi-agent ${origin} "${cleanLabel}"`;

    const copyText = async (value: string, label: string) => {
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
        toast.success(`${label} copied`);
    };

    const openRenameDialog = (project: ProjectSummary) => {
        setRenamingProject(project);
        renameForm.setData('name', project.name);
        renameForm.clearErrors();
    };

    const openTransferDialog = (project: ProjectSummary) => {
        setTransferringProject(project);
        transferForm.setData(
            'target_organization_id',
            transferOrganizations.length === 1 ? transferOrganizations[0].id : '',
        );
        transferForm.clearErrors();
    };

    return (
        <AppShell
            breadcrumbs={[{ label: 'Organizations', href: '/dashboard' }, { label: organization.name }]}
            title={organization.name}
            subtitle="Organize your projects, connected computers, and people with access."
            badges={
                <>
                    <Badge variant="secondary" className="capitalize">
                        {organization.role}
                    </Badge>
                    {mcpOAuthEnabled && (
                        <Badge
                            variant={mcpBinding ? 'default' : 'outline'}
                            className={cn(
                                mcpBinding
                                    ? 'bg-emerald-600 text-white hover:bg-emerald-600'
                                    : 'border-amber-300 bg-amber-50 text-amber-900 dark:border-amber-800 dark:bg-amber-950 dark:text-amber-300',
                            )}
                        >
                            {mcpBinding ? 'MCP enabled' : 'MCP disabled'}
                        </Badge>
                    )}
                </>
            }
            actions={
                <>
                    <Button size="sm" variant="outline" onClick={() => setConnectSheetOpen(true)}>
                        <Laptop className="size-4" />
                        Connect computer
                    </Button>
                    {canManageMembers && (
                        <Button size="sm" onClick={() => setCreateProjectOpen(true)}>
                            <Plus className="size-4" />
                            New project
                        </Button>
                    )}
                    <DropdownMenu>
                        <DropdownMenuTrigger
                            aria-label="Organization options"
                            className={cn(buttonVariants({ variant: 'ghost', size: 'icon' }), 'size-8')}
                        >
                            <MoreHorizontal className="size-4" />
                        </DropdownMenuTrigger>
                        <DropdownMenuContent align="end">
                            <DropdownMenuItem onSelect={() => void copyText(organization.id, 'Organization ID')}>
                                <Copy className="size-4" />
                                Copy organization ID
                            </DropdownMenuItem>
                        </DropdownMenuContent>
                    </DropdownMenu>
                </>
            }
            navItems={[
                { label: 'Overview', href: base, active: true, icon: <FolderCode className="size-4" /> },
                { label: 'Monitoring', href: base + '/monitoring', icon: <Activity className="size-4" /> },
            ]}
        >
            <Head title={organization.name} />

            {status && (
                <Alert className="border-emerald-200 bg-emerald-50/70 text-emerald-950 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200">
                    <ShieldCheck className="size-4 text-emerald-600" />
                    <AlertTitle>Updated</AlertTitle>
                    <AlertDescription className="text-emerald-900/80 dark:text-emerald-200/80">
                        {status}
                    </AlertDescription>
                </Alert>
            )}

            {mcpOAuthEnabled && (
                <Card
                    className={cn(
                        mcpBinding
                            ? 'border-emerald-200/80 bg-emerald-50/30 dark:border-emerald-900/60 dark:bg-emerald-950/20'
                            : 'border-amber-200/80 bg-amber-50/30 dark:border-amber-900/60 dark:bg-amber-950/20',
                    )}
                >
                    <CardContent className="flex flex-col gap-3 py-4 sm:flex-row sm:items-center sm:justify-between">
                        <div className="flex items-start gap-3 min-w-0">
                            <span
                                className={cn(
                                    'mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-lg',
                                    mcpBinding
                                        ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                                        : 'bg-amber-500/15 text-amber-700 dark:text-amber-300',
                                )}
                            >
                                <KeyRound className="size-4" />
                            </span>
                            <div className="min-w-0 space-y-1">
                                <div className="flex flex-wrap items-center gap-2">
                                    <span className="text-sm font-semibold">AI &amp; MCP Client Access</span>
                                    <Badge
                                        variant={mcpBinding ? 'secondary' : 'outline'}
                                        className={cn(
                                            mcpBinding
                                                ? 'bg-emerald-100 text-emerald-900 dark:bg-emerald-900/60 dark:text-emerald-200'
                                                : 'border-amber-300 text-amber-900 dark:border-amber-800 dark:text-amber-300',
                                        )}
                                    >
                                        {mcpBinding ? 'Enabled for your account' : 'Not enabled'}
                                    </Badge>
                                </div>
                                <p className="text-xs text-muted-foreground">
                                    {mcpBinding
                                        ? 'Connected MCP clients (Gemini, ChatGPT, Claude, Cursor) can discover and work with your granted projects in this organization immediately.'
                                        : 'Enable MCP access so your connected AI chats (Gemini, ChatGPT, Claude, Cursor) can see and work with projects in this organization — no OAuth reconnect needed.'}
                                </p>
                                {mcpResourceUrl && (
                                    <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                                        <code className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground break-all">
                                            {mcpResourceUrl}
                                        </code>
                                        <CopyButton value={mcpResourceUrl} label="MCP URL" />
                                    </div>
                                )}
                            </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-2">
                            {mcpBinding ? (
                                <Button
                                    size="sm"
                                    variant="outline"
                                    disabled={mcpProcessing}
                                    onClick={() => {
                                        setMcpProcessing(true);
                                        router.post(
                                            base + '/mcp/disable',
                                            {},
                                            {
                                                preserveScroll: true,
                                                onSuccess: () =>
                                                    toast.success('MCP access disabled for this organization'),
                                                onFinish: () => setMcpProcessing(false),
                                            },
                                        );
                                    }}
                                >
                                    {mcpProcessing ? 'Updating…' : 'Disable MCP'}
                                </Button>
                            ) : (
                                <Button
                                    size="sm"
                                    disabled={mcpProcessing || !verified}
                                    onClick={() => {
                                        setMcpProcessing(true);
                                        router.post(
                                            base + '/mcp/enable',
                                            {},
                                            {
                                                preserveScroll: true,
                                                onSuccess: () =>
                                                    toast.success('MCP access enabled for this organization'),
                                                onFinish: () => setMcpProcessing(false),
                                            },
                                        );
                                    }}
                                >
                                    <ShieldCheck className="size-3.5" />
                                    {mcpProcessing ? 'Enabling…' : 'Enable MCP access'}
                                </Button>
                            )}
                        </div>
                    </CardContent>
                </Card>
            )}

            {/* Single clean tab switcher */}
            <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="inline-flex rounded-lg border bg-background p-1 shadow-2xs">
                    {(
                        [
                            { key: 'projects', label: 'Projects', count: projects.length, icon: FolderCode },
                            { key: 'computers', label: 'Computers', count: activeProfilesCount, icon: Monitor },
                            { key: 'team', label: 'Team', count: members.length, icon: Users },
                        ] as const
                    ).map((tab) => {
                        const Icon = tab.icon;
                        const active = activeTab === tab.key;
                        return (
                            <button
                                key={tab.key}
                                type="button"
                                onClick={() => setActiveTab(tab.key)}
                                className={cn(
                                    'inline-flex items-center gap-2 rounded-md px-3.5 py-1.5 text-sm font-medium transition-colors',
                                    active
                                        ? 'bg-primary text-primary-foreground shadow-2xs'
                                        : 'text-muted-foreground hover:text-foreground',
                                )}
                            >
                                <Icon className="size-4" />
                                <span>{tab.label}</span>
                                <span
                                    className={cn(
                                        'rounded-full px-1.5 py-0.2 text-[11px]',
                                        active ? 'bg-primary-foreground/20' : 'bg-muted text-muted-foreground',
                                    )}
                                >
                                    {tab.count}
                                </span>
                            </button>
                        );
                    })}
                </div>

                {activeProfilesCount === 0 && activeTab === 'projects' && (
                    <button
                        type="button"
                        onClick={() => setConnectSheetOpen(true)}
                        className="text-xs font-medium text-primary hover:underline underline-offset-4"
                    >
                        No computers connected yet — connect one now →
                    </button>
                )}
            </div>

            {/* TAB 1: PROJECTS */}
            {activeTab === 'projects' && (
                <div className="space-y-4">
                    {projects.length > 0 ? (
                        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
                            {projects.map((project) => (
                                <div
                                    key={project.id}
                                    className="group relative flex flex-col justify-between rounded-xl border bg-card transition-all hover:border-primary/40 hover:shadow-sm"
                                >
                                    <div className="flex items-start justify-between gap-2 px-5 pt-5">
                                        <span className="flex size-10 items-center justify-center rounded-lg bg-primary/10 text-primary">
                                            <FolderCode className="size-5" />
                                        </span>
                                        <div className="flex items-center gap-1.5">
                                            <Badge variant="secondary" className="capitalize">
                                                {project.role}
                                            </Badge>
                                            <DropdownMenu>
                                                <DropdownMenuTrigger
                                                    aria-label={`Options for ${project.name}`}
                                                    className={cn(
                                                        buttonVariants({ variant: 'ghost', size: 'icon' }),
                                                        'size-7 text-muted-foreground hover:text-foreground',
                                                    )}
                                                >
                                                    <MoreHorizontal className="size-4" />
                                                </DropdownMenuTrigger>
                                                <DropdownMenuContent align="end">
                                                    {project.role === 'owner' && (
                                                        <DropdownMenuItem onSelect={() => openRenameDialog(project)}>
                                                            <Pencil className="size-4" />
                                                            Rename project
                                                        </DropdownMenuItem>
                                                    )}
                                                    {project.role === 'owner' && transferOrganizations.length > 0 && (
                                                        <DropdownMenuItem onSelect={() => openTransferDialog(project)}>
                                                            <ArrowLeftRight className="size-4" />
                                                            Transfer to organization
                                                        </DropdownMenuItem>
                                                    )}
                                                    <DropdownMenuItem
                                                        onSelect={() => void copyText(project.id, 'Project ID')}
                                                    >
                                                        <Copy className="size-4" />
                                                        Copy project ID
                                                    </DropdownMenuItem>
                                                    {project.role === 'owner' && (
                                                        <>
                                                            <DropdownMenuSeparator />
                                                            <DropdownMenuItem
                                                                variant="destructive"
                                                                onSelect={() => setDeletingProject(project)}
                                                            >
                                                                <Trash2 className="size-4" />
                                                                Delete project
                                                            </DropdownMenuItem>
                                                        </>
                                                    )}
                                                </DropdownMenuContent>
                                            </DropdownMenu>
                                        </div>
                                    </div>

                                    <Link href={base + '/projects/' + project.id} className="block px-5 pt-4 pb-5">
                                        <div className="flex items-center justify-between gap-2 font-semibold text-base">
                                            <span className="truncate">{project.name}</span>
                                            <ArrowRight className="size-4 shrink-0 text-muted-foreground transition-transform group-hover:translate-x-0.5 group-hover:text-foreground" />
                                        </div>
                                        <p className="mt-1 text-xs text-muted-foreground">
                                            Manage folders, computers &amp; permissions
                                        </p>
                                    </Link>
                                </div>
                            ))}
                        </div>
                    ) : (
                        <Card className="border-dashed">
                            <CardContent className="flex flex-col items-center justify-center py-14 text-center">
                                <span className="mb-3 flex size-12 items-center justify-center rounded-full bg-muted">
                                    <FolderCode className="size-6 text-muted-foreground" />
                                </span>
                                <h2 className="text-base font-semibold">Create your first project</h2>
                                <p className="mt-1 max-w-sm text-sm text-muted-foreground">
                                    A project groups one or more folders on your computers so your AI assistant can
                                    safely work inside them.
                                </p>
                                <div className="mt-5 flex flex-wrap justify-center gap-2">
                                    {canManageMembers && (
                                        <Button onClick={() => setCreateProjectOpen(true)}>
                                            <Plus className="size-4" />
                                            New project
                                        </Button>
                                    )}
                                    <Button variant="outline" onClick={() => setConnectSheetOpen(true)}>
                                        <Laptop className="size-4" />
                                        Connect a computer
                                    </Button>
                                </div>
                            </CardContent>
                        </Card>
                    )}
                </div>
            )}

            {/* TAB 2: COMPUTERS */}
            {activeTab === 'computers' && (
                <div className="space-y-4">
                    <Card>
                        <CardHeader className="pb-4">
                            <div className="flex flex-wrap items-start justify-between gap-4">
                                <div>
                                    <CardTitle>Connected computers</CardTitle>
                                    <CardDescription>
                                        Computers running Roxi Agent for this organization. View live CPU &amp; memory
                                        in{' '}
                                        <Link href={base + '/monitoring'} className="underline underline-offset-4">
                                            Monitoring
                                        </Link>
                                        .
                                    </CardDescription>
                                </div>
                                <Button size="sm" onClick={() => setConnectSheetOpen(true)}>
                                    <Plus className="size-4" />
                                    Connect computer
                                </Button>
                            </div>
                        </CardHeader>
                        <CardContent className="space-y-3">
                            {installations.length === 0 ? (
                                <div className="rounded-lg border border-dashed py-12 text-center">
                                    <Monitor className="mx-auto mb-2.5 size-8 text-muted-foreground/60" />
                                    <p className="font-medium text-sm">No computers connected yet</p>
                                    <p className="mt-1 text-xs text-muted-foreground max-w-sm mx-auto">
                                        Install Roxi Agent on your laptop or Linux server and approve it in your
                                        browser to get started.
                                    </p>
                                    <Button size="sm" className="mt-4" onClick={() => setConnectSheetOpen(true)}>
                                        <Laptop className="size-4" />
                                        Connect your first computer
                                    </Button>
                                </div>
                            ) : (
                                <div className="grid gap-3 sm:grid-cols-2">
                                    {profiles.map((profile) => (
                                        <div
                                            key={profile.id}
                                            className="flex items-start justify-between gap-3 rounded-xl border bg-background p-4"
                                        >
                                            <div className="flex items-start gap-3 min-w-0">
                                                <span className="mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground">
                                                    <Monitor className="size-4" />
                                                </span>
                                                <div className="min-w-0 space-y-1">
                                                    <div className="flex flex-wrap items-center gap-2">
                                                        <span className="font-semibold text-sm truncate">
                                                            {profile.display_name}
                                                        </span>
                                                        <Badge
                                                            variant={profile.revoked ? 'destructive' : 'secondary'}
                                                            className={cn(
                                                                !profile.revoked &&
                                                                    'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
                                                            )}
                                                        >
                                                            {profile.revoked ? 'Revoked' : 'Connected'}
                                                        </Badge>
                                                    </div>
                                                    <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                                                        <UserRound className="size-3.5" />
                                                        <span>
                                                            {profile.account_name}
                                                            {profile.own_profile ? ' (you)' : ''}
                                                        </span>
                                                    </div>
                                                </div>
                                            </div>

                                            <DropdownMenu>
                                                <DropdownMenuTrigger
                                                    aria-label={`Options for ${profile.display_name}`}
                                                    className={cn(
                                                        buttonVariants({ variant: 'ghost', size: 'icon' }),
                                                        'size-8 shrink-0',
                                                    )}
                                                >
                                                    <MoreHorizontal className="size-4" />
                                                </DropdownMenuTrigger>
                                                <DropdownMenuContent align="end">
                                                    <DropdownMenuItem
                                                        onSelect={() =>
                                                            void copyText(profile.installation_id, 'Installation ID')
                                                        }
                                                    >
                                                        <Copy className="size-4" />
                                                        Copy installation ID
                                                    </DropdownMenuItem>
                                                    {verified &&
                                                        (profile.own_profile || canManage) &&
                                                        !profile.revoked && (
                                                            <>
                                                                <DropdownMenuSeparator />
                                                                <DropdownMenuItem
                                                                    variant="destructive"
                                                                    onSelect={() =>
                                                                        setConfirmAction({
                                                                            title: `Disconnect ${profile.display_name}?`,
                                                                            description:
                                                                                'This revokes only this account profile. You can reconnect the computer later if needed.',
                                                                            confirmLabel: 'Disconnect computer',
                                                                            onConfirm: () =>
                                                                                router.post(
                                                                                    base +
                                                                                        '/profiles/' +
                                                                                        profile.id +
                                                                                        '/revoke',
                                                                                    {},
                                                                                    {
                                                                                        onSuccess: () =>
                                                                                            toast.success(
                                                                                                'Computer access revoked',
                                                                                            ),
                                                                                    },
                                                                                ),
                                                                        })
                                                                    }
                                                                >
                                                                    <Trash2 className="size-4" />
                                                                    Revoke access
                                                                </DropdownMenuItem>
                                                            </>
                                                        )}
                                                </DropdownMenuContent>
                                            </DropdownMenu>
                                        </div>
                                    ))}
                                </div>
                            )}
                        </CardContent>
                    </Card>

                    {/* Advanced pairing tucked neatly in a Collapsible */}
                    <Collapsible open={advancedOpen} onOpenChange={setAdvancedOpen}>
                        <div className="rounded-xl border bg-card">
                            <CollapsibleTrigger className="flex w-full items-center justify-between gap-2 px-5 py-3.5 text-left text-sm font-medium text-muted-foreground hover:text-foreground transition-colors">
                                <span className="flex items-center gap-2">
                                    <KeyRound className="size-4" />
                                    Advanced: Manual pairing codes &amp; legacy devices
                                    {legacyDevices.length > 0 && (
                                        <Badge variant="secondary">{legacyDevices.length}</Badge>
                                    )}
                                </span>
                                <ChevronDown
                                    className={cn(
                                        'size-4 transition-transform duration-200',
                                        advancedOpen && 'rotate-180',
                                    )}
                                />
                            </CollapsibleTrigger>

                            <CollapsibleContent>
                                <div className="space-y-6 border-t px-5 py-5">
                                    {verified ? (
                                        <form
                                            className="space-y-3"
                                            onSubmit={(e) => {
                                                e.preventDefault();
                                                profileForm.post(base + '/profiles/approve', {
                                                    onSuccess: () => {
                                                        profileForm.reset();
                                                        toast.success('Profile approved');
                                                    },
                                                });
                                            }}
                                        >
                                            <div className="flex items-center gap-2 font-medium text-sm">
                                                <ShieldCheck className="size-4 text-primary" />
                                                Approve agent profile manually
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
                                                Approve profile
                                            </Button>
                                        </form>
                                    ) : (
                                        <Link href="/verify-email" className="text-sm underline underline-offset-4">
                                            Verify your email to connect a computer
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
                                                        <div className="text-sm font-medium">
                                                            {device.display_name}
                                                        </div>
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
                                                            onClick={() =>
                                                                setConfirmAction({
                                                                    title: `Revoke ${device.display_name}?`,
                                                                    description:
                                                                        'This permanently disconnects this legacy device identity.',
                                                                    confirmLabel: 'Revoke device',
                                                                    onConfirm: () =>
                                                                        router.post(
                                                                            base + '/devices/' + device.id + '/revoke',
                                                                        ),
                                                                })
                                                            }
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
                                                legacyForm.post(base + '/pairing/approve', {
                                                    onSuccess: () => {
                                                        legacyForm.reset();
                                                        toast.success('Legacy device approved');
                                                    },
                                                });
                                            }}
                                        >
                                            <h3 className="text-sm font-medium">Approve legacy device pairing</h3>
                                            <div className="grid gap-3 sm:grid-cols-2">
                                                <div className="space-y-1.5">
                                                    <Label htmlFor="legacy-code">Pairing code</Label>
                                                    <Input
                                                        id="legacy-code"
                                                        required
                                                        maxLength={24}
                                                        minLength={24}
                                                        autoComplete="off"
                                                        className="font-mono text-xs"
                                                        value={legacyForm.data.code}
                                                        onChange={(e) => legacyForm.setData('code', e.target.value)}
                                                    />
                                                    {legacyForm.errors.code && (
                                                        <p className="text-xs text-destructive">
                                                            {legacyForm.errors.code}
                                                        </p>
                                                    )}
                                                </div>
                                                <div className="space-y-1.5">
                                                    <Label htmlFor="legacy-fingerprint">Public key fingerprint</Label>
                                                    <Input
                                                        id="legacy-fingerprint"
                                                        required
                                                        maxLength={64}
                                                        minLength={64}
                                                        autoComplete="off"
                                                        className="font-mono text-xs"
                                                        value={legacyForm.data.fingerprint}
                                                        onChange={(e) =>
                                                            legacyForm.setData('fingerprint', e.target.value)
                                                        }
                                                    />
                                                    {legacyForm.errors.fingerprint && (
                                                        <p className="text-xs text-destructive">
                                                            {legacyForm.errors.fingerprint}
                                                        </p>
                                                    )}
                                                </div>
                                            </div>
                                            <Button
                                                type="submit"
                                                size="sm"
                                                variant="outline"
                                                disabled={legacyForm.processing}
                                            >
                                                Approve legacy pairing
                                            </Button>
                                        </form>
                                    )}
                                </div>
                            </CollapsibleContent>
                        </div>
                    </Collapsible>
                </div>
            )}

            {/* TAB 3: TEAM */}
            {activeTab === 'team' && (
                <Card>
                    <CardHeader className="pb-4">
                        <div className="flex flex-wrap items-start justify-between gap-4">
                            <div>
                                <CardTitle>Team members</CardTitle>
                                <CardDescription>
                                    People in {organization.name}. You can choose which projects each person can
                                    access.
                                </CardDescription>
                            </div>
                            {canManageMembers && (
                                <Button size="sm" onClick={() => setInviteOpen(true)}>
                                    <UserPlus className="size-4" />
                                    Invite member
                                </Button>
                            )}
                        </div>
                    </CardHeader>
                    <CardContent>
                        <div className="divide-y rounded-lg border">
                            {members.map((member) => (
                                <div
                                    key={member.user_id}
                                    className="flex flex-wrap items-center justify-between gap-3 p-3.5"
                                >
                                    <div className="flex items-center gap-3">
                                        <span className="flex size-9 items-center justify-center rounded-full bg-primary/10 text-xs font-semibold uppercase text-primary">
                                            {member.name.slice(0, 2)}
                                        </span>
                                        <div>
                                            <div className="font-medium text-sm">{member.name}</div>
                                            <div className="text-xs text-muted-foreground capitalize">
                                                {member.role}
                                            </div>
                                        </div>
                                    </div>
                                    {canManageMembers && member.role !== 'owner' && (
                                        <DropdownMenu>
                                            <DropdownMenuTrigger
                                                aria-label={`Manage ${member.name}`}
                                                className={cn(
                                                    buttonVariants({ variant: 'ghost', size: 'icon' }),
                                                    'size-8',
                                                )}
                                            >
                                                <MoreHorizontal className="size-4" />
                                            </DropdownMenuTrigger>
                                            <DropdownMenuContent align="end">
                                                <DropdownMenuItem
                                                    onSelect={() =>
                                                        router.post(
                                                            base + '/members/' + member.user_id + '/role',
                                                            {
                                                                role: member.role === 'admin' ? 'member' : 'admin',
                                                            },
                                                            {
                                                                onSuccess: () => toast.success('Role updated'),
                                                            },
                                                        )
                                                    }
                                                >
                                                    {member.role === 'admin' ? 'Change to Member' : 'Promote to Admin'}
                                                </DropdownMenuItem>
                                                <DropdownMenuSeparator />
                                                <DropdownMenuItem
                                                    variant="destructive"
                                                    onSelect={() =>
                                                        setConfirmAction({
                                                            title: `Remove ${member.name}?`,
                                                            description:
                                                                'They will lose access to this organization and all its projects.',
                                                            confirmLabel: 'Remove member',
                                                            onConfirm: () =>
                                                                router.post(
                                                                    base + '/members/' + member.user_id + '/remove',
                                                                    {},
                                                                    {
                                                                        onSuccess: () =>
                                                                            toast.success('Member removed'),
                                                                    },
                                                                ),
                                                        })
                                                    }
                                                >
                                                    <Trash2 className="size-4" />
                                                    Remove from organization
                                                </DropdownMenuItem>
                                            </DropdownMenuContent>
                                        </DropdownMenu>
                                    )}
                                </div>
                            ))}
                        </div>
                    </CardContent>
                </Card>
            )}

            {/* DIALOG: Create Project */}
            <Dialog open={createProjectOpen} onOpenChange={setCreateProjectOpen}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle>Create a new project</DialogTitle>
                        <DialogDescription>
                            Give your project a friendly name. You can rename it anytime.
                        </DialogDescription>
                    </DialogHeader>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            projectForm.post(base + '/projects', {
                                onSuccess: () => {
                                    projectForm.reset();
                                    setCreateProjectOpen(false);
                                    toast.success('Project created');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="new-project-name">Project name</Label>
                            <Input
                                id="new-project-name"
                                required
                                maxLength={120}
                                autoFocus
                                placeholder="e.g. Website Backend, Personal Notes"
                                value={projectForm.data.name}
                                onChange={(e) => projectForm.setData('name', e.target.value)}
                            />
                            {projectForm.errors.name && (
                                <p className="text-xs text-destructive">{projectForm.errors.name}</p>
                            )}
                        </div>
                        <DialogFooter>
                            <Button type="button" variant="outline" onClick={() => setCreateProjectOpen(false)}>
                                Cancel
                            </Button>
                            <Button type="submit" disabled={projectForm.processing}>
                                {projectForm.processing ? 'Creating…' : 'Create project'}
                            </Button>
                        </DialogFooter>
                    </form>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Rename Project */}
            <Dialog open={renamingProject !== null} onOpenChange={(open) => !open && setRenamingProject(null)}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle>Rename project</DialogTitle>
                        <DialogDescription>
                            Renaming a project does not break any connected computers, folders, or MCP links.
                        </DialogDescription>
                    </DialogHeader>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            if (!renamingProject) return;
                            renameForm.post(base + '/projects/' + renamingProject.id + '/rename', {
                                preserveScroll: true,
                                onSuccess: () => {
                                    setRenamingProject(null);
                                    toast.success('Project renamed');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="rename-project-input">New project name</Label>
                            <Input
                                id="rename-project-input"
                                required
                                maxLength={120}
                                autoFocus
                                value={renameForm.data.name}
                                onChange={(e) => renameForm.setData('name', e.target.value)}
                            />
                            {renameForm.errors.name && (
                                <p className="text-xs text-destructive">{renameForm.errors.name}</p>
                            )}
                        </div>
                        <DialogFooter>
                            <Button type="button" variant="outline" onClick={() => setRenamingProject(null)}>
                                Cancel
                            </Button>
                            <Button type="submit" disabled={renameForm.processing}>
                                {renameForm.processing ? 'Saving…' : 'Save name'}
                            </Button>
                        </DialogFooter>
                    </form>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Invite Member */}
            <Dialog open={inviteOpen} onOpenChange={setInviteOpen}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle>Invite a teammate</DialogTitle>
                        <DialogDescription>
                            Enter the email address of a verified Roxi Commander account to invite them to{' '}
                            {organization.name}.
                        </DialogDescription>
                    </DialogHeader>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            inviteForm.post(base + '/invitations', {
                                onSuccess: () => {
                                    inviteForm.reset();
                                    setInviteOpen(false);
                                    toast.success('Invitation sent');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="invite-email">Email address</Label>
                            <Input
                                id="invite-email"
                                type="email"
                                required
                                placeholder="teammate@example.com"
                                value={inviteForm.data.email}
                                onChange={(e) => inviteForm.setData('email', e.target.value)}
                            />
                            {inviteForm.errors.email && (
                                <p className="text-xs text-destructive">{inviteForm.errors.email}</p>
                            )}
                        </div>
                        <div className="space-y-1.5">
                            <Label htmlFor="invite-role">Role</Label>
                            <select
                                id="invite-role"
                                className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
                                value={inviteForm.data.role}
                                onChange={(e) => inviteForm.setData('role', e.target.value)}
                            >
                                <option value="member">Member — can access assigned projects</option>
                                <option value="admin">Admin — can manage computers and projects</option>
                            </select>
                        </div>
                        <DialogFooter>
                            <Button type="button" variant="outline" onClick={() => setInviteOpen(false)}>
                                Cancel
                            </Button>
                            <Button type="submit" disabled={inviteForm.processing}>
                                {inviteForm.processing ? 'Sending…' : 'Send invite'}
                            </Button>
                        </DialogFooter>
                    </form>
                </DialogContent>
            </Dialog>

            {/* SHEET: Guided Connect a Computer */}
            <Sheet open={connectSheetOpen} onOpenChange={setConnectSheetOpen} side="right">
                <SheetContent className="w-full sm:max-w-lg overflow-y-auto p-6">
                    <SheetHeader className="p-0">
                        <SheetTitle className="flex items-center gap-2 text-lg">
                            <Laptop className="size-5 text-primary" />
                            Connect a new computer
                        </SheetTitle>
                        <SheetDescription>
                            Follow these 3 quick steps on the Linux computer you want to control.
                        </SheetDescription>
                    </SheetHeader>

                    <div className="mt-6 space-y-5">
                        <div className="space-y-2.5">
                            <div className="flex items-center gap-2 text-sm font-semibold">
                                <span className="flex size-5 items-center justify-center rounded-full bg-primary text-[11px] text-primary-foreground">
                                    1
                                </span>
                                Install &amp; start setup on a new Linux computer (1 command)
                            </div>
                            <div className="rounded-xl border border-primary/25 bg-primary/[0.04] p-3.5 space-y-2.5">
                                <code className="block break-all font-mono text-xs sm:text-sm font-semibold leading-relaxed text-foreground">
                                    {installCmd}
                                </code>
                                <CopyButton
                                    value={installCmd}
                                    label="Copy install command"
                                    toastMessage="Install command copied"
                                />
                            </div>
                            <p className="text-xs text-muted-foreground leading-relaxed pl-7">
                                Downloads the verified <code className="rounded bg-muted px-1 font-mono">roxicommander</code>{' '}
                                CLI, checks SHA-256, installs it to <code className="rounded bg-muted px-1 font-mono">~/.local/bin</code>,
                                and launches the interactive setup wizard automatically. Just press <strong>Enter</strong>{' '}
                                to accept defaults.
                            </p>
                            <p className="text-xs text-muted-foreground leading-relaxed pl-7">
                                Already installed? Just run{' '}
                                <code className="rounded bg-muted px-1.5 py-0.5 font-mono text-foreground">
                                    roxicommander setup
                                </code>
                                .
                            </p>
                        </div>

                        <div className="space-y-1.5">
                            <div className="flex items-center gap-2 text-sm font-semibold">
                                <span className="flex size-5 items-center justify-center rounded-full bg-primary text-[11px] text-primary-foreground">
                                    2
                                </span>
                                Click Approve in your browser
                            </div>
                            <p className="text-xs text-muted-foreground leading-relaxed pl-7">
                                Confirm the short security code and click <strong>Approve &amp; connect</strong>. The
                                background worker starts automatically — no extra commands needed.
                            </p>
                        </div>

                        <div className="space-y-1.5">
                            <div className="flex items-center gap-2 text-sm font-semibold">
                                <span className="flex size-5 items-center justify-center rounded-full bg-primary text-[11px] text-primary-foreground">
                                    3
                                </span>
                                Allow folders with one command
                            </div>
                            <p className="text-xs text-muted-foreground leading-relaxed pl-7">
                                Add a folder inside any project here, then run{' '}
                                <code className="rounded bg-muted px-1.5 py-0.5 font-mono text-foreground">
                                    roxicommander allow
                                </code>{' '}
                                on your computer and press Enter.
                            </p>
                        </div>

                        <Collapsible>
                            <CollapsibleTrigger className="inline-flex items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground transition-colors">
                                <Terminal className="size-3.5" />
                                <span>Manual command (non-interactive / older agent)</span>
                                <ChevronDown className="size-3.5" />
                            </CollapsibleTrigger>
                            <CollapsibleContent>
                                <div className="mt-3 space-y-2.5 rounded-lg border bg-muted/20 p-3">
                                    <div className="space-y-1">
                                        <Label className="text-xs text-muted-foreground">Computer label</Label>
                                        <Input
                                            className="h-8 bg-background text-xs"
                                            value={deviceLabel}
                                            onChange={(e) => setDeviceLabel(e.target.value)}
                                            placeholder="my-computer"
                                        />
                                    </div>
                                    <code className="block break-all font-mono text-[11px] leading-relaxed text-muted-foreground">
                                        {connectCmd}
                                    </code>
                                    <CopyButton
                                        value={connectCmd}
                                        label="Copy manual command"
                                        toastMessage="Manual command copied"
                                    />
                                </div>
                            </CollapsibleContent>
                        </Collapsible>
                    </div>

                    <SheetFooter className="mt-6 p-0">
                        <Button variant="outline" onClick={() => setConnectSheetOpen(false)}>
                            Done
                        </Button>
                    </SheetFooter>
                </SheetContent>
            </Sheet>

            {/* DIALOG: Transfer Project */}
            <Dialog open={transferringProject !== null} onOpenChange={(open) => !open && setTransferringProject(null)}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle className="flex items-center gap-2">
                            <ArrowLeftRight className="size-4 text-primary" />
                            Transfer {transferringProject?.name}
                        </DialogTitle>
                        <DialogDescription>
                            Move this project, its folders, bindings, grants, and machine settings to another
                            organization where you are an owner or admin.
                        </DialogDescription>
                    </DialogHeader>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            if (!transferringProject) return;
                            const targetOrg = transferForm.data.target_organization_id;
                            const pid = transferringProject.id;
                            transferForm.post(base + '/projects/' + pid + '/transfer', {
                                onSuccess: () => {
                                    setTransferringProject(null);
                                    toast.success('Project transferred');
                                    router.visit(`/organizations/${targetOrg}/projects/${pid}`);
                                },
                                onError: () => {
                                    toast.error('Could not transfer project. Make sure no active jobs are running.');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="org-transfer-target">Destination organization</Label>
                            <select
                                id="org-transfer-target"
                                required
                                className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
                                value={transferForm.data.target_organization_id}
                                onChange={(e) => transferForm.setData('target_organization_id', e.target.value)}
                            >
                                <option value="">Select destination organization…</option>
                                {transferOrganizations.map((org) => (
                                    <option key={org.id} value={org.id}>
                                        {org.name} ({org.role})
                                    </option>
                                ))}
                            </select>
                            {transferForm.errors.target_organization_id && (
                                <p className="text-xs text-destructive">
                                    {transferForm.errors.target_organization_id}
                                </p>
                            )}
                            <p className="text-xs text-muted-foreground">
                                Folders stay intact with the same project ID. Computers not enrolled in the destination
                                organization will be detached so you can link them there. Active in-progress jobs must
                                finish or be cancelled first.
                            </p>
                        </div>
                        <DialogFooter>
                            <Button type="button" variant="outline" onClick={() => setTransferringProject(null)}>
                                Cancel
                            </Button>
                            <Button
                                type="submit"
                                disabled={transferForm.processing || !transferForm.data.target_organization_id}
                            >
                                {transferForm.processing ? 'Transferring…' : 'Transfer project'}
                            </Button>
                        </DialogFooter>
                    </form>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Delete Project */}
            <Dialog open={deletingProject !== null} onOpenChange={(open) => !open && setDeletingProject(null)}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle className="text-destructive">Delete {deletingProject?.name}?</DialogTitle>
                        <DialogDescription>
                            This permanently removes the project and its configured folders and grants from this
                            organization. Local files on your computers are never deleted.
                        </DialogDescription>
                    </DialogHeader>
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={() => setDeletingProject(null)}>
                            Cancel
                        </Button>
                        <Button
                            type="button"
                            variant="destructive"
                            onClick={() => {
                                if (!deletingProject) return;
                                const pid = deletingProject.id;
                                router.post(
                                    base + '/projects/' + pid + '/delete',
                                    {},
                                    {
                                        preserveScroll: true,
                                        onSuccess: () => {
                                            setDeletingProject(null);
                                            toast.success('Project deleted');
                                        },
                                        onError: () => {
                                            toast.error('Could not delete project (check if jobs exist).');
                                        },
                                    },
                                );
                            }}
                        >
                            Delete project
                        </Button>
                    </DialogFooter>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Confirmation */}
            <Dialog open={confirmAction !== null} onOpenChange={(open) => !open && setConfirmAction(null)}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle>{confirmAction?.title}</DialogTitle>
                        <DialogDescription>{confirmAction?.description}</DialogDescription>
                    </DialogHeader>
                    <DialogFooter>
                        <Button variant="outline" onClick={() => setConfirmAction(null)}>
                            Cancel
                        </Button>
                        <Button
                            variant="destructive"
                            onClick={() => {
                                confirmAction?.onConfirm();
                                setConfirmAction(null);
                            }}
                        >
                            {confirmAction?.confirmLabel ?? 'Confirm'}
                        </Button>
                    </DialogFooter>
                </DialogContent>
            </Dialog>
        </AppShell>
    );
}
