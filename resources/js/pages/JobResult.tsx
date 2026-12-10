import { Head, Link } from '@inertiajs/react';
import { Card, CardHeader, CardTitle, CardDescription, CardContent } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
type Receipt = { state: string; exit_code: number; stdout: string; stderr: string; truncated: boolean };
export default function JobResult({
    organizationId,
    projectId,
    jobId,
    receipt,
    projectTarget,
}: {
    organizationId: string;
    projectId: string;
    jobId: string;
    receipt: Receipt;
    projectTarget: {
        alias: string | null;
        display_name: string;
        machine_role: string | null;
        environment: string | null;
        workspace: { workspace_name: string; requested_root: string };
    } | null;
}) {
    return (
        <main className="mx-auto max-w-5xl space-y-6 p-6">
            <Head title="Read job result" />
            <Link
                className="text-sm underline"
                href={'/organizations/' + organizationId + '/projects/' + projectId + '/jobs'}
            >
                Back to job requests
            </Link>
            <Card>
                <CardHeader>
                    <div className="flex items-center justify-between">
                        <CardTitle>Read job result</CardTitle>
                        <Badge variant="secondary">{receipt.state}</Badge>
                    </div>
                    <CardDescription className="break-all">
                        {jobId} · Exit {receipt.exit_code}
                    </CardDescription>
                </CardHeader>
                <CardContent className="space-y-3">
                    {projectTarget && (
                        <div className="rounded-md border p-3 text-sm">
                            <p>{projectTarget.alias ?? projectTarget.display_name} · {projectTarget.machine_role ?? 'unclassified'} · {projectTarget.environment ?? 'unconfigured'}</p>
                            <p className="text-muted-foreground break-all">{projectTarget.workspace.workspace_name} · {projectTarget.workspace.requested_root}</p>
                            <p className="text-xs text-muted-foreground">Resolved target at request admission</p>
                        </div>
                    )}
                    <p className="text-sm text-muted-foreground">
                        Device-reported bounded receipt. Contents are shown as plain text, never executed.
                    </p>
                    {receipt.truncated && <p className="text-sm text-destructive">Output was truncated.</p>}
                    <pre className="max-h-[65vh] overflow-auto whitespace-pre-wrap break-all rounded-md border bg-muted/40 p-4 text-sm">
                        {receipt.stdout || receipt.stderr || 'No output'}
                    </pre>
                </CardContent>
            </Card>
        </main>
    );
}
