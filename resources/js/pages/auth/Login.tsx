import { Head, Link, useForm } from '@inertiajs/react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Card, CardContent, CardHeader, CardTitle, CardDescription } from '@/components/ui/card';
import { ShieldCheck } from 'lucide-react';

export default function Login({ registrationOpen }: { registrationOpen: boolean }) {
    const form = useForm({ email: '', password: '' });
    return (
        <main className="min-h-screen flex items-center justify-center bg-muted/40 p-6">
            <Head title="Sign in" />
            <Card className="w-full max-w-sm">
                <CardHeader>
                    <ShieldCheck className="size-8 text-primary mb-2" />
                    <CardTitle>Roxi Remote Commander</CardTitle>
                    <CardDescription>Sign in to your workspace.</CardDescription>
                </CardHeader>
                <CardContent>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            form.post('/login', { onFinish: () => form.reset('password') });
                        }}
                    >
                        <div className="space-y-2">
                            <Label htmlFor="email">Email</Label>
                            <Input
                                id="email"
                                type="email"
                                autoComplete="email"
                                required
                                value={form.data.email}
                                onChange={(e) => form.setData('email', e.target.value)}
                            />
                            <p className="text-sm text-destructive">{form.errors.email}</p>
                        </div>
                        <div className="space-y-2">
                            <Label htmlFor="password">Password</Label>
                            <Input
                                id="password"
                                type="password"
                                autoComplete="current-password"
                                required
                                value={form.data.password}
                                onChange={(e) => form.setData('password', e.target.value)}
                            />
                            <p className="text-sm text-destructive">{form.errors.password}</p>
                        </div>
                        <Button className="w-full" disabled={form.processing}>
                            Sign in
                        </Button>
                    </form>
                    {registrationOpen && <p className="mt-4 text-sm text-muted-foreground">
                        New here?{' '}
                        <Link href="/register" className="underline text-foreground">
                            Create account
                        </Link>
                    </p>}
                </CardContent>
            </Card>
        </main>
    );
}
