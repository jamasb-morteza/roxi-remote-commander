import { Head, Link, useForm } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';

type Organization = { id: string; name: string; role: string };

export default function Connect({ organizations, accountEmail }: { organizations: Organization[]; accountEmail: string }) {
    const [link] = useState(() => {
        const fragment = new URLSearchParams(typeof window === 'undefined' ? '' : window.location.hash.slice(1));
        return { code: fragment.get('code') ?? '', fingerprint: fragment.get('fingerprint') ?? '' };
    });
    const form = useForm({ organization_id: '', ...link });
    const [confirmed, setConfirmed] = useState(false);
    const valid = /^[a-f0-9]{24}$/.test(link.code) && /^[a-f0-9]{64}$/.test(link.fingerprint);
    useEffect(() => {
        if (window.location.hash) window.history.replaceState(window.history.state, '', window.location.pathname);
    }, []);
    return <main className="min-h-screen flex items-center justify-center bg-muted/40 p-6">
        <Head title="Connect device" />
        <Card className="w-full max-w-lg">
            <CardHeader>
                <CardTitle>Connect a Roxi agent</CardTitle>
                <CardDescription>Signed in as {accountEmail}. Approve only a device you are currently enrolling.</CardDescription>
            </CardHeader>
            <CardContent className="space-y-4">
                {!valid ? <p role="alert">Open the authorization link printed by your agent. If you just signed in, open it again.</p> :
                    <form className="space-y-4" onSubmit={e => {
                        e.preventDefault();
                        if (confirmed && form.data.organization_id && !form.processing) form.post('/connect');
                    }}>
                        <div><p className="text-sm font-medium">Pairing code</p><code className="break-all">{link.code}</code></div>
                        <div><p className="text-sm font-medium">Device fingerprint (compare with terminal)</p><code className="break-all text-xs">{link.fingerprint}</code></div>
                        <label className="block space-y-2">
                            <span>Organization</span>
                            <select required value={form.data.organization_id} onChange={e => { form.setData('organization_id', e.target.value); setConfirmed(false); }} className="w-full rounded-md border bg-background p-2">
                                <option value="">Select organization</option>
                                {organizations.map(org => <option key={org.id} value={org.id}>{org.name} ({org.role})</option>)}
                            </select>
                        </label>
                        {!organizations.length && <p>Create an organization in your dashboard first.</p>}
                        <label className="flex items-start gap-2 text-sm">
                            <input type="checkbox" checked={confirmed} onChange={e => setConfirmed(e.target.checked)} />
                            <span>I compared the fingerprint with my terminal and authorize this device for my selected organization.</span>
                        </label>
                        {Object.entries(form.errors).map(([field, error]) => <p key={field} role="alert" className="text-sm text-destructive">{error}</p>)}
                        <Button type="submit" disabled={!confirmed || !form.data.organization_id || form.processing} className="w-full">{form.processing ? 'Approving…' : 'Approve device'}</Button>
                    </form>}
                <Link href="/dashboard" className="text-sm underline">Return to dashboard</Link>
            </CardContent>
        </Card>
    </main>;
}
