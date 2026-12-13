import { Head, Link } from '@inertiajs/react';
import { ArrowLeft, Monitor, Terminal } from 'lucide-react';
import { AppShell } from '@/components/AppShell';
import { CopyButton } from '@/components/CopyButton';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { cn } from '@/lib/utils';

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
    const jobsHref = '/organizations/' + organizationId + '/projects/' + projectId + '/jobs';
    const output = receipt.stdout || receipt.stderr || 'No output';
    const ok = receipt.exit_code === 0 && receipt.state === 'succeeded';

    return (
        <AppShell
            breadcrumbs={[
                { label: 'Organizations', href: '/dashboard' },
                { label: 'Organization', href: '/organizations/' + organizationId },
                { label: 'Project', href: '/organizations/' + organizationId + '/projects/' + projectId },
                { label: 'Job requests', href: jobsHref },
                { label: 'Result' },
            ]}
            title="Job result"
            subtitle={`Job ${jobId} · Exit code ${receipt.exit_code}`}
            badges={
                <Badge
                    variant="secondary"
                    className={cn(
                        ok
                            ? 'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300'
                            : 'bg-destructive/15 text-destructive',
                    )}
                >
                    {receipt.state}
                </Badge>
            }
            actions={
                <Link href={jobsHref}>
                    <Button size="sm" variant="outline" className="gap-1.5">
                        <ArrowLeft className="size-4" />
                        Back to jobs
                    </Button>
                </Link>
            }
        >
            <Head title="Job result" />

            {projectTarget && (
                <Card>
                    <CardContent className="flex flex-wrap items-center justify-between gap-3 py-4 text-sm">
                        <div className="flex items-center gap-2.5">
                            <Monitor className="size-4 text-muted-foreground" />
                            <span className="font-medium">
                                {projectTarget.alias ?? projectTarget.display_name}
                            </span>
                            <Badge variant="secondary">{projectTarget.machine_role ?? 'unclassified'}</Badge>
                            <Badge variant="secondary">{projectTarget.environment ?? 'unconfigured'}</Badge>
                        </div>
                        <span className="font-mono text-xs text-muted-foreground break-all">
                            {projectTarget.workspace.workspace_name} · {projectTarget.workspace.requested_root}
                        </span>
                    </CardContent>
                </Card>
            )}

            <Card>
                <CardHeader className="pb-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                        <div>
                            <CardTitle className="flex items-center gap-2 text-base">
                                <Terminal className="size-4 text-primary" />
                                Output
                            </CardTitle>
                            <CardDescription>
                                Device-reported bounded receipt shown as plain text.
                            </CardDescription>
                        </div>
                        <CopyButton value={output} label="Copy output" />
                    </div>
                </CardHeader>
                <CardContent className="space-y-3">
                    {receipt.truncated && (
                        <p className="rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-300">
                            Output exceeded the display limit and was truncated.
                        </p>
                    )}
                    <pre className="max-h-[65vh] overflow-auto whitespace-pre-wrap break-all rounded-lg border bg-muted/40 p-4 font-mono text-xs leading-relaxed">
                        {output}
                    </pre>
                </CardContent>
            </Card>
        </AppShell>
    );
}
