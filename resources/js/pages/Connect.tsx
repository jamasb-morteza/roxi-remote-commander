import { Head, Link, useForm } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import { ShieldCheck } from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';

type Organization = { id: string; name: string; role: string };

export default function Connect({
    organizations,
    accountEmail,
}: {
    organizations: Organization[];
    accountEmail: string;
}) {
    const [link] = useState(() => {
        const fragment = new URLSearchParams(typeof window === 'undefined' ? '' : window.location.hash.slice(1));
        return {
            code: fragment.get('code') ?? '',
            fingerprint: fragment.get('fingerprint') ?? '',
            csr_digest: fragment.get('csr_digest') ?? '',
            reapprove: fragment.get('reapprove') === '1',
        };
    });

    const form = useForm({
        organization_id: organizations.length === 1 ? organizations[0].id : '',
        code: link.code,
        fingerprint: link.fingerprint,
        csr_digest: link.csr_digest,
    });

    const [confirmed, setConfirmed] = useState(false);
    const managed = link.csr_digest !== '';
    const valid =
        (!link.reapprove || managed) &&
        /^[a-f0-9]{24}$/.test(link.code) &&
        /^[a-f0-9]{64}$/.test(link.fingerprint) &&
        (!managed || /^[a-f0-9]{64}$/.test(link.csr_digest));

    useEffect(() => {
        if (window.location.hash) window.history.replaceState(window.history.state, '', window.location.pathname);
    }, []);

    return (
        <AppShell
            breadcrumbs={[{ label: 'Organizations', href: '/dashboard' }, { label: 'Connect device' }]}
            maxWidth="max-w-2xl"
        >
            <Head title="Connect device" />
            <Card>
                <CardHeader>
                    <CardTitle className="flex items-center gap-2">
                        <ShieldCheck className="size-5 text-primary" />
                        {link.reapprove ? 'Reapprove initial device certificate' : 'Connect a Roxi agent'}
                    </CardTitle>
                    <CardDescription>
                        Signed in as <strong>{accountEmail}</strong>. Verify the fingerprint matches your terminal
                        before approving.
                    </CardDescription>
                </CardHeader>
                <CardContent className="space-y-4">
                    {link.reapprove && (
                        <p className="rounded-lg border bg-muted/40 p-3 text-xs text-muted-foreground">
                            Only the original approving account can reapprove the exact expired, never-issued CSR. This
                            does not create a new device or authorize another certificate.
                        </p>
                    )}

                    {!valid ? (
                        <div
                            role="alert"
                            className="rounded-lg border border-amber-200 bg-amber-50 p-4 text-sm text-amber-950 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200"
                        >
                            Open the full authorization URL printed by your agent. If you just signed in, reopen the
                            link from your terminal.
                        </div>
                    ) : (
                        <form
                            className="space-y-4"
                            onSubmit={(e) => {
                                e.preventDefault();
                                if (confirmed && form.data.organization_id && !form.processing)
                                    form.post(
                                        link.reapprove
                                            ? '/connect/managed/reapprove'
                                            : managed
                                              ? '/connect/managed'
                                              : '/connect',
                                    );
                            }}
                        >
                            <div className="space-y-3 rounded-lg border bg-muted/30 p-3.5">
                                <div>
                                    <p className="text-xs font-medium text-muted-foreground">Pairing code</p>
                                    <code className="break-all font-mono text-xs">{link.code}</code>
                                </div>
                                <div>
                                    <p className="text-xs font-medium text-muted-foreground">
                                        Device fingerprint (compare with terminal)
                                    </p>
                                    <code className="break-all font-mono text-xs">{link.fingerprint}</code>
                                </div>
                                {managed && (
                                    <div>
                                        <p className="text-xs font-medium text-muted-foreground">
                                            Initial certificate request SHA-256
                                        </p>
                                        <code className="break-all font-mono text-xs">{link.csr_digest}</code>
                                    </div>
                                )}
                            </div>

                            <label className="block space-y-1.5">
                                <span className="text-sm font-medium">Organization</span>
                                <select
                                    required
                                    value={form.data.organization_id}
                                    onChange={(e) => {
                                        form.setData('organization_id', e.target.value);
                                        setConfirmed(false);
                                    }}
                                    className="h-9 w-full rounded-md border bg-background px-3 text-sm"
                                >
                                    <option value="">Select organization…</option>
                                    {organizations.map((org) => (
                                        <option key={org.id} value={org.id}>
                                            {org.name} ({org.role})
                                        </option>
                                    ))}
                                </select>
                            </label>

                            {!organizations.length && (
                                <p className="text-sm text-muted-foreground">
                                    Create an organization in your dashboard first.
                                </p>
                            )}

                            <label className="flex items-start gap-2.5 rounded-lg border p-3 text-sm cursor-pointer hover:bg-muted/30">
                                <input
                                    type="checkbox"
                                    className="mt-1"
                                    checked={confirmed}
                                    onChange={(e) => setConfirmed(e.target.checked)}
                                />
                                <span>
                                    I compared the displayed fingerprint{managed ? ' and CSR digest' : ''} with my
                                    terminal and authorize this device{managed ? ' and its initial certificate' : ''}{' '}
                                    for the selected organization.
                                </span>
                            </label>

                            {Object.entries(form.errors).map(([field, error]) => (
                                <p key={field} role="alert" className="text-sm text-destructive">
                                    {error}
                                </p>
                            ))}

                            <Button
                                type="submit"
                                disabled={!confirmed || !form.data.organization_id || form.processing}
                                className="w-full"
                            >
                                {form.processing
                                    ? 'Approving…'
                                    : link.reapprove
                                      ? 'Reapprove certificate'
                                      : 'Approve device'}
                            </Button>
                        </form>
                    )}

                    <div className="pt-2">
                        <Link href="/dashboard" className="text-sm text-muted-foreground underline underline-offset-4">
                            Return to organizations
                        </Link>
                    </div>
                </CardContent>
            </Card>
        </AppShell>
    );
}
