import { Head, Link, useForm } from '@inertiajs/react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Card, CardContent, CardHeader, CardTitle, CardDescription } from '@/components/ui/card';

export default function Register({ localAuth }: { localAuth?: boolean }) {
    const form = useForm({ name: '', email: '', password: '', password_confirmation: '' });
    return (
        <main className="min-h-screen flex items-center justify-center bg-muted/40 p-6">
            <Head title="Create account" />
            <Card className="w-full max-w-sm">
                <CardHeader>
                    <CardTitle>Create your Roxi account</CardTitle>
                    <CardDescription>{localAuth ? "Create an account. Your administrator will confirm your identity before workspace access." : "Start with your own organization."}</CardDescription>
                </CardHeader>
                <CardContent>
                    <form
                        className="space-y-4"
                        onSubmit={(e) => {
                            e.preventDefault();
                            form.post('/register', { onSuccess: () => form.reset('password', 'password_confirmation') });
                        }}
                    >
                        {(
                            [
                                { key: 'name', label: 'Name', type: 'text', auto: 'name' },
                                { key: 'email', label: 'Email', type: 'email', auto: 'email' },
                                { key: 'password', label: 'Password', type: 'password', auto: 'new-password' },
                                {
                                    key: 'password_confirmation',
                                    label: 'Confirm password',
                                    type: 'password',
                                    auto: 'new-password',
                                },
                            ] as const
                        ).map((f) => (
                            <div key={f.key} className="space-y-2">
                                <Label htmlFor={f.key}>{f.label}</Label>
                                <Input
                                    id={f.key}
                                    type={f.type}
                                    autoComplete={f.auto}
                                    required
                                    value={form.data[f.key]}
                                    onChange={(e) => form.setData(f.key, e.target.value)}
                                />
                                {form.errors[f.key] && <p role="alert" className="text-sm text-destructive">{form.errors[f.key]}</p>}
                            </div>
                        ))}
                        <Button type="submit" className="w-full" disabled={form.processing}>
                            {form.processing ? "Creating account…" : "Create account"}
                        </Button>
                    </form>
                    <p className="mt-4 text-sm text-muted-foreground">
                        Already registered?{' '}
                        <Link href="/login" className="underline text-foreground">
                            Sign in
                        </Link>
                    </p>
                </CardContent>
            </Card>
        </main>
    );
}
