import { Head, Link, useForm } from '@inertiajs/react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Card, CardContent, CardHeader, CardTitle, CardDescription } from '@/components/ui/card';
import { useEffect, useRef, useState } from 'react';
import roxiIcon from '../../../images/roxicommander-icon-transparent.png';

type GoogleApi = {
    initialize(config: { client_id: string; nonce: string; callback: (result: { credential: string }) => void; auto_select: boolean }): void;
    renderButton(target: HTMLElement, options: { theme: string; size: string; text: string }): void;
    prompt(): void;
    cancel(): void;
};
type GoogleWindow = Window & { google?: { accounts: { id: GoogleApi } } };

function GoogleLogin({ clientId, nonce }: { clientId: string; nonce: string }) {
    const button = useRef<HTMLDivElement>(null);
    const [error, setError] = useState('');
    useEffect(() => {
        let active = true;
        let submitted = false;
        const initialize = () => {
            const api = (window as GoogleWindow).google?.accounts.id;
            if (!active || !api || !button.current) return;
            button.current.replaceChildren();
            api.initialize({
                client_id: clientId,
                nonce,
                auto_select: false,
                callback: async ({ credential }) => {
                    if (!active || submitted) return;
                    submitted = true;
                    try {
                        const csrf = document.cookie.split('; ').find((entry) => entry.startsWith('XSRF-TOKEN='))?.slice('XSRF-TOKEN='.length);
                        if (!csrf) throw new Error('Missing CSRF token');
                        const response = await fetch('/auth/google/credential', {
                            method: 'POST',
                            credentials: 'same-origin',
                            headers: { 'Content-Type': 'application/json', Accept: 'application/json', 'X-XSRF-TOKEN': decodeURIComponent(csrf) },
                            body: JSON.stringify({ credential }),
                        });
                        if (!response.ok) {
                            if (active) setError(response.status === 503
                                ? 'Google authentication is temporarily unavailable. Use your email and password if available.'
                                : 'Google sign-in was denied. Check your invitation and reload.');
                            return;
                        }
                        if (!(await response.json()).ok) throw new Error('Login denied');
                        window.location.assign('/dashboard');
                    } catch {
                        if (active) setError('Google sign-in failed. Check your invitation and reload to try again.');
                    }
                },
            });
            api.renderButton(button.current, { theme: 'outline', size: 'large', text: 'continue_with' });
            api.prompt();
        };
        const existing = document.querySelector<HTMLScriptElement>('script[data-roxi-google]');
        const script = existing ?? document.createElement('script');
        const failed = () => { if (active) setError('Google sign-in could not load. Reload to retry.'); };
        if ((window as GoogleWindow).google?.accounts.id) initialize();
        else {
            script.addEventListener('load', initialize);
            script.addEventListener('error', failed);
            if (!existing) {
                script.src = 'https://accounts.google.com/gsi/client';
                script.async = true;
                script.dataset.roxiGoogle = 'true';
                document.head.appendChild(script);
            }
        }
        return () => {
            active = false;
            script.removeEventListener('load', initialize);
            script.removeEventListener('error', failed);
            (window as GoogleWindow).google?.accounts.id.cancel();
        };
    }, [clientId, nonce]);
    return <div className="space-y-3">
        <div ref={button} className="flex justify-center" />
        {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
        {error && <Button variant="outline" onClick={() => window.location.reload()}>Retry</Button>}
    </div>;
}

export default function Login({ registrationOpen, googleOnly, googleClientId, googleNonce }: { registrationOpen: boolean; googleOnly: boolean; googleClientId?: string; googleNonce?: string }) {
    const form = useForm({ email: '', password: '' });
    return (
        <main className="roxi-shell-canvas min-h-screen flex items-center justify-center bg-background p-6">
            <Head title="Sign in" />
            <Card className="w-full max-w-sm">
                <CardHeader>
                    <img
                        src={roxiIcon}
                        alt="Roxi Remote Commander"
                        className="size-10 mb-2 object-contain"
                    />
                    <CardTitle>Roxi Remote Commander</CardTitle>
                    <CardDescription>Sign in to your workspace.</CardDescription>
                </CardHeader>
                <CardContent>
                    {googleOnly && !googleClientId && <p role="alert">Google sign-in is not configured. Contact your administrator.</p>}
                    {!googleOnly && <form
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
                        <Button type="submit" className="w-full" disabled={form.processing}>
                            {form.processing ? "Signing in…" : "Sign in"}
                        </Button>
                    </form>}
                    {googleClientId && googleNonce && <div className="mt-4 space-y-3">
                        {!googleOnly && <p className="text-center text-xs text-muted-foreground">Or continue with Google</p>}
                        <GoogleLogin clientId={googleClientId} nonce={googleNonce} />
                    </div>}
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
