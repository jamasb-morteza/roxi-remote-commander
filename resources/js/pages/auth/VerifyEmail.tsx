import { Head, Link, router } from '@inertiajs/react';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle, CardDescription } from '@/components/ui/card';
export default function VerifyEmail({ email, status }: { email: string; status?: string }) {
    return (
        <main className="min-h-screen flex items-center justify-center bg-muted/40 p-6">
            <Head title="Verify email" />
            <Card className="max-w-md w-full">
                <CardHeader>
                    <CardTitle>Verify your email</CardTitle>
                    <CardDescription>
                        Verify {email} before managing devices. Request a signed link to your inbox.
                    </CardDescription>
                </CardHeader>
                <CardContent className="space-y-4">
                    {status && (
                        <p role="status" className="text-sm">
                            {status}
                        </p>
                    )}
                    <Button onClick={() => router.post('/verify-email')}>Request verification link</Button>
                    <p>
                        <Link className="underline text-sm" href="/dashboard">
                            Return to organizations
                        </Link>
                    </p>
                </CardContent>
            </Card>
        </main>
    );
}
