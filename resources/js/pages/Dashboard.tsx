import { useState } from 'react';
import { Head, Link, router, useForm } from '@inertiajs/react';
import { AlertCircle, ArrowRight, Building2, MailPlus, Plus, X } from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';

type Organization = { id: string; name: string; role: string };

export default function Dashboard({
    user,
    organizations,
    invitations,
    localAuth,
    mcpOAuthEnabled = false,
    mcpEnabledOrgIds = [],
    status,
}: {
    user: { name: string; email: string; email_verified_at: string | null };
    organizations: Organization[];
    localAuth?: boolean;
    mcpOAuthEnabled?: boolean;
    mcpEnabledOrgIds?: string[];
    status?: string;
    invitations: { id: string; organization_name: string; role: string }[];
}) {
    const form = useForm({ name: '' });
    const [showCreate, setShowCreate] = useState(organizations.length === 0);

    return (
        <AppShell
            title="Organizations"
            subtitle={`Welcome back, ${user.name} (${user.email}). Select an organization to manage projects, devices, and MCP access.`}
            actions={
                user.email_verified_at ? (
                    <Button
                        size="sm"
                        variant={showCreate ? 'outline' : 'default'}
                        onClick={() => setShowCreate((prev) => !prev)}
                    >
                        {showCreate ? <X className="size-4" /> : <Plus className="size-4" />}
                        {showCreate ? 'Close' : 'New organization'}
                    </Button>
                ) : null
            }
        >
            <Head title="Organizations" />

            {status && (
                <div
                    role="status"
                    className="rounded-lg border border-emerald-200 bg-emerald-50/70 px-4 py-3 text-sm text-emerald-900 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200"
                >
                    {status}
                </div>
            )}

            {!user.email_verified_at && (
                <div className="flex items-start gap-3 rounded-lg border border-amber-200 bg-amber-50/70 p-4 text-sm text-amber-950 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
                    <AlertCircle className="mt-0.5 size-4 shrink-0" />
                    <div className="space-y-1">
                        <p className="font-medium">Account verification required</p>
                        <p className="text-amber-900/80 dark:text-amber-200/80">
                            {localAuth
                                ? 'Your account is pending administrator verification before you can manage organizations or devices.'
                                : 'Verify your email before managing devices or memberships.'}{' '}
                            <Link className="font-medium underline underline-offset-4" href="/verify-email">
                                {localAuth ? 'View verification details' : 'Request verification'}
                            </Link>
                        </p>
                    </div>
                </div>
            )}

            {invitations.length > 0 && (
                <Card>
                    <CardHeader className="pb-3">
                        <CardTitle className="flex items-center gap-2 text-base">
                            <MailPlus className="size-4 text-primary" />
                            Pending invitations
                        </CardTitle>
                        <CardDescription>Accept an invitation to join an existing organization.</CardDescription>
                    </CardHeader>
                    <CardContent className="space-y-2.5">
                        {invitations.map((invite) => (
                            <div
                                key={invite.id}
                                className="flex flex-wrap items-center justify-between gap-3 rounded-lg border bg-background p-3.5"
                            >
                                <div className="flex items-center gap-2.5">
                                    <span className="font-medium">{invite.organization_name}</span>
                                    <Badge variant="secondary" className="capitalize">
                                        {invite.role}
                                    </Badge>
                                </div>
                                <Button size="sm" onClick={() => router.post('/invitations/' + invite.id + '/accept')}>
                                    Accept invitation
                                </Button>
                            </div>
                        ))}
                    </CardContent>
                </Card>
            )}

            {showCreate && (
                <Card>
                    <CardHeader className="pb-3">
                        <CardTitle className="text-base">Create a new organization</CardTitle>
                        <CardDescription>
                            Organizations group your enrolled machines, projects, and team members.
                        </CardDescription>
                    </CardHeader>
                    <CardContent>
                        <form
                            className="flex flex-wrap items-start gap-2.5"
                            onSubmit={(e) => {
                                e.preventDefault();
                                form.post('/organizations', {
                                    onSuccess: () => {
                                        form.reset();
                                        setShowCreate(false);
                                    },
                                });
                            }}
                        >
                            <div className="flex-1 min-w-[220px] max-w-sm space-y-1">
                                <Input
                                    aria-label="Organization name"
                                    placeholder="e.g. Personal, Joolio, DevLab"
                                    required
                                    maxLength={120}
                                    value={form.data.name}
                                    onChange={(e) => form.setData('name', e.target.value)}
                                />
                                {form.errors.name && <p className="text-xs text-destructive">{form.errors.name}</p>}
                            </div>
                            <Button type="submit" disabled={form.processing || !user.email_verified_at}>
                                {form.processing ? 'Creating…' : 'Create organization'}
                            </Button>
                        </form>
                    </CardContent>
                </Card>
            )}

            {organizations.length > 0 ? (
                <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
                    {organizations.map((org) => (
                        <Link key={org.id} href={'/organizations/' + org.id} className="group block">
                            <Card className="h-full transition-all hover:border-primary/50 hover:shadow-md">
                                <CardHeader className="gap-3">
                                    <div className="flex items-start justify-between gap-2">
                                        <span className="flex size-10 items-center justify-center rounded-lg bg-primary/10 text-primary">
                                            <Building2 className="size-5" />
                                        </span>
                                        <div className="flex items-center gap-1.5">
                                            {mcpOAuthEnabled && mcpEnabledOrgIds.includes(org.id) && (
                                                <Badge
                                                    variant="outline"
                                                    className="border-emerald-300 bg-emerald-50 text-emerald-800 dark:border-emerald-800 dark:bg-emerald-950 dark:text-emerald-300"
                                                >
                                                    MCP
                                                </Badge>
                                            )}
                                            <Badge variant="secondary" className="capitalize">
                                                {org.role}
                                            </Badge>
                                        </div>
                                    </div>
                                    <div className="space-y-1">
                                        <CardTitle className="flex items-center justify-between gap-2 text-lg">
                                            <span className="truncate">{org.name}</span>
                                            <ArrowRight className="size-4 shrink-0 text-muted-foreground transition-transform group-hover:translate-x-0.5 group-hover:text-foreground" />
                                        </CardTitle>
                                        <CardDescription className="truncate font-mono text-[11px]">
                                            {org.id}
                                        </CardDescription>
                                    </div>
                                </CardHeader>
                            </Card>
                        </Link>
                    ))}
                </div>
            ) : (
                <Card className="border-dashed">
                    <CardContent className="flex flex-col items-center justify-center py-12 text-center">
                        <Building2 className="mb-3 size-9 text-muted-foreground/60" />
                        <p className="font-medium">No organizations yet</p>
                        <p className="mt-1 max-w-sm text-sm text-muted-foreground">
                            Create your first organization above to connect devices and configure projects.
                        </p>
                    </CardContent>
                </Card>
            )}
        </AppShell>
    );
}
