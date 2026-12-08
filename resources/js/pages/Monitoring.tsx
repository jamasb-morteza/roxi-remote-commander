import { useState } from 'react';
import { Head, Link, router } from '@inertiajs/react';
import { Card, CardHeader, CardTitle, CardDescription, CardContent } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Activity, Monitor, RefreshCw, ShieldAlert } from 'lucide-react';

type Observation = {
    observed_at_ms: number;
    cpu_usage_usec: number | null;
    memory_current_bytes: number | null;
    memory_peak_bytes: number | null;
    swap_current_bytes: number | null;
    pids_current: number | null;
    io_read_bytes: number | null;
    io_write_bytes: number | null;
    oom_kills: number | null;
    disk_available_bytes: number | null;
    disk_total_bytes: number | null;
};
type Device = {
    device_id: string;
    display_name: string;
    account_name: string;
    online: boolean;
    revoked: boolean;
    last_seen: string | null;
    sample: string | null;
    sample_received_at: string | null;
};
type Rollup = {
    sample_count: number;
    max_memory_bytes: number | null;
    avg_memory_bytes: number | null;
    total_oom_kills: number | null;
    latest_observed_at_ms: number | null;
};
const bytes = (v: number | null | undefined) =>
    v == null
        ? 'Not available'
        : v >= 1073741824
          ? (v / 1073741824).toFixed(2) + ' GiB'
          : (v / 1048576).toFixed(2) + ' MiB';
