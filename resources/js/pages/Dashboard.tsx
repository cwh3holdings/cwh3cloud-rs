import { Link, router } from '@inertiajs/react';
import { RotateCw } from 'lucide-react';
import { useEffect } from 'react';

import { AppLayout } from '@/components/layouts';
import { Alert, AlertDescription } from '@/components/ui/alert';
import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { cn } from '@/lib/utils';

type Site = {
    name: string;
    repository: string;
    branch: string;
    domain: string;
    response_ms: number | null;
    live_commit: string | null;
    deployed_at: string | null;
    auto_deploy: boolean;
};

type Usage = { used_bytes: number; total_bytes: number };

type Server = {
    uptime_seconds: number | null;
    restart_required: boolean;
    services: { name: string; running: boolean }[];
    memory: Usage | null;
    disk: Usage | null;
    load: number | null;
};

const REFRESH_MS = 60_000;

function StatusBadge({ good, children }: { good: boolean; children: string }) {
    return (
        <Badge
            variant="outline"
            className={cn('border-transparent', good ? 'bg-emerald-100 text-emerald-800' : 'bg-red-100 text-red-800')}
        >
            {children}
        </Badge>
    );
}

function timeAgo(iso: string): string {
    const seconds = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000);
    const steps: [number, string][] = [
        [60 * 60 * 24 * 7, 'week'],
        [60 * 60 * 24, 'day'],
        [60 * 60, 'hour'],
        [60, 'minute'],
    ];
    for (const [size, unit] of steps) {
        const count = Math.floor(seconds / size);
        if (count >= 1) {
            return `${count} ${unit}${count === 1 ? '' : 's'} ago`;
        }
    }
    return 'just now';
}

function duration(seconds: number): string {
    const days = Math.floor(seconds / 86_400);
    const weeks = Math.floor(days / 7);
    if (weeks > 0) {
        const rest = days % 7;
        return `${weeks} week${weeks === 1 ? '' : 's'}${rest ? ` ${rest} day${rest === 1 ? '' : 's'}` : ''}`;
    }
    if (days > 0) {
        return `${days} day${days === 1 ? '' : 's'}`;
    }
    const hours = Math.floor(seconds / 3600);
    if (hours > 0) {
        return `${hours} hour${hours === 1 ? '' : 's'}`;
    }
    return `${Math.max(1, Math.floor(seconds / 60))} minutes`;
}

function gigabytes(bytes: number): string {
    return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
}

function UsageCard({ title, usage }: { title: string; usage: Usage | null }) {
    const percent = usage ? Math.round((usage.used_bytes / usage.total_bytes) * 100) : null;

    return (
        <Card size="sm">
            <CardHeader>
                <CardTitle>{title}</CardTitle>
                {percent !== null && (
                    <CardAction>
                        <StatusBadge good={percent < 90}>{`${percent}%`}</StatusBadge>
                    </CardAction>
                )}
            </CardHeader>
            <CardContent className="space-y-2 text-sm text-muted-foreground">
                {usage && percent !== null ? (
                    <>
                        <div className="h-2 overflow-hidden rounded-full bg-muted">
                            <div className="h-full bg-primary" style={{ width: `${percent}%` }} />
                        </div>
                        <p>
                            {gigabytes(usage.used_bytes)} of {gigabytes(usage.total_bytes)} used
                        </p>
                    </>
                ) : (
                    <p>Not available</p>
                )}
            </CardContent>
        </Card>
    );
}

