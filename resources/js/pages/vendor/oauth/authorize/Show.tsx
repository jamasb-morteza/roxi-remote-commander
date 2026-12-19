import { Head, router, useForm, usePage } from '@inertiajs/react';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';

type Consent = {
    authorization: string;
    client: { name: string };
    redirect_host: string;
    scopes: { name: string; label: string; checked: boolean; available: boolean }[];
    approve: string;
    deny: string;
};
type Organization = { organization_name: string; organization_id: string };

export default function Show({ consent }: { consent: Consent }) {
    const { localMcpOrganization, localMcpOrganizations = [] } = usePage<{
        localMcpOrganization: Organization | null;
        localMcpOrganizations?: Organization[];
    }>().props;
    const authorizedOrgs =
        localMcpOrganizations.length > 0
            ? localMcpOrganizations
            : localMcpOrganization
              ? [localMcpOrganization]
              : [];
    const form = useForm({
        authorization: consent.authorization,
        scopes: consent.scopes.filter(s => s.checked && s.available).map(s => s.name),
    });
    return <main className="min-h-screen flex items-center justify-center bg-muted/40 p-6">
        <Head title="Authorize MCP client" />
        <Card className="w-full max-w-lg">
            <CardHeader>
                <CardTitle>Authorize {consent.client.name}</CardTitle>
                <CardDescription>Allow this registered MCP client to act on your Roxi account.</CardDescription>
            </CardHeader>
            <CardContent>
                <form className="space-y-5" onSubmit={e => { e.preventDefault(); form.post(consent.approve); }}>
                    <div className="space-y-1 text-sm">
                        <p>
                            {authorizedOrgs.length > 1 ? 'Organizations' : 'Organization'}:{' '}
                            <strong>
                                {authorizedOrgs.length > 0
                                    ? authorizedOrgs.map(o => o.organization_name).join(', ')
                                    : 'Unavailable'}
                            </strong>
                        </p>
                        <p className="break-all">Return to: {consent.redirect_host}</p>
                        <p className="text-muted-foreground">Existing project grants and explicit Runner approval still apply. File creation and editing require the separate write permission. The separate process permission allows requesting a fixed workspace probe, JSON manifest check or isolated executable with exact locally approved image and arguments, continuing an approved hold probe, or stopping an approved job.</p>
                    </div>
                    {consent.scopes.map(s => <label key={s.name} className="flex items-start gap-2 text-sm">
                        <input type="checkbox" checked={form.data.scopes.includes(s.name)} disabled={!s.available}
                            onChange={e => form.setData('scopes', e.target.checked ? [...form.data.scopes, s.name] : form.data.scopes.filter(v => v !== s.name))} />
                        <span>{s.label}{!s.available && ' (unavailable)'}</span>
                    </label>)}
                    {Object.entries(form.errors).map(([field, error]) => <p role="alert" key={field} className="text-sm text-destructive">{error}</p>)}
                    <Button
                        type="submit"
                        className="w-full"
                        disabled={authorizedOrgs.length === 0 || !form.data.scopes.includes('projects.read') || form.processing}
                    >
                        {form.processing ? 'Authorizing…' : 'Allow selected access'}
                    </Button>
                    <Button className="w-full" type="button" variant="outline" disabled={form.processing} onClick={() => router.delete(consent.deny, { data: { authorization: consent.authorization } })}>Deny</Button>
                </form>
            </CardContent>
        </Card>
    </main>;
}
