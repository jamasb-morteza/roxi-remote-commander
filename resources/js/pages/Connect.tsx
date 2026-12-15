import { Head, Link, useForm } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import { AlertTriangle, ChevronDown, Laptop, ShieldCheck } from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Label } from '@/components/ui/label';
import { cn } from '@/lib/utils';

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
    const [detailsOpen, setDetailsOpen] = useState(false);
    const managed = link.csr_digest !== '';
    const valid =
        (!link.reapprove || managed) &&
        /^[a-f0-9]{24}$/.test(link.code) &&
        /^[a-f0-9]{64}$/.test(link.fingerprint) &&
        (!managed || /^[a-f0-9]{64}$/.test(link.csr_digest));

    const shortCode = link.fingerprint ? `${link.fingerprint.slice(0, 6)} … ${link.fingerprint.slice(-6)}` : '';

    useEffect(() => {
        if (window.location.hash) window.history.replaceState(window.history.state, '', window.location.pathname);
    }, []);

    return (
        <AppShell
            breadcrumbs={[{ label: 'Organizations', href: '/dashboard' }, { label: 'Connect computer' }]}
            maxWidth="max-w-xl"
        >
            <Head title="Connect computer" />
            <Card>
                <CardHeader>
                    <div className="mb-2 flex size-10 items-center justify-center rounded-lg bg-primary/10 text-primary">
                        <Laptop className="size-5" />
                    </div>
                    <CardTitle>
                        {link.reapprove ? 'Re-approve computer certificate' : 'Connect this computer?'}
                    </CardTitle>
                    <CardDescription>
                        Signed in as <strong>{accountEmail}</strong>. Approving lets this computer securely connect to
                        your organization.
                    </CardDescription>
                </CardHeader>

                <CardContent className="space-y-5">
                    {link.reapprove && (
                        <Alert>
                            <ShieldCheck className="size-4" />
                            <AlertTitle>Certificate re-approval</AlertTitle>
                            <AlertDescription>
                                Only the original account can re-approve this expired certificate request. No new
                                device will be created.
                            </AlertDescription>
                        </Alert>
                    )}

                    {!valid ? (
                        <Alert className="border-amber-200 bg-amber-50/70 text-amber-950 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
                            <AlertTriangle className="size-4 text-amber-600" />
                            <AlertTitle>Link incomplete</AlertTitle>
                            <AlertDescription>
                                Open the full link printed in your computer&apos;s terminal. If you just signed in,
                                click that link again.
                            </AlertDescription>
                        </Alert>
                    ) : (
                        <form
                            className="space-y-5"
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
                            {/* Easy-to-scan verification summary */}
                            <div className="rounded-xl border bg-muted/30 p-4 space-y-3">
                                <div className="flex items-center justify-between gap-2">
                                    <span className="text-xs font-medium text-muted-foreground">
                                        Security code (check terminal)
                                    </span>
                                    <code className="rounded-md border bg-background px-2.5 py-1 font-mono text-sm font-semibold tracking-wider">
                                        {shortCode}
                                    </code>
                                </div>

                                <Collapsible open={detailsOpen} onOpenChange={setDetailsOpen}>
                                    <CollapsibleTrigger className="inline-flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground transition-colors">
                                        <span>Show full cryptographic details</span>
                                        <ChevronDown
                                            className={cn(
                                                'size-3.5 transition-transform',
                                                detailsOpen && 'rotate-180',
                                            )}
                                        />
                                    </CollapsibleTrigger>
                                    <CollapsibleContent>
                                        <div className="mt-3 space-y-2.5 border-t pt-3">
                                            <div>
                                                <p className="text-[11px] font-medium text-muted-foreground">
                                                    Pairing code
                                                </p>
                                                <code className="break-all font-mono text-xs">{link.code}</code>
                                            </div>
                                            <div>
                                                <p className="text-[11px] font-medium text-muted-foreground">
                                                    Device fingerprint (SHA-256)
                                                </p>
                                                <code className="break-all font-mono text-xs">{link.fingerprint}</code>
                                            </div>
                                            {managed && (
                                                <div>
                                                    <p className="text-[11px] font-medium text-muted-foreground">
                                                        Certificate request (SHA-256)
                                                    </p>
                                                    <code className="break-all font-mono text-xs">
                                                        {link.csr_digest}
                                                    </code>
                                                </div>
                                            )}
                                        </div>
                                    </CollapsibleContent>
                                </Collapsible>
                            </div>

                            <div className="space-y-1.5">
                                <Label htmlFor="connect-org">Organization</Label>
                                <select
                                    id="connect-org"
                                    required
                                    value={form.data.organization_id}
                                    onChange={(e) => {
                                        form.setData('organization_id', e.target.value);
                                        setConfirmed(false);
                                    }}
                                    className="h-10 w-full rounded-md border border-input bg-background px-3 text-sm"
                                >
                                    <option value="">Choose an organization…</option>
                                    {organizations.map((org) => (
                                        <option key={org.id} value={org.id}>
                                            {org.name} ({org.role})
                                        </option>
                                    ))}
                                </select>
                                {!organizations.length && (
                                    <p className="text-xs text-muted-foreground">
                                        Create an organization on your dashboard first.
                                    </p>
                                )}
                            </div>

                            <label className="flex items-start gap-3 rounded-lg border p-3.5 text-sm cursor-pointer hover:bg-muted/30 transition-colors">
                                <Checkbox
                                    className="mt-0.5"
                                    checked={confirmed}
                                    onCheckedChange={(checked) => setConfirmed(checked === true)}
                                />
                                <span className="leading-snug">
                                    I started this connection on my computer and confirm the security code matches.
                                </span>
                            </label>

                            {Object.entries(form.errors).map(([field, error]) => (
                                <p key={field} role="alert" className="text-sm text-destructive">
                                    {error}
                                </p>
                            ))}

                            <Button
                                type="submit"
                                size="lg"
                                disabled={!confirmed || !form.data.organization_id || form.processing}
                                className="w-full"
                            >
                                <ShieldCheck className="size-4" />
                                {form.processing
                                    ? 'Approving…'
                                    : link.reapprove
                                      ? 'Re-approve certificate'
                                      : 'Approve & connect computer'}
                            </Button>
                        </form>
                    )}

                    <div className="pt-1 text-center">
                        <Link
                            href="/dashboard"
                            className="text-xs text-muted-foreground hover:text-foreground underline underline-offset-4"
                        >
                            Cancel and return to organizations
                        </Link>
                    </div>
                </CardContent>
            </Card>
        </AppShell>
    );
}
