import { Head, Link, router } from '@inertiajs/react';
import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
type Connection = { id: number; client: string; scopes: { name: string; label: string | null }[]; expires_at: string; disconnect: string };
export default function Index({ connections }: { connections: Connection[] }) {
    const [confirm, setConfirm] = useState<number | null>(null);
    return <main className="mx-auto max-w-2xl p-6 space-y-4">
        <Head title="Connected MCP clients" />
        <h1 className="text-xl font-semibold">Connected MCP clients</h1>
        {!connections.length && <p>No connected clients.</p>}
        {connections.map(c => <Card key={c.id}><CardHeader><CardTitle>{c.client}</CardTitle></CardHeader>
            <CardContent className="space-y-3">
                <p className="text-sm">{c.scopes.map(s => s.label ?? s.name).join(' · ')}</p>
                <p className="text-sm text-muted-foreground">Expires: {c.expires_at}</p>
                {confirm === c.id ? <div className="flex gap-2"><Button variant="destructive" onClick={() => router.delete(c.disconnect, { onFinish: () => setConfirm(null) })}>Confirm disconnect</Button><Button variant="outline" onClick={() => setConfirm(null)}>Cancel</Button></div> : <Button variant="outline" onClick={() => setConfirm(c.id)}>Disconnect</Button>}
            </CardContent></Card>)}
        <Link href="/dashboard" className="underline">Return to dashboard</Link>
    </main>;
}