const number = (v: number | null | undefined) => (v == null ? 'Not available' : v.toLocaleString());
const parse = (s: string | null): Observation | null => {
    try {
        return s ? JSON.parse(s) : null;
    } catch {
        return null;
    }
};
export default function Monitoring({
    organization,
    devices,
}: {
    organization: { id: string; name: string };
    devices: Device[];
}) {
    const [rollups, setRollups] = useState<Record<string, Rollup>>({});
    const [loadingRollup, setLoadingRollup] = useState<Record<string, boolean>>({});
    const [rollupError, setRollupError] = useState<Record<string, string>>({});

    const loadRollup = async (deviceId: string) => {
        setLoadingRollup((prev) => ({ ...prev, [deviceId]: true }));
        setRollupError((prev) => {
            const next = { ...prev };
            delete next[deviceId];
            return next;
        });
        try {
            const res = await fetch(`/organizations/${organization.id}/monitoring/${deviceId}/rollup`, {
                headers: { Accept: 'application/json' },
            });
            if (!res.ok) {
                throw new Error(`HTTP ${res.status}`);
            }
            const data: Rollup = await res.json();
            setRollups((prev) => ({ ...prev, [deviceId]: data }));
        } catch {
            setRollupError((prev) => ({ ...prev, [deviceId]: 'Unable to load 24h rollup' }));
        } finally {
            setLoadingRollup((prev) => ({ ...prev, [deviceId]: false }));
        }
    };

    return (
        <main className="mx-auto max-w-6xl p-6 space-y-6">
            <Head title="Resource monitoring" />
            <Link className="text-sm underline" href={'/organizations/' + organization.id}>
                Back to {organization.name}
            </Link>
            <div className="flex items-center justify-between gap-3">
                <div>
                    <h1 className="text-2xl font-semibold flex items-center gap-2">
                        <Activity className="size-6" />
                        Resource monitoring
                    </h1>
                    <p className="text-sm text-muted-foreground">
                        Authorized account profiles and measured session state
                    </p>
                </div>
                <Button variant="outline" onClick={() => router.reload()}>
                    <RefreshCw className="size-4" />
                    Refresh
                </Button>
            </div>
            <div className="grid gap-3 sm:grid-cols-3">
                {[
                    { label: 'Visible profiles (max 100)', value: devices.length },
                    { label: 'Valid sessions', value: devices.filter((d) => d.online).length },
                    { label: 'Profiles with a sample', value: devices.filter((d) => d.sample !== null).length },
                ].map((s) => (
                    <Card key={s.label}>
                        <CardHeader>
                            <CardDescription>{s.label}</CardDescription>
                            <CardTitle className="text-2xl">{s.value}</CardTitle>
                        </CardHeader>
                    </Card>
                ))}
            </div>
            <div className="flex gap-2 border rounded-lg p-4 text-sm">
                <ShieldAlert className="size-5 shrink-0" />
                <p>
                    Remote execution and production telemetry ingestion are disabled. Samples, when present, are
                    device-reported agent cgroup observations, not measured per-worker or per-project usage. Missing
                    data is never displayed as zero.
                </p>
            </div>
            {devices.length === 0 && <p className="text-sm text-muted-foreground">No visible enrolled profiles.</p>}
            {devices.map((d) => {
                const sample = parse(d.sample);
                return (
                    <Card key={d.device_id}>
                        <CardHeader>
                            <div className="flex justify-between items-center">
                                <CardTitle className="flex gap-2 items-center">
                                    <Monitor className="size-5" />
                                    {d.display_name}
                                </CardTitle>
                                <Badge variant="secondary">
                                    {d.revoked ? 'Revoked' : d.online ? 'Online' : 'Offline'}
                                </Badge>
                            </div>
                            <CardDescription>
                                {d.account_name} · Last heartbeat: {d.last_seen ?? 'Never'}
                            </CardDescription>
                        </CardHeader>
                        <CardContent className="space-y-3">
                            <div className="flex flex-wrap items-center justify-between gap-2">
                                <p className="text-xs text-muted-foreground">
                                    Last sample received: {d.sample_received_at ?? 'No sample received'}
                                </p>
                                <Button
                                    size="sm"
                                    variant="outline"
                                    disabled={Boolean(loadingRollup[d.device_id])}
                                    onClick={() => void loadRollup(d.device_id)}
                                >
                                    {loadingRollup[d.device_id] ? 'Loading 24h rollup...' : 'Load 24h rollup'}
                                </Button>
                            </div>
                            {rollupError[d.device_id] && (
                                <p className="text-xs text-destructive">{rollupError[d.device_id]}</p>
                            )}
                            {rollups[d.device_id] && (
                                <div className="grid gap-3 sm:grid-cols-4 rounded-md border bg-muted/30 p-3">
                                    <div>
                                        <p className="text-xs text-muted-foreground">24h samples</p>
                                        <p className="font-medium">{number(rollups[d.device_id].sample_count)}</p>
                                    </div>
                                    <div>
                                        <p className="text-xs text-muted-foreground">24h max RAM</p>
                                        <p className="font-medium">{bytes(rollups[d.device_id].max_memory_bytes)}</p>
                                    </div>
                                    <div>
                                        <p className="text-xs text-muted-foreground">24h avg RAM</p>
                                        <p className="font-medium">
                                            {bytes(
                                                rollups[d.device_id].avg_memory_bytes != null
                                                    ? Math.round(rollups[d.device_id].avg_memory_bytes!)
                                                    : null,
                                            )}
                                        </p>
                                    </div>
                                    <div>
                                        <p className="text-xs text-muted-foreground">24h OOM kills</p>
                                        <p className="font-medium">{number(rollups[d.device_id].total_oom_kills)}</p>
                                    </div>
                                </div>
                            )}
                            <div className="grid gap-3 sm:grid-cols-3">
                                {[
                                    { label: 'RAM', value: bytes(sample?.memory_current_bytes) },
                                    { label: 'Peak RAM', value: bytes(sample?.memory_peak_bytes) },
                                    { label: 'Swap', value: bytes(sample?.swap_current_bytes) },
                                    { label: 'CPU time (µs)', value: number(sample?.cpu_usage_usec) },
                                    { label: 'Processes', value: number(sample?.pids_current) },
                                    { label: 'OOM kills', value: number(sample?.oom_kills) },
                                    { label: 'Disk available', value: bytes(sample?.disk_available_bytes) },
                                    { label: 'Disk read total', value: bytes(sample?.io_read_bytes) },
                                    { label: 'Disk write total', value: bytes(sample?.io_write_bytes) },
                                ].map((v) => (
                                    <div className="border rounded-md p-3" key={v.label}>
                                        <p className="text-xs text-muted-foreground">{v.label}</p>
                                        <p className="font-medium">{v.value}</p>
                                    </div>
                                ))}
                            </div>
                        </CardContent>
                    </Card>
                );
            })}
        </main>
    );
}
