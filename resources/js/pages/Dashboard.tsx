import { Head, Link, router, useForm } from '@inertiajs/react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Card, CardContent, CardHeader, CardTitle, CardDescription } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Building2, ShieldCheck } from 'lucide-react';

type Organization = { id: string; name: string; role: string };
export default function Dashboard({
    user,
    organizations,
    invitations,
    localAuth,
    status,
}: {
    user: { name: string; email: string; email_verified_at: string | null };
    organizations: Organization[];
    localAuth?: boolean;
    status?: string;
    invitations: { id: string; organization_name: string; role: string }[];
}) {
    const form = useForm({ name: '' });
    return (
        <div className="min-h-screen bg-background">
            <Head title="Organizations" />
            <header className="border-b">
                <div className="mx-auto max-w-5xl flex items-center justify-between p-5">
                    <div className="flex items-center gap-2 font-semibold">
                        <ShieldCheck className="size-5" />
                        Roxi Remote Commander
                    </div>
                    <Button variant="outline" onClick={() => router.post('/logout')}>
                        Sign out
                    </Button>
                </div>
            </header>
            <main className="mx-auto max-w-5xl p-6 space-y-6">
                <div>
                    <h1 className="text-2xl font-semibold">Organizations</h1>
                    <p className="text-muted-foreground text-sm">Welcome, {user.name}. Manage your workspaces.</p>
                </div>
                {status && <p role="status" className="rounded-lg border p-4 text-sm">{status}</p>}
                {invitations.length > 0 && (
                    <Card>
                        <CardHeader>
                            <CardTitle>Invitations</CardTitle>
                            <CardDescription>Accept an invitation to join a workspace.</CardDescription>
                        </CardHeader>
                        <CardContent className="space-y-3">
                            {invitations.map((invite) => (
                                <div
                                    key={invite.id}
                                    className="flex justify-between items-center border rounded-lg p-3"
                                >
                                    <div>
                                        {invite.organization_name}
                                        <p className="text-sm text-muted-foreground">{invite.role}</p>
                                    </div>
                                    <Button onClick={() => router.post('/invitations/' + invite.id + '/accept')}>
                                        Accept
                                    </Button>
                                </div>
                            ))}
                        </CardContent>
                    </Card>
                )}
                {!user.email_verified_at && (
                    <div className="rounded-lg border p-4 text-sm">
                        {localAuth ? "Your account is pending administrator verification. Contact your administrator to activate workspace access." : "Verify your email before managing devices or memberships."}{' '}
                        <Link className="underline" href="/verify-email">
                            {localAuth ? "Verification details" : "Request verification"}
                        </Link>
                    </div>
                )}
                <Card>
                    <CardHeader>
                        <CardTitle>Create organization</CardTitle>
                        <CardDescription>Start a new isolated workspace.</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <form
                            className="flex flex-wrap gap-2"
                            onSubmit={(e) => {
                                e.preventDefault();
                                form.post('/organizations', { onSuccess: () => form.reset() });
                            }}
                        >
                            <Input
                                className="max-w-sm"
                                aria-label="Organization name"
                                placeholder="Organization name"
                                required
                                maxLength={120}
                                value={form.data.name}
                                onChange={(e) => form.setData('name', e.target.value)}
                            />
                            <Button type="submit" disabled={form.processing || !user.email_verified_at}>Create</Button>
                        </form>
                        <p className="text-sm text-destructive">{form.errors.name}</p>
                    </CardContent>
                </Card>
                <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
                    {organizations.map((org) => (
                        <Link key={org.id} href={'/organizations/' + org.id}>
                            <Card className="hover:border-primary transition-colors">
                                <CardHeader>
                                    <Building2 className="size-6 mb-2" />
                                    <CardTitle>{org.name}</CardTitle>
                                    <CardDescription>
                                        <Badge variant="secondary">{org.role}</Badge>
                                    </CardDescription>
                                </CardHeader>
                            </Card>
                        </Link>
                    ))}
                </div>
                {organizations.length === 0 && <p className="text-sm text-muted-foreground">No organizations yet.</p>}
            </main>
        </div>
    );
}