function SiteCard({ site }: { site: Site }) {
    const isUp = site.response_ms !== null;

    return (
        <Card>
            <CardHeader>
                <CardTitle>
                    <Link href={`/sites/${site.name}`} className="hover:underline">
                        {site.name}
                    </Link>
                </CardTitle>
                <CardDescription>
                    {site.repository} · {site.branch}
                </CardDescription>
                <CardAction>
                    <StatusBadge good={isUp}>{isUp ? 'Up' : 'Down'}</StatusBadge>
                </CardAction>
            </CardHeader>
            <CardContent className="space-y-4 text-sm">
                <div className="flex items-center gap-2">
                    <span className={cn('size-2 rounded-full', isUp ? 'bg-emerald-500' : 'bg-red-500')} />
                    <a
                        href={`https://${site.domain}`}
                        target="_blank"
                        rel="noreferrer"
                        className="font-medium hover:underline"
                    >
                        {site.domain}
                    </a>
                    {isUp && <span className="ml-auto text-muted-foreground">{site.response_ms} ms</span>}
                </div>
                <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1">
                    <dt className="text-muted-foreground">Live</dt>
                    <dd>
                        {site.live_commit ? (
                            <>
                                <code className="text-xs">{site.live_commit.slice(0, 7)}</code>
                                {site.deployed_at && (
                                    <span className="text-muted-foreground"> · {timeAgo(site.deployed_at)}</span>
                                )}
                            </>
                        ) : (
                            <span className="text-muted-foreground">Not deployed yet</span>
                        )}
                    </dd>
                    <dt className="text-muted-foreground">Auto-deploy</dt>
                    <dd>{site.auto_deploy ? 'On' : 'Off'}</dd>
                </dl>
            </CardContent>
        </Card>
    );
}

function RestartButton() {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant="outline" size="sm">
                    <RotateCw />
                    Restart
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>Restart the Shared Server?</AlertDialogTitle>
                    <AlertDialogDescription>
                        It restarts in one minute. Every Site and the Console are down for a minute or two while it
                        comes back.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction onClick={() => router.post('/server/restart')}>Restart</AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

export default function Dashboard({ sites, server }: { sites: Site[]; server: Server }) {
    useEffect(() => {
        const timer = window.setInterval(() => router.reload({ only: ['sites', 'server'] }), REFRESH_MS);
        return () => window.clearInterval(timer);
    }, []);

    return (
        <AppLayout
            title="Dashboard"
            description="How your Sites and the Shared Server are doing. Refreshes every minute."
        >
            <section className="space-y-4">
                <div className="flex items-center">
                    <h2 className="text-lg font-medium">Sites</h2>
                    <Button asChild variant="link" className="ml-auto">
                        <Link href="/sites/create">Create a Site</Link>
                    </Button>
                </div>
                {sites.length === 0 ? (
                    <Card>
                        <CardContent className="text-muted-foreground">
                            No Sites yet. Create one to get started.
                        </CardContent>
                    </Card>
                ) : (
                    <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
                        {sites.map((site) => (
                            <SiteCard key={site.name} site={site} />
                        ))}
                    </div>
                )}
            </section>

            <section className="space-y-4">
                <div className="flex items-center gap-4">
                    <h2 className="text-lg font-medium">Shared Server</h2>
                    <div className="ml-auto flex items-center gap-4 text-sm text-muted-foreground">
                        {server.uptime_seconds !== null && <span>Up for {duration(server.uptime_seconds)}</span>}
                        <RestartButton />
                    </div>
                </div>
                {server.restart_required && (
                    <Alert className="border-amber-300 bg-amber-50 text-amber-900">
                        <RotateCw />
                        <AlertDescription className="text-amber-900">
                            Ubuntu installed updates that take effect once the Shared Server restarts.
                        </AlertDescription>
                    </Alert>
                )}
                <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
                    {server.services.map((service) => (
                        <Card key={service.name} size="sm">
                            <CardHeader>
                                <CardTitle>{service.name}</CardTitle>
                                <CardAction>
                                    <StatusBadge good={service.running}>
                                        {service.running ? 'Running' : 'Stopped'}
                                    </StatusBadge>
                                </CardAction>
                            </CardHeader>
                        </Card>
                    ))}
                    <UsageCard title="Memory" usage={server.memory} />
                    <UsageCard title="Disk" usage={server.disk} />
                    <Card size="sm">
                        <CardHeader>
                            <CardTitle>Load</CardTitle>
                        </CardHeader>
                        <CardContent className="text-sm text-muted-foreground">
                            {server.load !== null ? `${server.load.toFixed(2)} (1-minute average)` : 'Not available'}
                        </CardContent>
                    </Card>
                </div>
            </section>
        </AppLayout>
    );
}
