import { Head, Link, router, useForm } from '@inertiajs/react';
import { Card, CardHeader, CardTitle, CardDescription, CardContent } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Monitor, UserRound, ShieldCheck } from 'lucide-react';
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
    const form = useForm({ code: '', fingerprint: '' });
    const profileForm = useForm({ code: '', fingerprint: '' });
    const legacyDevices = devices.filter((device) => !profiles.some((profile) => profile.device_id === device.id));
    const installations = [...new Set(profiles.map((profile) => profile.installation_id))];
    const base = '/organizations/' + organization.id;
    const invite = useForm({ email: '', role: 'member' });
    const projectForm = useForm({ name: '' });
    return (
        <main className="mx-auto max-w-5xl p-6 space-y-6">
            <Head title={organization.name} />
            <Link href="/dashboard" className="text-sm underline">
                Organizations
            </Link>
            <div>
                <h1 className="text-2xl font-semibold">{organization.name}</h1>
                <Badge variant="secondary">{organization.role}</Badge>
                <Link className="ml-3 text-sm underline" href={base + '/monitoring'}>
                    Resource monitoring
                </Link>
            </div>
            {status && (
                <p role="status" className="text-sm">
                    {status}
                </p>
            )}
            <Card>
                <CardHeader>
                    <CardTitle>Projects</CardTitle>
                    <CardDescription>Only projects with explicit membership are listed.</CardDescription>
                </CardHeader>
                <CardContent className="space-y-4">
                    <div className="grid gap-3 sm:grid-cols-2">
                        {projects.map((project) => (
                            <Link
                                className="rounded-lg border p-4 hover:border-primary"
                                key={project.id}
                                href={base + '/projects/' + project.id}
                            >
                                <div className="font-medium">{project.name}</div>
                                <Badge variant="secondary">{project.role}</Badge>
                            </Link>
                        ))}
                    </div>
                    {projects.length === 0 && <p className="text-sm text-muted-foreground">No assigned projects.</p>}
                    {canManageMembers && (
                        <form
                            className="flex flex-wrap gap-2"
                            onSubmit={(e) => {
                                e.preventDefault();
                                projectForm.post(base + '/projects', { onSuccess: () => projectForm.reset() });
                            }}
                        >
                            <Input
                                aria-label="Project name"
                                className="max-w-xs"
                                required
                                maxLength={120}
                                placeholder="Project name"
                                value={projectForm.data.name}
                                onChange={(e) => projectForm.setData('name', e.target.value)}
                            />
                            <Button type="submit" disabled={projectForm.processing}>Create project</Button>
                            <p className="text-sm text-destructive">{projectForm.errors.name}</p>
                        </form>
                    )}
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle>Members</CardTitle>
                    <CardDescription>Roles and membership for this workspace.</CardDescription>
                </CardHeader>
                <CardContent className="space-y-3">
                    {members.map((member) => (
                        <div key={member.user_id} className="flex flex-wrap gap-2 items-center border rounded-lg p-3">
                            <span className="flex-1 font-medium">{member.name}</span>
                            <Badge variant="secondary">{member.role}</Badge>
                            {canManageMembers && member.role !== 'owner' && (
                                <>
                                    <Button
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
                                        variant="destructive"
                                        onClick={() => {
                                            if (window.confirm('Remove this member?'))
                                                router.post(base + '/members/' + member.user_id + '/remove');
                                        }}
                                    >
                                        Remove
                                    </Button>
                                </>
                            )}
                        </div>
                    ))}
                    {canManageMembers && (
                        <form
                            className="space-y-2 border-t pt-4"
                            onSubmit={(e) => {
                                e.preventDefault();
                                invite.post(base + '/invitations', { onSuccess: () => invite.reset() });
                            }}
                        >
                            <Label htmlFor="invite-email">Invite a verified account</Label>
                            <div className="flex flex-wrap gap-2">
                                <Input
                                    id="invite-email"
                                    className="max-w-xs"
                                    type="email"
                                    required
                                    placeholder="user@example.com"
                                    value={invite.data.email}
                                    onChange={(e) => invite.setData('email', e.target.value)}
                                />
                                <select
                                    aria-label="Role"
                                    className="h-9 border rounded-md bg-background px-3 text-sm"
                                    value={invite.data.role}
                                    onChange={(e) => invite.setData('role', e.target.value)}
                                >
                                    <option value="member">Member</option>
                                    <option value="admin">Admin</option>
                                </select>
                                <Button type="submit" disabled={invite.processing}>Invite</Button>
                            </div>
                            <p className="text-sm text-destructive">{invite.errors.email || invite.errors.role}</p>
                        </form>
                    )}
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle>Account profiles</CardTitle>
                    <CardDescription>
                        Independent account identities grouped by the reported Agent installation. Enrolled does not
                        mean connected.
                    </CardDescription>
                </CardHeader>
                <CardContent className="space-y-4">
                    {installations.length === 0 && (
                        <p className="text-sm text-muted-foreground">No account profiles enrolled.</p>
                    )}
                    {installations.map((installation) => (
                        <section key={installation} className="rounded-lg border p-4 space-y-3">
                            <div className="flex items-center gap-2">
                                <Monitor className="size-5" />
                                <div>
                                    <div className="font-medium">Reported installation</div>
                                    <div className="text-xs text-muted-foreground break-all">{installation}</div>
                                </div>
                            </div>
                            <div className="grid gap-3 sm:grid-cols-2">
                                {profiles
                                    .filter((profile) => profile.installation_id === installation)
                                    .map((profile) => (
                                        <div key={profile.id} className="border rounded-lg p-3 space-y-3">
                                            <div className="flex items-start gap-2">
                                                <UserRound className="size-5 shrink-0" />
                                                <div className="flex-1 min-w-0">
                                                    <div className="font-medium break-words">
                                                        {profile.display_name}
                                                    </div>
                                                    <div className="text-xs text-muted-foreground">
                                                        {profile.account_name}
                                                        {profile.own_profile ? ' (you)' : ''}
                                                    </div>
                                                </div>
                                                <Badge variant="secondary">
                                                    {profile.revoked ? 'Revoked' : 'Enrolled'}
                                                </Badge>
                                            </div>
                                            {verified && (profile.own_profile || canManage) && !profile.revoked && (
                                                <Button
                                                    size="sm"
                                                    variant="outline"
                                                    className="text-destructive border-destructive/30"
                                                    onClick={() => {
                                                        if (
                                                            window.confirm(
                                                                'Revoke only this account profile? Other profiles on the installation will remain enrolled.',
                                                            )
                                                        )
                                                            router.post(base + '/profiles/' + profile.id + '/revoke');
                                                    }}
                                                >
                                                    Revoke profile
                                                </Button>
                                            )}
                                        </div>
                                    ))}
                            </div>
                        </section>
                    ))}
                    {verified ? (
                        <form
                            className="space-y-3 border-t pt-4"
                            onSubmit={(e) => {
                                e.preventDefault();
                                profileForm.post(base + '/profiles/approve', { onSuccess: () => profileForm.reset() });
                            }}
                        >
                            <div className="flex items-center gap-2 font-medium">
                                <ShieldCheck className="size-5" />
                                Approve your account profile
                            </div>
                            <p className="text-xs text-muted-foreground">
                                Compare the full key fingerprint with your local Agent. This approves only your
                                signed-in account; Agent transport is not yet available.
                            </p>
                            <div className="space-y-2">
                                <Label htmlFor="profile-code">Pairing code</Label>
                                <Input
                                    id="profile-code"
                                    required
                                    minLength={24}
                                    maxLength={24}
                                    autoComplete="off"
                                    value={profileForm.data.code}
                                    onChange={(e) => profileForm.setData('code', e.target.value)}
                                />
                                <p className="text-xs text-destructive">{profileForm.errors.code}</p>
                            </div>
                            <div className="space-y-2">
                                <Label htmlFor="profile-fingerprint">Public key fingerprint</Label>
                                <Input
                                    id="profile-fingerprint"
                                    required
                                    minLength={64}
                                    maxLength={64}
                                    autoComplete="off"
                                    value={profileForm.data.fingerprint}
                                    onChange={(e) => profileForm.setData('fingerprint', e.target.value)}
                                />
                                <p className="text-xs text-destructive">{profileForm.errors.fingerprint}</p>
                            </div>
                            <Button type="submit" disabled={profileForm.processing}>Approve my profile</Button>
                        </form>
                    ) : (
                        <Link href="/verify-email" className="text-sm underline">
                            Verify your email to enroll a profile
                        </Link>
                    )}
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle>Legacy devices</CardTitle>
                    <CardDescription>
                        Registered device identities; network connectivity is not enabled yet.
                    </CardDescription>
                </CardHeader>
                <CardContent className="space-y-3">
                    {legacyDevices.length === 0 && (
                        <p className="text-sm text-muted-foreground">No devices registered.</p>
                    )}
                    {legacyDevices.map((device) => (
                        <div key={device.id} className="flex gap-3 items-center border rounded-lg p-3">
                            <Monitor className="size-6" />
                            <div className="flex-1 min-w-0">
                                <div className="font-medium">{device.display_name}</div>
                                <p className="text-xs break-all text-muted-foreground">{device.fingerprint}</p>
                            </div>
                            <Badge variant="secondary">{device.revoked ? 'Revoked' : 'Enrolled'}</Badge>
                            {canManage && !device.revoked && (
                                <Button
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
                </CardContent>
            </Card>
            {canManage ? (
                <Card>
                    <CardHeader>
                        <CardTitle>Approve device pairing</CardTitle>
                        <CardDescription>
                            Compare the complete public key fingerprint with the device before approving. Agent
                            transport is not yet available.
                        </CardDescription>
                    </CardHeader>
                    <CardContent>
                        <form
                            className="space-y-4"
                            onSubmit={(e) => {
                                e.preventDefault();
                                form.post(base + '/pairing/approve', { onSuccess: () => form.reset() });
                            }}
                        >
                            <div className="space-y-2">
                                <Label htmlFor="code">Pairing code</Label>
                                <Input
                                    id="code"
                                    required
                                    maxLength={24}
                                    minLength={24}
                                    autoComplete="off"
                                    value={form.data.code}
                                    onChange={(e) => form.setData('code', e.target.value)}
                                />
                                <p className="text-destructive text-sm">{form.errors.code}</p>
                            </div>
                            <div className="space-y-2">
                                <Label htmlFor="fingerprint">Public key fingerprint</Label>
                                <Input
                                    id="fingerprint"
                                    required
                                    maxLength={64}
                                    minLength={64}
                                    autoComplete="off"
                                    value={form.data.fingerprint}
                                    onChange={(e) => form.setData('fingerprint', e.target.value)}
                                />
                                <p className="text-destructive text-sm">{form.errors.fingerprint}</p>
                            </div>
                            <Button type="submit" disabled={form.processing}>Approve pairing</Button>
                        </form>
                    </CardContent>
                </Card>
            ) : (
                <p className="text-sm text-muted-foreground">
                    Verified organization owners and admins can manage devices.{' '}
                    <Link className="underline" href="/verify-email">
                        Check email verification
                    </Link>
                </p>
            )}
        </main>
    );
}
