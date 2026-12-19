import { useState } from 'react';
import { Head, Link, router, useForm } from '@inertiajs/react';
import { toast } from '@ui-sdk/react/toast';
import {
    AlertTriangle,
    CheckCircle2,
    ChevronDown,
    ClipboardList,
    ArrowLeftRight,
    Copy,
    Eye,
    FileEdit,
    FolderCode,
    FolderGit2,
    FolderPlus,
    Laptop,
    Monitor,
    MoreHorizontal,
    Pencil,
    Plus,
    Settings2,
    Shield,
    ShieldCheck,
    Terminal,
    Trash2,
    UserPlus,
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

type Member = { user_id: string; name: string; role: string };
type Workspace = { id: string; name: string };
type Device = { id: string; display_name: string; revoked: boolean };
type Binding = { id: string; workspace_id: string; device_name: string; requested_root: string; state: string };
type Grant = { binding_id: string; user_id: string; capability: string; capabilities?: string[] };
type TransferOrganization = { id: string; name: string; role: string };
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
            requested_capabilities?: string[];
        }[];
    })[];
    local_approval_required: boolean;
    remote_execution_enabled: boolean;
};

type ProjectTab = 'folders' | 'computers' | 'team';

type ConfirmState = {
    title: string;
    description: string;
    confirmLabel: string;
    onConfirm: () => void;
} | null;

type CapabilityKey = 'read' | 'write' | 'execute';

const capabilityInfo: Record<CapabilityKey, { label: string; short: string; description: string }> = {
    read: {
        label: 'Read',
        short: 'Read',
        description: 'View, inspect, and search files safely inside this folder.',
    },
    write: {
        label: 'Edit',
        short: 'Edit',
        description: 'Create, edit, and organize files atomically inside this folder.',
    },
    execute: {
        label: 'Execute',
        short: 'Execute',
        description: 'Run terminal commands, verifiers, and git actions inside this folder.',
    },
};

function normalizeCapabilitySelection(
    selected: CapabilityKey[],
    options: { allowWrite: boolean; allowExecute: boolean },
): CapabilityKey[] {
    let hasRead = selected.includes('read');
    let hasWrite = options.allowWrite && selected.includes('write');
    let hasExecute = options.allowExecute && selected.includes('execute');

    if (!hasRead && !hasWrite && !hasExecute) {
        hasRead = true;
    }
    if (hasWrite || hasExecute) {
        hasRead = true;
    }

    const out: CapabilityKey[] = [];
    if (hasRead) out.push('read');
    if (hasWrite) out.push('write');
    if (hasExecute) out.push('execute');
    return out;
}

function grantCapabilitiesList(g: Grant): CapabilityKey[] {
    const source = g.capabilities && g.capabilities.length > 0 ? g.capabilities : [g.capability];
    const out: CapabilityKey[] = [];
    for (const item of source) {
        if ((item === 'read' || item === 'write' || item === 'execute') && !out.includes(item)) {
            out.push(item);
        }
    }
    return out.length > 0 ? out : ['read'];
}

function CapabilityChoiceCards({
    selected,
    onChange,
    operationsEnabled,
    isViewer = false,
}: {
    selected: CapabilityKey[];
    onChange: (next: CapabilityKey[]) => void;
    operationsEnabled: boolean;
    isViewer?: boolean;
}) {
    const allowWrite = !isViewer && operationsEnabled;
    const allowExecute = !isViewer;

    const toggleCapability = (key: CapabilityKey) => {
        if (key === 'write' && !allowWrite) return;
        if (key === 'execute' && !allowExecute) return;

        const current = normalizeCapabilitySelection(selected, { allowWrite, allowExecute });
        const exists = current.includes(key);
        let next: CapabilityKey[];

        if (exists) {
            next = current.filter((item) => item !== key);
            if (next.length === 0) {
                next = ['read'];
            }
        } else {
            next = [...current, key];
        }

        onChange(normalizeCapabilitySelection(next, { allowWrite, allowExecute }));
    };

    const normalized = normalizeCapabilitySelection(selected, { allowWrite, allowExecute });

    const cards: { key: CapabilityKey; icon: typeof Eye; disabled: boolean; hint?: string }[] = [
        { key: 'read', icon: Eye, disabled: false },
        {
            key: 'write',
            icon: FileEdit,
            disabled: !allowWrite,
            hint: isViewer
                ? 'Viewers can only read files.'
                : !operationsEnabled
                  ? 'Enable personal operations to allow editing.'
                  : undefined,
        },
        {
            key: 'execute',
            icon: Terminal,
            disabled: !allowExecute,
            hint: isViewer ? 'Viewers cannot run commands.' : undefined,
        },
    ];

    return (
        <div className="grid gap-2.5 sm:grid-cols-3" role="group" aria-label="Permissions">
            {cards.map(({ key, icon: Icon, disabled, hint }) => {
                const isSelected = normalized.includes(key);
                const info = capabilityInfo[key];
                return (
                    <button
                        key={key}
                        type="button"
                        role="checkbox"
                        aria-checked={isSelected}
                        disabled={disabled}
                        onClick={() => toggleCapability(key)}
                        className={cn(
                            'relative flex flex-col justify-between rounded-xl border p-3.5 text-left transition-all',
                            disabled && 'cursor-not-allowed opacity-50 bg-muted/30',
                            !disabled &&
                                (isSelected
                                    ? 'border-primary bg-primary/[0.06] ring-1 ring-primary/30 shadow-2xs'
                                    : 'bg-background hover:border-primary/40 hover:bg-muted/20'),
                        )}
                    >
                        <div className="flex items-center justify-between gap-2">
                            <span
                                className={cn(
                                    'flex size-8 items-center justify-center rounded-lg border',
                                    isSelected
                                        ? 'border-primary/30 bg-primary text-primary-foreground'
                                        : 'bg-muted text-muted-foreground',
                                )}
                            >
                                <Icon className="size-4" />
                            </span>
                            <span
                                className={cn(
                                    'flex size-5 items-center justify-center rounded-md border text-[11px] font-bold transition-colors',
                                    isSelected
                                        ? 'border-primary bg-primary text-primary-foreground'
                                        : 'border-input bg-background text-transparent',
                                )}
                            >
                                ✓
                            </span>
                        </div>
                        <div className="mt-3 space-y-1">
                            <div className="text-sm font-semibold">{info.label}</div>
                            <p className="text-xs leading-relaxed text-muted-foreground">
                                {hint ?? info.description}
                            </p>
                        </div>
                    </button>
                );
            })}
        </div>
    );
}

function sanitizeAlias(name: string): string {
    const cleaned = name
        .toLowerCase()
        .replace(/[^a-z0-9-]+/g, '-')
        .replace(/^-+|-+$/g, '')
        .slice(0, 56);
    if (!cleaned || !/^[a-z]/.test(cleaned)) {
        return ('m-' + cleaned).replace(/-+$/, '') || 'dev-machine';
    }
    return cleaned;
}

function folderNameFromPath(path: string): string {
    const parts = path.trim().replace(/\/+$/, '').split('/').filter(Boolean);
    return parts[parts.length - 1] ?? '';
}

