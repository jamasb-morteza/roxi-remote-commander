import { Head, Link } from '@inertiajs/react';
export default function Error() {
    return <main className="mx-auto max-w-lg p-8 space-y-4">
        <Head title="Authorization unavailable" />
        <h1 className="text-xl font-semibold">Authorization unavailable</h1>
        <p>This client request cannot be approved. Return to your MCP client and start a new connection.</p>
        <Link href="/dashboard" className="underline">Return to dashboard</Link>
    </main>;
}