function ComputerCard({
    base,
    machine,
    online,
}: {
    base: string;
    machine: MachineMetadata;
    online?: boolean;
}) {
    const suggestedAlias = machine.alias || sanitizeAlias(machine.display_name);
    const [advancedOpen, setAdvancedOpen] = useState(false);

    const form = useForm({
        device_id: machine.device_id,
        alias: machine.alias ?? suggestedAlias,
        machine_role: machine.machine_role ?? 'development',
        environment: machine.environment ?? 'development',
        description: machine.description ?? '',
    });

    const isSaved = Boolean(machine.alias && machine.machine_role && machine.environment);
    const mode =
        form.data.environment === 'development' || form.data.environment === 'testing' ? 'dev' : 'readonly';

    const selectMode = (next: 'dev' | 'readonly') => {
        form.setData({
            ...form.data,
            alias: form.data.alias || suggestedAlias,
            machine_role: next === 'dev' ? form.data.machine_role || 'development' : 'server',
            environment: next === 'dev' ? 'development' : 'production',
        });
    };

    return (
        <form
            className="rounded-xl border bg-card p-5 space-y-4"
            onSubmit={(e) => {
                e.preventDefault();
                form.post(base + '/machines', {
                    preserveScroll: true,
                    onSuccess: () => toast.success(`Saved settings for ${machine.display_name}`),
                });
            }}
        >
            <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex items-center gap-3 min-w-0">
                    <span className="flex size-10 shrink-0 items-center justify-center rounded-lg bg-muted">
                        <Monitor className="size-5" />
                    </span>
                    <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-2">
                            <span className="font-semibold text-base truncate">{machine.display_name}</span>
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
                        </div>
                        <p className="text-xs text-muted-foreground">
                            {isSaved
                                ? `Saved as ${machine.alias} (${machine.environment})`
                                : 'Choose how your AI assistant is allowed to use this computer.'}
                        </p>
                    </div>
                </div>

                {!isSaved && (
                    <Badge
                        variant="outline"
                        className="border-amber-300 bg-amber-50 text-amber-900 dark:border-amber-800 dark:bg-amber-950 dark:text-amber-300"
                    >
                        Needs save
                    </Badge>
                )}
            </div>

            {/* Simple 2-card mode chooser */}
            <div className="grid gap-3 sm:grid-cols-2">
                <button
                    type="button"
                    onClick={() => selectMode('dev')}
                    className={cn(
                        'flex items-start gap-3 rounded-lg border p-3.5 text-left transition-all',
                        mode === 'dev'
                            ? 'border-primary bg-primary/[0.04] ring-1 ring-primary/20'
                            : 'bg-background hover:border-primary/40',
                    )}
                >
                    <Terminal
                        className={cn('mt-0.5 size-4 shrink-0', mode === 'dev' ? 'text-primary' : 'text-muted-foreground')}
                    />
                    <div className="space-y-0.5">
                        <div className="text-sm font-medium">Personal / Development</div>
                        <p className="text-xs text-muted-foreground">
                            Recommended. Allows reading files, editing code, and running commands.
                        </p>
                    </div>
                </button>

                <button
                    type="button"
                    onClick={() => selectMode('readonly')}
                    className={cn(
                        'flex items-start gap-3 rounded-lg border p-3.5 text-left transition-all',
                        mode === 'readonly'
                            ? 'border-primary bg-primary/[0.04] ring-1 ring-primary/20'
                            : 'bg-background hover:border-primary/40',
                    )}
                >
                    <Shield
                        className={cn(
                            'mt-0.5 size-4 shrink-0',
                            mode === 'readonly' ? 'text-primary' : 'text-muted-foreground',
                        )}
                    />
                    <div className="space-y-0.5">
                        <div className="text-sm font-medium">Read-only / Protected server</div>
                        <p className="text-xs text-muted-foreground">
                            Safe mode. Blocks file edits and shell commands on this computer.
                        </p>
                    </div>
                </button>
            </div>

            {/* Advanced settings hidden by default */}
            <Collapsible open={advancedOpen} onOpenChange={setAdvancedOpen}>
                <CollapsibleTrigger className="inline-flex items-center gap-1.5 text-xs font-medium text-muted-foreground hover:text-foreground transition-colors">
                    <Settings2 className="size-3.5" />
                    Advanced machine details (alias, role &amp; notes)
                    <ChevronDown className={cn('size-3.5 transition-transform', advancedOpen && 'rotate-180')} />
                </CollapsibleTrigger>
                <CollapsibleContent>
                    <div className="mt-3 grid gap-3 rounded-lg border bg-muted/20 p-3.5 sm:grid-cols-3">
                        <div className="space-y-1.5">
                            <Label htmlFor={`alias-${machine.device_id}`} className="text-xs">
                                Short alias
                            </Label>
                            <Input
                                id={`alias-${machine.device_id}`}
                                required
                                maxLength={63}
                                pattern="[a-z][a-z0-9-]*"
                                className="bg-background"
                                value={form.data.alias}
                                onChange={(e) => form.setData('alias', e.target.value)}
                            />
                        </div>
                        <div className="space-y-1.5">
                            <Label htmlFor={`role-${machine.device_id}`} className="text-xs">
                                Role tag
                            </Label>
                            <Input
                                id={`role-${machine.device_id}`}
                                required
                                maxLength={63}
                                pattern="[a-z][a-z0-9-]*"
                                className="bg-background"
                                value={form.data.machine_role}
                                onChange={(e) => form.setData('machine_role', e.target.value)}
                            />
                        </div>
                        <div className="space-y-1.5">
                            <Label htmlFor={`env-${machine.device_id}`} className="text-xs">
                                Environment
                            </Label>
                            <select
                                id={`env-${machine.device_id}`}
                                className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
                                value={form.data.environment}
                                onChange={(e) => form.setData('environment', e.target.value)}
                            >
                                <option value="development">development</option>
                                <option value="testing">testing</option>
                                <option value="staging">staging (read-only)</option>
                                <option value="production">production (read-only)</option>
                                <option value="other">other (read-only)</option>
                            </select>
                        </div>
                        <div className="space-y-1.5 sm:col-span-3">
                            <Label htmlFor={`desc-${machine.device_id}`} className="text-xs">
                                Note (optional)
                            </Label>
                            <Input
                                id={`desc-${machine.device_id}`}
                                maxLength={500}
                                className="bg-background"
                                placeholder="e.g. Main office laptop"
                                value={form.data.description}
                                onChange={(e) => form.setData('description', e.target.value)}
                            />
                        </div>
                    </div>
                </CollapsibleContent>
            </Collapsible>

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

            <div className="flex justify-end border-t pt-3">
                <Button type="submit" size="sm" disabled={form.processing}>
                    {form.processing ? 'Saving…' : 'Save computer settings'}
                </Button>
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
    transferOrganizations = [],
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
    transferOrganizations?: TransferOrganization[];
    projectContext: ProjectContext | null;
    operationsEnabled?: boolean;
}) {
    const { project, workspaces, members, bindings, grants } = detail;
    const base = '/organizations/' + organizationId + '/projects/' + project.id;
    const activeDevices = devices.filter((d) => !d.revoked);

    const [activeTab, setActiveTab] = useState<ProjectTab>('folders');
    const [renameOpen, setRenameOpen] = useState(false);
    const [transferOpen, setTransferOpen] = useState(false);
    const [deleteOpen, setDeleteOpen] = useState(false);
    const [deletingProject, setDeletingProject] = useState(false);
    const [addFolderOpen, setAddFolderOpen] = useState(false);
    const [addMemberOpen, setAddMemberOpen] = useState(false);
    const [bindWorkspace, setBindWorkspace] = useState<Workspace | null>(null);
    const [accessBinding, setAccessBinding] = useState<{ binding: Binding; workspace: Workspace } | null>(null);
    const [setupBinding, setSetupBinding] = useState<{ binding: Binding; workspace: Workspace } | null>(null);
    const [profileIdHelper, setProfileIdHelper] = useState('');
    const [confirmAction, setConfirmAction] = useState<ConfirmState>(null);

    const renameForm = useForm({ name: project.name });
    const transferForm = useForm({
        target_organization_id: transferOrganizations.length === 1 ? transferOrganizations[0].id : '',
    });
    const defaultFolderCaps: CapabilityKey[] = operationsEnabled
        ? ['read', 'write', 'execute']
        : ['read', 'execute'];
    const folderForm = useForm<{
        name: string;
        device_id: string;
        requested_root: string;
        capability: CapabilityKey;
        capabilities: CapabilityKey[];
    }>({
        name: '',
        device_id: activeDevices.length === 1 ? activeDevices[0].id : '',
        requested_root: '',
        capability: 'execute',
        capabilities: defaultFolderCaps,
    });
    const [folderNameTouched, setFolderNameTouched] = useState(false);

    const bindForm = useForm({
        device_id: activeDevices.length === 1 ? activeDevices[0].id : '',
        requested_root: '',
    });

    const grantForm = useForm<{
        user_id: string;
        capability: CapabilityKey;
        capabilities: CapabilityKey[];
    }>({
        user_id: members.length === 1 ? members[0].user_id : '',
        capability: 'execute',
        capabilities: defaultFolderCaps,
    });

    const memberForm = useForm({ user_id: '', role: 'developer' });

    const activeBindings = bindings.filter((b) => b.state === 'pending');
    const onlineByDeviceName = new Map((projectContext?.machines ?? []).map((m) => [m.display_name, m.online]));
    const onlineByDeviceId = new Map((projectContext?.machines ?? []).map((m) => [m.device_id, m.online]));
    const unconfiguredMachinesCount = machines.filter((m) => !(m.alias && m.machine_role && m.environment)).length;
    const setupReady = activeBindings.length > 0 && grants.length > 0 && unconfiguredMachinesCount === 0;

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

    const openAddFolder = () => {
        setFolderNameTouched(false);
        folderForm.setData({
            name: '',
            device_id: activeDevices.length === 1 ? activeDevices[0].id : '',
            requested_root: '',
            capability: 'execute',
            capabilities: defaultFolderCaps,
        });
        folderForm.clearErrors();
        setAddFolderOpen(true);
    };

    const openRename = () => {
        renameForm.setData('name', project.name);
        renameForm.clearErrors();
        setRenameOpen(true);
    };

    const openTransfer = () => {
        transferForm.setData(
            'target_organization_id',
            transferOrganizations.length === 1 ? transferOrganizations[0].id : '',
        );
        transferForm.clearErrors();
        setTransferOpen(true);
    };

    const currentAccessGrants = accessBinding ? grants.filter((g) => g.binding_id === accessBinding.binding.id) : [];
    const selectedGrantMember = members.find((m) => m.user_id === grantForm.data.user_id);

    const setupPolicyCmd = setupBinding
        ? `roxi-agent owner-policy-set-root ~/.local/state/roxi-agent ${profileIdHelper.trim() || '<PROFILE_ID>'} ${project.id} ${setupBinding.workspace.id} ${setupBinding.binding.id} "${setupBinding.binding.requested_root}"`
        : '';

    return (
        <AppShell
            breadcrumbs={[
                { label: 'Organizations', href: '/dashboard' },
                { label: 'Organization', href: '/organizations/' + organizationId },
                { label: project.name },
            ]}
            title={project.name}
            subtitle="Choose which folders on your computers this project can access."
            badges={
                <>
                    <Badge variant="secondary" className="capitalize">
                        {project.role}
                    </Badge>
                    {operationsEnabled && setupReady && (
                        <Badge className="bg-emerald-600 text-white hover:bg-emerald-600">Ready</Badge>
                    )}
                </>
            }
            actions={
                <>
                    {canManage && (
                        <Button size="sm" onClick={openAddFolder}>
                            <FolderPlus className="size-4" />
                            Add folder
                        </Button>
                    )}
                    <DropdownMenu>
                        <DropdownMenuTrigger
                            aria-label="Project options"
                            className={cn(buttonVariants({ variant: 'outline', size: 'icon' }), 'size-8')}
                        >
                            <MoreHorizontal className="size-4" />
                        </DropdownMenuTrigger>
                        <DropdownMenuContent align="end">
                            {canManage && (
                                <DropdownMenuItem onSelect={openRename}>
                                    <Pencil className="size-4" />
                                    Rename project
                                </DropdownMenuItem>
                            )}
                            {canManage && transferOrganizations.length > 0 && (
                                <DropdownMenuItem onSelect={openTransfer}>
                                    <ArrowLeftRight className="size-4" />
                                    Transfer to organization
                                </DropdownMenuItem>
                            )}
                            <DropdownMenuItem onSelect={() => void copyText(project.id, 'Project ID')}>
                                <Copy className="size-4" />
                                Copy project ID
                            </DropdownMenuItem>
                            <DropdownMenuSeparator />
                            <DropdownMenuItem onSelect={() => router.visit(base + '/jobs')}>
                                <ClipboardList className="size-4" />
                                View activity log
                            </DropdownMenuItem>
                            {canManage && (
                                <>
                                    <DropdownMenuSeparator />
                                    <DropdownMenuItem
                                        variant="destructive"
                                        onSelect={() => setDeleteOpen(true)}
                                    >
                                        <Trash2 className="size-4" />
                                        Delete project
                                    </DropdownMenuItem>
                                </>
                            )}
                        </DropdownMenuContent>
                    </DropdownMenu>
                </>
            }
            navItems={[
                { label: 'Overview', href: base, active: true, icon: <FolderCode className="size-4" /> },
                { label: 'Activity', href: base + '/jobs', icon: <ClipboardList className="size-4" /> },
            ]}
        >
            <Head title={project.name} />

            {/* Warning only when a bound computer needs its mode saved */}
            {canManage && unconfiguredMachinesCount > 0 && activeTab !== 'computers' && (
                <Alert className="border-amber-200 bg-amber-50/70 text-amber-950 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
                    <AlertTriangle className="size-4 text-amber-600" />
                    <AlertTitle>One quick setting left</AlertTitle>
                    <AlertDescription className="flex flex-wrap items-center justify-between gap-3 w-full">
                        <span>
                            {unconfiguredMachinesCount} computer needs its mode saved before file editing or commands
                            can run.
                        </span>
                        <Button size="sm" variant="outline" onClick={() => setActiveTab('computers')}>
                            Review computer
                        </Button>
                    </AlertDescription>
                </Alert>
            )}

            {/* Single clean tab switcher */}
            <div className="inline-flex flex-wrap rounded-lg border bg-background p-1 shadow-2xs">
                {(
                    [
                        { key: 'folders', label: 'Folders', count: activeBindings.length || workspaces.length, icon: FolderGit2 },
                        {
                            key: 'computers',
                            label: 'Computers',
                            count: Math.max(machines.length, projectContext?.machines.length ?? 0),
                            icon: Monitor,
                            alert: unconfiguredMachinesCount > 0,
                        },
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
                                    'rounded-full px-1.5 text-[11px]',
                                    active ? 'bg-primary-foreground/20' : 'bg-muted text-muted-foreground',
                                )}
                            >
                                {tab.count}
                            </span>
                            {'alert' in tab && tab.alert && (
                                <span className="size-2 rounded-full bg-amber-500" title="Needs setup" />
                            )}
                        </button>
                    );
                })}
            </div>

            {/* TAB 1: FOLDERS */}
            {activeTab === 'folders' && (
                <div className="space-y-4">
                    {workspaces.length === 0 ? (
                        <Card className="border-dashed">
                            <CardContent className="flex flex-col items-center justify-center py-14 text-center">
                                <span className="mb-3 flex size-12 items-center justify-center rounded-full bg-primary/10 text-primary">
                                    <FolderPlus className="size-6" />
                                </span>
                                <h2 className="text-base font-semibold">No folders connected yet</h2>
                                <p className="mt-1 max-w-md text-sm text-muted-foreground">
                                    Pick a connected computer and choose a folder path. We will set up access and
                                    computer defaults automatically in one step.
                                </p>
                                {canManage && (
                                    <Button className="mt-5" onClick={openAddFolder}>
                                        <Plus className="size-4" />
                                        Add your first folder
                                    </Button>
                                )}
                            </CardContent>
                        </Card>
                    ) : (
                        <div className="space-y-3">
                            {workspaces.map((w) => {
                                const wsBindings = bindings.filter((b) => b.workspace_id === w.id);

                                if (wsBindings.length === 0) {
                                    return (
                                        <Card key={w.id}>
                                            <CardContent className="flex flex-wrap items-center justify-between gap-3 py-4">
                                                <div className="flex items-center gap-3">
                                                    <span className="flex size-9 items-center justify-center rounded-lg bg-muted">
                                                        <FolderGit2 className="size-4 text-muted-foreground" />
                                                    </span>
                                                    <div>
                                                        <div className="font-semibold text-sm">{w.name}</div>
                                                        <p className="text-xs text-muted-foreground">
                                                            Not linked to any computer folder yet.
                                                        </p>
                                                    </div>
                                                </div>
                                                {canManage && (
                                                    <Button
                                                        size="sm"
                                                        variant="outline"
                                                        onClick={() => {
                                                            bindForm.setData({
                                                                device_id:
                                                                    activeDevices.length === 1
                                                                        ? activeDevices[0].id
                                                                        : '',
                                                                requested_root: '',
                                                            });
                                                            setBindWorkspace(w);
                                                        }}
                                                    >
                                                        <Plus className="size-4" />
                                                        Link computer folder
                                                    </Button>
                                                )}
                                            </CardContent>
                                        </Card>
                                    );
                                }

                                return wsBindings.map((b) => {
                                    const bindingGrants = grants.filter((g) => g.binding_id === b.id);
                                    const isRevoked = b.state === 'revoked';
                                    const isOnline = onlineByDeviceName.get(b.device_name);

                                    return (
                                        <Card key={b.id} className={cn(isRevoked && 'opacity-70')}>
                                            <CardContent className="flex flex-col gap-3 py-4 sm:flex-row sm:items-center sm:justify-between">
                                                <div className="flex items-start gap-3.5 min-w-0">
                                                    <span className="mt-0.5 flex size-10 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary">
                                                        <FolderGit2 className="size-5" />
                                                    </span>
                                                    <div className="min-w-0 space-y-1">
                                                        <div className="flex flex-wrap items-center gap-2">
                                                            <span className="font-semibold text-sm">{w.name}</span>
                                                            <span className="inline-flex items-center gap-1.5 rounded-full border bg-muted/40 px-2 py-0.5 text-xs">
                                                                <span
                                                                    className={cn(
                                                                        'size-1.5 rounded-full',
                                                                        isOnline
                                                                            ? 'bg-emerald-500'
                                                                            : 'bg-muted-foreground/50',
                                                                    )}
                                                                />
                                                                {b.device_name}
                                                            </span>
                                                            {isRevoked ? (
                                                                <Badge variant="destructive">Revoked</Badge>
                                                            ) : bindingGrants.length === 0 ? (
                                                                <Badge
                                                                    variant="outline"
                                                                    className="border-amber-300 bg-amber-50 text-amber-900 dark:border-amber-800 dark:bg-amber-950 dark:text-amber-300"
                                                                >
                                                                    Web access not granted
                                                                </Badge>
                                                            ) : (
                                                                bindingGrants.map((g) => (
                                                                    <div key={g.user_id} className="flex flex-wrap items-center gap-1">
                                                                        {grantCapabilitiesList(g).map((cap) => (
                                                                            <Badge key={`${g.user_id}-${cap}`} variant="secondary">
                                                                                {capabilityInfo[cap]?.short ?? cap}
                                                                            </Badge>
                                                                        ))}
                                                                    </div>
                                                                ))
                                                            )}
                                                        </div>
                                                        <p className="break-all font-mono text-xs text-muted-foreground">
                                                            {b.requested_root}
                                                        </p>
                                                    </div>
                                                </div>

                                                <div className="flex shrink-0 flex-wrap items-center gap-2">
                                                    {canManage && !isRevoked && bindingGrants.length === 0 && (
                                                        <Button
                                                            size="sm"
                                                            onClick={() => {
                                                                const singleMember = members.length === 1 ? members[0] : undefined;
                                                                grantForm.setData({
                                                                    user_id: singleMember?.user_id ?? '',
                                                                    capability: 'execute',
                                                                    capabilities:
                                                                        singleMember?.role === 'viewer'
                                                                            ? ['read']
                                                                            : defaultFolderCaps,
                                                                });
                                                                setAccessBinding({ binding: b, workspace: w });
                                                            }}
                                                        >
                                                            <ShieldCheck className="size-3.5" />
                                                            Grant access
                                                        </Button>
                                                    )}
                                                    {!isRevoked && operationsEnabled && (
                                                        <Button
                                                            size="sm"
                                                            variant="outline"
                                                            onClick={() => setSetupBinding({ binding: b, workspace: w })}
                                                        >
                                                            <Terminal className="size-3.5" />
                                                            Allow on computer
                                                        </Button>
                                                    )}

                                                    {canManage && !isRevoked && (
                                                        <DropdownMenu>
                                                            <DropdownMenuTrigger
                                                                aria-label={`Folder options for ${w.name}`}
                                                                className={cn(
                                                                    buttonVariants({ variant: 'ghost', size: 'icon' }),
                                                                    'size-8',
                                                                )}
                                                            >
                                                                <MoreHorizontal className="size-4" />
                                                            </DropdownMenuTrigger>
                                                            <DropdownMenuContent align="end">
                                                                <DropdownMenuItem
                                                                    onSelect={() => {
                                                                        const singleMember = members.length === 1 ? members[0] : undefined;
                                                                        grantForm.setData({
                                                                            user_id: singleMember?.user_id ?? '',
                                                                            capability: 'execute',
                                                                            capabilities:
                                                                                singleMember?.role === 'viewer'
                                                                                    ? ['read']
                                                                                    : defaultFolderCaps,
                                                                        });
                                                                        setAccessBinding({ binding: b, workspace: w });
                                                                    }}
                                                                >
                                                                    <ShieldCheck className="size-4" />
                                                                    Manage access ({bindingGrants.length})
                                                                </DropdownMenuItem>
                                                                <DropdownMenuItem
                                                                    onSelect={() => {
                                                                        bindForm.setData({
                                                                            device_id:
                                                                                activeDevices.length === 1
                                                                                    ? activeDevices[0].id
                                                                                    : '',
                                                                            requested_root: '',
                                                                        });
                                                                        setBindWorkspace(w);
                                                                    }}
                                                                >
                                                                    <Laptop className="size-4" />
                                                                    Add another computer
                                                                </DropdownMenuItem>
                                                                <DropdownMenuItem
                                                                    onSelect={() =>
                                                                        void copyText(
                                                                            `project=${project.id} workspace=${w.id} binding=${b.id}`,
                                                                            'Folder IDs',
                                                                        )
                                                                    }
                                                                >
                                                                    <Copy className="size-4" />
                                                                    Copy technical IDs
                                                                </DropdownMenuItem>
                                                                <DropdownMenuSeparator />
                                                                <DropdownMenuItem
                                                                    variant="destructive"
                                                                    onSelect={() =>
                                                                        setConfirmAction({
                                                                            title: `Remove ${w.name} on ${b.device_name}?`,
                                                                            description:
                                                                                'Your AI client will immediately stop accessing this folder. Files on your computer are untouched.',
                                                                            confirmLabel: 'Revoke folder access',
                                                                            onConfirm: () =>
                                                                                router.post(
                                                                                    base +
                                                                                        '/bindings/' +
                                                                                        b.id +
                                                                                        '/revoke',
                                                                                    {},
                                                                                    {
                                                                                        preserveScroll: true,
                                                                                        onSuccess: () =>
                                                                                            toast.success(
                                                                                                'Folder access revoked',
                                                                                            ),
                                                                                    },
                                                                                ),
                                                                        })
                                                                    }
                                                                >
                                                                    <Trash2 className="size-4" />
                                                                    Revoke folder
                                                                </DropdownMenuItem>
                                                            </DropdownMenuContent>
                                                        </DropdownMenu>
                                                    )}
                                                </div>
                                            </CardContent>
                                        </Card>
                                    );
                                });
                            })}
                        </div>
                    )}
                </div>
            )}

            {/* TAB 2: COMPUTERS */}
            {activeTab === 'computers' && (
                <div className="space-y-4">
                    {machines.length === 0 ? (
                        <Card className="border-dashed">
                            <CardContent className="py-12 text-center">
                                <Monitor className="mx-auto mb-2.5 size-8 text-muted-foreground/60" />
                                <p className="text-sm font-medium">No computers linked to this project yet</p>
                                <p className="mt-1 text-xs text-muted-foreground">
                                    Add a folder first and your computer will show up here automatically.
                                </p>
                                {canManage && (
                                    <Button size="sm" className="mt-4" onClick={openAddFolder}>
                                        <FolderPlus className="size-4" />
                                        Add folder
                                    </Button>
                                )}
                            </CardContent>
                        </Card>
                    ) : (
                        canManage &&
                        machines.map((machine) => (
                            <ComputerCard
                                key={machine.device_id}
                                base={base}
                                machine={machine}
                                online={onlineByDeviceId.get(machine.device_id)}
                            />
                        ))
                    )}

                    {/* Clean live summary for non-owners or verification */}
                    {projectContext && projectContext.machines.length > 0 && (
                        <Card>
                            <CardHeader className="pb-3">
                                <CardTitle className="text-base flex items-center gap-2">
                                    <CheckCircle2 className="size-4 text-emerald-600" />
                                    Active MCP connections
                                </CardTitle>
                                <CardDescription>
                                    Exact folders visible to your AI client right now.
                                </CardDescription>
                            </CardHeader>
                            <CardContent className="space-y-2.5">
                                {projectContext.machines.map((machine) => (
                                    <div key={machine.device_id} className="rounded-lg border bg-background p-3 space-y-2">
                                        <div className="flex flex-wrap items-center gap-2 text-sm">
                                            <span className="font-medium">{machine.alias ?? machine.display_name}</span>
                                            <Badge variant="outline" className="text-xs">
                                                {machine.environment ?? 'not set'}
                                            </Badge>
                                            <Badge
                                                variant="outline"
                                                className={cn(
                                                    'text-xs',
                                                    machine.online &&
                                                        'border-emerald-300 bg-emerald-50 text-emerald-800 dark:border-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
                                                )}
                                            >
                                                {machine.online ? 'Online' : 'Offline'}
                                            </Badge>
                                        </div>
                                        <div className="space-y-1">
                                            {machine.workspaces.map((w) => (
                                                <div
                                                    key={w.binding_id}
                                                    className="flex flex-wrap items-center justify-between gap-2 rounded bg-muted/40 px-2.5 py-1.5 text-xs"
                                                >
                                                    <div className="min-w-0">
                                                        <span className="font-medium">{w.workspace_name}: </span>
                                                        <code className="break-all text-muted-foreground">
                                                            {w.requested_root}
                                                        </code>
                                                    </div>
                                                    <div className="flex flex-wrap items-center gap-1">
                                                        {(w.requested_capabilities && w.requested_capabilities.length > 0
                                                            ? w.requested_capabilities
                                                            : [w.requested_capability]
                                                        ).map((cap) => (
                                                            <Badge key={`${w.binding_id}-${cap}`} variant="secondary" className="text-[11px]">
                                                                {capabilityInfo[cap as CapabilityKey]?.short ?? cap}
                                                            </Badge>
                                                        ))}
                                                    </div>
                                                </div>
                                            ))}
                                        </div>
                                    </div>
                                ))}
                            </CardContent>
                        </Card>
                    )}
                </div>
            )}

            {/* TAB 3: TEAM */}
            {activeTab === 'team' && (
                <Card>
                    <CardHeader className="pb-4">
                        <div className="flex flex-wrap items-start justify-between gap-4">
                            <div>
                                <CardTitle>Project team</CardTitle>
                                <CardDescription>
                                    People who can see this project and be given access to its folders.
                                </CardDescription>
                            </div>
                            {canManage && eligibleMembers.some((m) => !members.some((p) => p.user_id === m.user_id)) && (
                                <Button size="sm" onClick={() => setAddMemberOpen(true)}>
                                    <UserPlus className="size-4" />
                                    Add teammate
                                </Button>
                            )}
                        </div>
                    </CardHeader>
                    <CardContent>
                        <div className="divide-y rounded-lg border">
                            {members.map((m) => (
                                <div
                                    key={m.user_id}
                                    className="flex flex-wrap items-center justify-between gap-3 p-3.5"
                                >
                                    <div className="flex items-center gap-3">
                                        <span className="flex size-9 items-center justify-center rounded-full bg-primary/10 text-xs font-semibold uppercase text-primary">
                                            {m.name.slice(0, 2)}
                                        </span>
                                        <div>
                                            <div className="text-sm font-medium">{m.name}</div>
                                            <div className="text-xs text-muted-foreground capitalize">{m.role}</div>
                                        </div>
                                    </div>
                                    {canManage && m.role !== 'owner' && (
                                        <DropdownMenu>
                                            <DropdownMenuTrigger
                                                aria-label={`Options for ${m.name}`}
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
                                                        setConfirmAction({
                                                            title: `Change ${m.name} to ${m.role === 'developer' ? 'viewer' : 'developer'}?`,
                                                            description:
                                                                'Existing folder grants for this teammate will be cleared so you can assign fresh access.',
                                                            confirmLabel: 'Change role',
                                                            onConfirm: () =>
                                                                router.post(
                                                                    base + '/members',
                                                                    {
                                                                        user_id: m.user_id,
                                                                        role:
                                                                            m.role === 'developer'
                                                                                ? 'viewer'
                                                                                : 'developer',
                                                                    },
                                                                    {
                                                                        preserveScroll: true,
                                                                        onSuccess: () => toast.success('Role updated'),
                                                                    },
                                                                ),
                                                        })
                                                    }
                                                >
                                                    Switch to {m.role === 'developer' ? 'Viewer' : 'Developer'}
                                                </DropdownMenuItem>
                                                <DropdownMenuSeparator />
                                                <DropdownMenuItem
                                                    variant="destructive"
                                                    onSelect={() =>
                                                        setConfirmAction({
                                                            title: `Remove ${m.name} from ${project.name}?`,
                                                            description:
                                                                'They will lose access to all folders in this project.',
                                                            confirmLabel: 'Remove teammate',
                                                            onConfirm: () =>
                                                                router.post(
                                                                    base + '/members/' + m.user_id + '/remove',
                                                                    {},
                                                                    {
                                                                        preserveScroll: true,
                                                                        onSuccess: () =>
                                                                            toast.success('Teammate removed'),
                                                                    },
                                                                ),
                                                        })
                                                    }
                                                >
                                                    <Trash2 className="size-4" />
                                                    Remove from project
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

            {/* SHEET: 1-Step Add Folder */}
            <Sheet open={addFolderOpen} onOpenChange={setAddFolderOpen} side="right">
                <SheetContent className="w-full sm:max-w-lg overflow-y-auto p-6">
                    <SheetHeader className="p-0">
                        <SheetTitle className="flex items-center gap-2 text-lg">
                            <FolderPlus className="size-5 text-primary" />
                            Add a folder
                        </SheetTitle>
                        <SheetDescription>
                            Connect a folder on one of your computers in one step. Access and computer defaults are
                            configured automatically.
                        </SheetDescription>
                    </SheetHeader>

                    <form
                        className="mt-6 space-y-5"
                        onSubmit={(e) => {
                            e.preventDefault();
                            folderForm.post(base + '/folders', {
                                preserveScroll: true,
                                onSuccess: () => {
                                    setAddFolderOpen(false);
                                    toast.success('Folder connected! Click "Allow on computer" to finish setup.');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="quick-device">1. Which computer?</Label>
                            {activeDevices.length === 0 ? (
                                <Alert className="border-amber-200 bg-amber-50/70 text-amber-950">
                                    <AlertTriangle className="size-4 text-amber-600" />
                                    <AlertTitle>No computers connected</AlertTitle>
                                    <AlertDescription>
                                        Go to your{' '}
                                        <Link
                                            href={'/organizations/' + organizationId}
                                            className="font-medium underline underline-offset-4"
                                        >
                                            Organization page
                                        </Link>{' '}
                                        and connect a computer first.
                                    </AlertDescription>
                                </Alert>
                            ) : (
                                <select
                                    id="quick-device"
                                    required
                                    className="h-10 w-full rounded-md border border-input bg-background px-3 text-sm"
                                    value={folderForm.data.device_id}
                                    onChange={(e) => folderForm.setData('device_id', e.target.value)}
                                >
                                    <option value="">Choose a connected computer…</option>
                                    {activeDevices.map((d) => (
                                        <option key={d.id} value={d.id}>
                                            {d.display_name}
                                        </option>
                                    ))}
                                </select>
                            )}
                            {folderForm.errors.device_id && (
                                <p className="text-xs text-destructive">{folderForm.errors.device_id}</p>
                            )}
                        </div>

                        <div className="space-y-1.5">
                            <Label htmlFor="quick-path">2. Folder path on that computer</Label>
                            <Input
                                id="quick-path"
                                required
                                className="font-mono text-xs"
                                placeholder="/home/user/Projects/my-app"
                                value={folderForm.data.requested_root}
                                onChange={(e) => {
                                    const nextPath = e.target.value;
                                    const guessed = folderNameFromPath(nextPath);
                                    folderForm.setData({
                                        ...folderForm.data,
                                        requested_root: nextPath,
                                        name: folderNameTouched ? folderForm.data.name : guessed || folderForm.data.name,
                                    });
                                }}
                            />
                            <p className="text-xs text-muted-foreground">
                                Full path starting with <code className="rounded bg-muted px-1">/</code>.
                            </p>
                            {folderForm.errors.requested_root && (
                                <p className="text-xs text-destructive">{folderForm.errors.requested_root}</p>
                            )}
                        </div>

                        <div className="space-y-1.5">
                            <Label htmlFor="quick-name">3. Friendly label</Label>
                            <Input
                                id="quick-name"
                                required
                                maxLength={120}
                                placeholder="e.g. Main App"
                                value={folderForm.data.name}
                                onChange={(e) => {
                                    setFolderNameTouched(true);
                                    folderForm.setData('name', e.target.value);
                                }}
                            />
                            {folderForm.errors.name && (
                                <p className="text-xs text-destructive">{folderForm.errors.name}</p>
                            )}
                        </div>

                        <div className="space-y-2">
                            <Label>4. Choose permissions (select one or more cards)</Label>
                            <CapabilityChoiceCards
                                selected={folderForm.data.capabilities}
                                operationsEnabled={operationsEnabled}
                                onChange={(next) => {
                                    const primary: CapabilityKey = next.includes('execute')
                                        ? 'execute'
                                        : next.includes('write')
                                          ? 'write'
                                          : 'read';
                                    folderForm.setData({
                                        ...folderForm.data,
                                        capabilities: next,
                                        capability: primary,
                                    });
                                }}
                            />
                            {(folderForm.errors.capability || folderForm.errors.capabilities) && (
                                <p className="text-xs text-destructive">
                                    {folderForm.errors.capability || folderForm.errors.capabilities}
                                </p>
                            )}
                        </div>

                        <SheetFooter className="p-0 pt-2 flex-row justify-end gap-2">
                            <Button type="button" variant="outline" onClick={() => setAddFolderOpen(false)}>
                                Cancel
                            </Button>
                            <Button type="submit" disabled={folderForm.processing || activeDevices.length === 0}>
                                {folderForm.processing ? 'Adding…' : 'Add folder'}
                            </Button>
                        </SheetFooter>
                    </form>
                </SheetContent>
            </Sheet>

            {/* SHEET: Manage Access on a Folder */}
            <Sheet open={accessBinding !== null} onOpenChange={(open) => !open && setAccessBinding(null)} side="right">
                <SheetContent className="w-full sm:max-w-md overflow-y-auto p-6">
                    <SheetHeader className="p-0">
                        <SheetTitle>Folder access</SheetTitle>
                        <SheetDescription>
                            {accessBinding
                                ? `${accessBinding.workspace.name} on ${accessBinding.binding.device_name}`
                                : ''}
                        </SheetDescription>
                    </SheetHeader>

                    {accessBinding && (
                        <div className="mt-5 space-y-5">
                            <div className="rounded-lg border bg-muted/30 px-3 py-2 font-mono text-xs break-all text-muted-foreground">
                                {accessBinding.binding.requested_root}
                            </div>

                            <div className="space-y-2">
                                <Label className="text-xs text-muted-foreground uppercase tracking-wide">
                                    Current access
                                </Label>
                                {currentAccessGrants.length === 0 ? (
                                    <p className="text-xs text-muted-foreground">No one has access yet.</p>
                                ) : (
                                    currentAccessGrants.map((g) => (
                                        <div
                                            key={g.user_id}
                                            className="flex items-center justify-between gap-2 rounded-lg border bg-background px-3 py-2.5"
                                        >
                                            <div>
                                                <div className="text-sm font-medium">
                                                    {members.find((m) => m.user_id === g.user_id)?.name ?? g.user_id}
                                                </div>
                                                <div className="mt-1 flex flex-wrap items-center gap-1">
                                                    {grantCapabilitiesList(g).map((cap) => (
                                                        <Badge key={`${g.user_id}-${cap}`} variant="secondary" className="text-[11px]">
                                                            {capabilityInfo[cap]?.label ?? cap}
                                                        </Badge>
                                                    ))}
                                                </div>
                                            </div>
                                            <Button
                                                size="sm"
                                                variant="ghost"
                                                className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                onClick={() =>
                                                    router.post(
                                                        base +
                                                            '/bindings/' +
                                                            accessBinding.binding.id +
                                                            '/grants/' +
                                                            g.user_id +
                                                            '/remove',
                                                        {},
                                                        {
                                                            preserveScroll: true,
                                                            onSuccess: () => toast.success('Access removed'),
                                                        },
                                                    )
                                                }
                                            >
                                                Remove
                                            </Button>
                                        </div>
                                    ))
                                )}
                            </div>

                            <form
                                className="space-y-3 border-t pt-4"
                                onSubmit={(e) => {
                                    e.preventDefault();
                                    grantForm.post(base + '/bindings/' + accessBinding.binding.id + '/grants', {
                                        preserveScroll: true,
                                        onSuccess: () => toast.success('Access updated'),
                                    });
                                }}
                            >
                                <Label className="text-sm font-semibold">Add or change access</Label>
                                <select
                                    aria-label="Member"
                                    required
                                    className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
                                    value={grantForm.data.user_id}
                                    onChange={(e) => {
                                        const nextMember = members.find((m) => m.user_id === e.target.value);
                                        const nextCaps =
                                            nextMember?.role === 'viewer'
                                                ? (['read'] as CapabilityKey[])
                                                : normalizeCapabilitySelection(grantForm.data.capabilities, {
                                                      allowWrite: operationsEnabled,
                                                      allowExecute: true,
                                                  });
                                        const primary: CapabilityKey = nextCaps.includes('execute')
                                            ? 'execute'
                                            : nextCaps.includes('write')
                                              ? 'write'
                                              : 'read';
                                        grantForm.setData({
                                            ...grantForm.data,
                                            user_id: e.target.value,
                                            capability: primary,
                                            capabilities: nextCaps,
                                        });
                                    }}
                                >
                                    <option value="">Select person…</option>
                                    {members.map((m) => (
                                        <option key={m.user_id} value={m.user_id}>
                                            {m.name} ({m.role})
                                        </option>
                                    ))}
                                </select>
                                <CapabilityChoiceCards
                                    selected={grantForm.data.capabilities}
                                    operationsEnabled={operationsEnabled}
                                    isViewer={selectedGrantMember?.role === 'viewer'}
                                    onChange={(next) => {
                                        const primary: CapabilityKey = next.includes('execute')
                                            ? 'execute'
                                            : next.includes('write')
                                              ? 'write'
                                              : 'read';
                                        grantForm.setData({
                                            ...grantForm.data,
                                            capabilities: next,
                                            capability: primary,
                                        });
                                    }}
                                />
                                {(grantForm.errors.user_id ||
                                    grantForm.errors.capability ||
                                    grantForm.errors.capabilities) && (
                                    <p className="text-xs text-destructive">
                                        {grantForm.errors.user_id ||
                                            grantForm.errors.capability ||
                                            grantForm.errors.capabilities}
                                    </p>
                                )}
                                <Button type="submit" size="sm" className="w-full" disabled={grantForm.processing}>
                                    Save access
                                </Button>
                            </form>
                        </div>
                    )}
                </SheetContent>
            </Sheet>

            {/* DIALOG: Allow Folder on Computer */}
            <Dialog open={setupBinding !== null} onOpenChange={(open) => !open && setSetupBinding(null)}>
                <DialogContent className="sm:max-w-lg">
                    <DialogHeader>
                        <DialogTitle className="flex items-center gap-2">
                            <Terminal className="size-4 text-primary" />
                            Allow this folder on {setupBinding?.binding.device_name}
                        </DialogTitle>
                        <DialogDescription>
                            Run one short command on <strong>{setupBinding?.binding.device_name}</strong> and press
                            Enter. No IDs or worker restart needed.
                        </DialogDescription>
                    </DialogHeader>

                    {setupBinding && (
                        <div className="space-y-4">
                            <div className="flex items-center justify-between gap-3 rounded-xl border border-primary/25 bg-primary/[0.04] px-4 py-3">
                                <code className="font-mono text-base font-semibold tracking-tight">
                                    roxicommander allow
                                </code>
                                <CopyButton
                                    value="roxicommander allow"
                                    label="Copy"
                                    toastMessage="Copied `roxicommander allow`"
                                />
                            </div>

                            <div className="rounded-lg border bg-muted/30 px-3.5 py-2.5 text-xs text-muted-foreground space-y-1">
                                <div>
                                    Folder: <strong className="text-foreground">{setupBinding.workspace.name}</strong>
                                </div>
                                <div className="break-all font-mono">{setupBinding.binding.requested_root}</div>
                            </div>

                            <p className="text-xs text-muted-foreground leading-relaxed">
                                Need to install or update <code className="rounded bg-muted px-1 font-mono">roxicommander</code>{' '}
                                on that computer first? Run:{' '}
                                <code className="rounded bg-muted px-1.5 py-0.5 font-mono text-foreground">
                                    curl -fsSL{' '}
                                    {typeof window !== 'undefined' ? window.location.origin : 'https://commander.roxivia.ir'}
                                    /commander/install | bash
                                </code>
                            </p>

                            <Collapsible>
                                <CollapsibleTrigger className="inline-flex items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground transition-colors">
                                    <span>Manual fallback command (older agent versions)</span>
                                    <ChevronDown className="size-3.5" />
                                </CollapsibleTrigger>
                                <CollapsibleContent>
                                    <div className="mt-3 space-y-3 rounded-lg border bg-muted/20 p-3">
                                        <div className="space-y-1">
                                            <Label htmlFor="profile-id-helper" className="text-xs text-muted-foreground">
                                                Optional Profile ID
                                            </Label>
                                            <Input
                                                id="profile-id-helper"
                                                className="h-8 bg-background font-mono text-xs"
                                                placeholder="Leave blank to keep <PROFILE_ID>"
                                                value={profileIdHelper}
                                                onChange={(e) => setProfileIdHelper(e.target.value)}
                                            />
                                        </div>
                                        <code className="block break-all font-mono text-[11px] leading-relaxed text-muted-foreground">
                                            {setupPolicyCmd}
                                        </code>
                                        <CopyButton
                                            value={setupPolicyCmd}
                                            label="Copy manual command"
                                            toastMessage="Manual command copied"
                                        />
                                    </div>
                                </CollapsibleContent>
                            </Collapsible>
                        </div>
                    )}

                    <DialogFooter>
                        <Button variant="outline" onClick={() => setSetupBinding(null)}>
                            Done
                        </Button>
                    </DialogFooter>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Rename Project */}
            <Dialog open={renameOpen} onOpenChange={setRenameOpen}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle>Rename project</DialogTitle>
                        <DialogDescription>
                            All connected computers, folders, and MCP links stay intact.
                        </DialogDescription>
                    </DialogHeader>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            renameForm.post(base + '/rename', {
                                preserveScroll: true,
                                onSuccess: () => {
                                    setRenameOpen(false);
                                    toast.success('Project renamed');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="project-rename-input">Project name</Label>
                            <Input
                                id="project-rename-input"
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
                            <Button type="button" variant="outline" onClick={() => setRenameOpen(false)}>
                                Cancel
                            </Button>
                            <Button type="submit" disabled={renameForm.processing}>
                                {renameForm.processing ? 'Saving…' : 'Save name'}
                            </Button>
                        </DialogFooter>
                    </form>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Bind Another Computer to Existing Workspace */}
            <Dialog open={bindWorkspace !== null} onOpenChange={(open) => !open && setBindWorkspace(null)}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle>Add computer to {bindWorkspace?.name}</DialogTitle>
                        <DialogDescription>
                            Link a folder path on another connected computer to this workspace.
                        </DialogDescription>
                    </DialogHeader>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            if (!bindWorkspace) return;
                            bindForm.post(base + '/workspaces/' + bindWorkspace.id + '/bindings', {
                                preserveScroll: true,
                                onSuccess: () => {
                                    bindForm.reset('requested_root');
                                    setBindWorkspace(null);
                                    toast.success('Computer folder linked');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="bind-device">Computer</Label>
                            <select
                                id="bind-device"
                                required
                                className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
                                value={bindForm.data.device_id}
                                onChange={(e) => bindForm.setData('device_id', e.target.value)}
                            >
                                <option value="">Select computer…</option>
                                {activeDevices.map((d) => (
                                    <option key={d.id} value={d.id}>
                                        {d.display_name}
                                    </option>
                                ))}
                            </select>
                        </div>
                        <div className="space-y-1.5">
                            <Label htmlFor="bind-root">Folder path</Label>
                            <Input
                                id="bind-root"
                                required
                                className="font-mono text-xs"
                                placeholder="/home/user/Projects/my-app"
                                value={bindForm.data.requested_root}
                                onChange={(e) => bindForm.setData('requested_root', e.target.value)}
                            />
                            {(bindForm.errors.device_id || bindForm.errors.requested_root) && (
                                <p className="text-xs text-destructive">
                                    {bindForm.errors.device_id || bindForm.errors.requested_root}
                                </p>
                            )}
                        </div>
                        <DialogFooter>
                            <Button type="button" variant="outline" onClick={() => setBindWorkspace(null)}>
                                Cancel
                            </Button>
                            <Button type="submit" disabled={bindForm.processing || activeDevices.length === 0}>
                                Link folder
                            </Button>
                        </DialogFooter>
                    </form>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Add Project Member */}
            <Dialog open={addMemberOpen} onOpenChange={setAddMemberOpen}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle>Add teammate to {project.name}</DialogTitle>
                        <DialogDescription>
                            Choose an organization member and their role in this project.
                        </DialogDescription>
                    </DialogHeader>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            memberForm.post(base + '/members', {
                                preserveScroll: true,
                                onSuccess: () => {
                                    memberForm.reset();
                                    setAddMemberOpen(false);
                                    toast.success('Teammate added');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="add-member-user">Organization member</Label>
                            <select
                                id="add-member-user"
                                required
                                className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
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
                        </div>
                        <div className="space-y-1.5">
                            <Label htmlFor="add-member-role">Project role</Label>
                            <select
                                id="add-member-role"
                                className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
                                value={memberForm.data.role}
                                onChange={(e) => memberForm.setData('role', e.target.value)}
                            >
                                <option value="developer">Developer — can be granted read, edit &amp; shell</option>
                                <option value="viewer">Viewer — read-only access</option>
                            </select>
                        </div>
                        <DialogFooter>
                            <Button type="button" variant="outline" onClick={() => setAddMemberOpen(false)}>
                                Cancel
                            </Button>
                            <Button type="submit" disabled={memberForm.processing}>
                                Add teammate
                            </Button>
                        </DialogFooter>
                    </form>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Transfer Project to Another Organization */}
            <Dialog open={transferOpen} onOpenChange={setTransferOpen}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle className="flex items-center gap-2">
                            <ArrowLeftRight className="size-4 text-primary" />
                            Transfer {project.name}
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
                            transferForm.post(base + '/transfer', {
                                preserveScroll: true,
                                onSuccess: () => {
                                    setTransferOpen(false);
                                    toast.success('Project transferred');
                                },
                                onError: () => {
                                    toast.error('Could not transfer project. Make sure no active jobs are running.');
                                },
                            });
                        }}
                    >
                        <div className="space-y-1.5">
                            <Label htmlFor="transfer-target-org">Destination organization</Label>
                            <select
                                id="transfer-target-org"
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
                            <Button type="button" variant="outline" onClick={() => setTransferOpen(false)}>
                                Cancel
                            </Button>
                            <Button type="submit" disabled={transferForm.processing || !transferForm.data.target_organization_id}>
                                {transferForm.processing ? 'Transferring…' : 'Transfer project'}
                            </Button>
                        </DialogFooter>
                    </form>
                </DialogContent>
            </Dialog>

            {/* DIALOG: Delete Project */}
            <Dialog open={deleteOpen} onOpenChange={(open) => !deletingProject && setDeleteOpen(open)}>
                <DialogContent>
                    <DialogHeader>
                        <DialogTitle className="text-destructive">Delete {project.name}?</DialogTitle>
                        <DialogDescription>
                            This permanently removes the project and its configured folders and grants from this
                            organization. Local files on your computers are never deleted.
                        </DialogDescription>
                    </DialogHeader>
                    <DialogFooter>
                        <Button
                            type="button"
                            variant="outline"
                            disabled={deletingProject}
                            onClick={() => setDeleteOpen(false)}
                        >
                            Cancel
                        </Button>
                        <Button
                            type="button"
                            variant="destructive"
                            disabled={deletingProject}
                            onClick={() => {
                                setDeletingProject(true);
                                router.post(
                                    base + '/delete',
                                    {},
                                    {
                                        onSuccess: () => {
                                            setDeleteOpen(false);
                                            toast.success('Project deleted');
                                        },
                                        onError: () => {
                                            setDeletingProject(false);
                                            toast.error('Could not delete project (check if jobs exist).');
                                        },
                                        onFinish: () => setDeletingProject(false),
                                    },
                                );
                            }}
                        >
                            {deletingProject ? 'Deleting…' : 'Delete project'}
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
