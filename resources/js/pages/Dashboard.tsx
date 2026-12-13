import { Link, router } from '@inertiajs/react';
import { RotateCw } from 'lucide-react';
import { useEffect } from 'react';

import { Callout } from '@/components/callout';
import { AppLayout } from '@/components/layouts';
import { Heading, SectionHeader, Text, TextLink, linkedPanel, panel } from '@/components/typography';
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
import { cn } from '@/lib/utils';
import { duration, shortSha, timeAgo } from '@/lib/time';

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
    services: { name: string; unit: string; running: boolean }[];
    memory: Usage | null;
    disk: Usage | null;
    load: number | null;
    cpus: number | null;
};

const REFRESH_MS = 60_000;

/** The services that have a page of their own. */
const SERVICE_PAGES: Record<string, string> = {
    caddy: '/server/caddy',
    'cwh3-console-worker': '/server/queue-worker',
    postgresql: '/server/postgres',
};

function bytes(value: number): string {
    const gigabytes = value / 1024 ** 3;
    return gigabytes >= 1 ? `${gigabytes.toFixed(1)} GB` : `${Math.round(value / 1024 ** 2)} MB`;
}

function UsageBar({ percent }: { percent: number }) {
    return (
        <div className="h-2 overflow-hidden rounded-full bg-zinc-200 dark:bg-zinc-700">
            <div
                className={cn(
                    'h-full rounded-full',
                    percent < 80 ? 'bg-green-500' : percent < 90 ? 'bg-amber-500' : 'bg-red-500',
                )}
                style={{ width: `${Math.min(percent, 100)}%` }}
            />
        </div>
    );
}

function ResourceCard({ label, usage, href }: { label: string; usage: Usage | null; href?: string }) {
    if (!usage) {
        return null;
    }
    const percent = Math.round((usage.used_bytes / usage.total_bytes) * 100);

    return (
        <div className={cn(href ? linkedPanel : panel, 'relative space-y-2')}>
            <div className="flex items-baseline justify-between gap-2">
                <Heading>
                    {href ? (
                        <Link href={href} className="after:absolute after:inset-0">
                            {label}
                        </Link>
                    ) : (
                        label
                    )}
                </Heading>
                <Text>{percent}%</Text>
            </div>
            <UsageBar percent={percent} />
            <Text>
                {bytes(usage.used_bytes)} of {bytes(usage.total_bytes)}
            </Text>
        </div>
    );
}

function SiteCard({ site }: { site: Site }) {
    const isUp = site.response_ms !== null;
    const sha = shortSha(site.live_commit);

    return (
        <div className={cn(linkedPanel, 'relative space-y-4')}>
            <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                    <Heading>
                        {/* The link covers the whole card, so clicking anywhere on it opens the Site. */}
                        <Link href={`/sites/${site.name}`} className="after:absolute after:inset-0">
                            {site.name}
                        </Link>
                    </Heading>
                    <Text className="truncate">
                        {site.repository} · {site.branch}
                    </Text>
                </div>
                <Badge variant={isUp ? 'green' : 'red'}>{isUp ? 'Up' : 'Down'}</Badge>
            </div>

            <ul className="space-y-1">
                <li className="flex items-center gap-2 text-sm">
                    <span className={cn('size-2 shrink-0 rounded-full', isUp ? 'bg-green-500' : 'bg-red-500')} />
                    <TextLink
                        href={`https://${site.domain}`}
                        target="_blank"
                        rel="noreferrer"
                        className="relative z-10 truncate"
                    >
                        {site.domain}
                    </TextLink>
                    <Text className="ms-auto shrink-0 text-xs">
                        {isUp ? `${site.response_ms} ms` : 'Not answering'}
                    </Text>
                </li>
            </ul>

            <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
                <dt className="text-zinc-500 dark:text-zinc-400">Live</dt>
                <dd className="min-w-0 text-zinc-500 dark:text-zinc-400">
                    {site.live_commit ? (
                        <>
                            {sha && <span className="font-mono text-xs text-zinc-800 dark:text-white">{sha}</span>}
                            {site.deployed_at && ` · ${timeAgo(site.deployed_at)}`}
                        </>
                    ) : (
                        'Nothing deployed yet'
                    )}
                </dd>
                <dt className="text-zinc-500 dark:text-zinc-400">Auto-deploy</dt>
                <dd>{site.auto_deploy ? 'On' : 'Off'}</dd>
            </dl>
        </div>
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
                        Every Site, and the Console, is offline until it is back up.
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

    const cpuPercent = server.load !== null && server.cpus ? Math.round((server.load / server.cpus) * 100) : null;

    return (
        <AppLayout
            title="Dashboard"
            description="How CWH3 Cloud's Sites and the Shared Server are doing. Refreshes every minute."
        >
            <div className="flex flex-col gap-10">
                <section className="space-y-4">
                    <SectionHeader title="Sites">
                        <Link
                            href="/sites/create"
                            className="text-sm font-medium text-zinc-800 underline decoration-zinc-800/20 underline-offset-[6px] hover:decoration-current dark:text-white dark:decoration-white/20"
                        >
                            Create a Site
                        </Link>
                    </SectionHeader>
                    {sites.length === 0 ? (
                        <Text>No Sites yet.</Text>
                    ) : (
                        <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
                            {sites.map((site) => (
                                <SiteCard key={site.name} site={site} />
                            ))}
                        </div>
                    )}
                </section>

                <section className="space-y-4">
                    <SectionHeader title="Shared Server">
                        <div className="flex flex-wrap items-center gap-3">
                            {server.uptime_seconds !== null && <Text>Up for {duration(server.uptime_seconds)}</Text>}
                            <RestartButton />
                        </div>
                    </SectionHeader>

                    {server.restart_required && (
                        <Callout
                            variant="warning"
                            icon={<RotateCw />}
                            heading="Ubuntu installed updates that take effect once the Shared Server restarts."
                        />
                    )}

                    <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3">
                        {server.services.map((service) => (
                            <div
                                key={service.unit}
                                className={cn(SERVICE_PAGES[service.unit] ? linkedPanel : panel, 'relative space-y-2')}
                            >
                                <div className="flex items-center justify-between gap-2">
                                    <Heading>
                                        {SERVICE_PAGES[service.unit] ? (
                                            <Link
                                                href={SERVICE_PAGES[service.unit]}
                                                className="after:absolute after:inset-0"
                                            >
                                                {service.name}
                                            </Link>
                                        ) : (
                                            service.name
                                        )}
                                    </Heading>
                                    <Badge variant={service.running ? 'green' : 'red'}>
                                        {service.running ? 'Running' : 'Stopped'}
                                    </Badge>
                                </div>
                                <Text>
                                    <span className="font-mono text-xs">{service.unit}</span>
                                </Text>
                            </div>
                        ))}
                    </div>

                    <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
                        <ResourceCard label="Memory" usage={server.memory} href="/server/memory" />
                        <ResourceCard label="Disk" usage={server.disk} />
                        {server.load !== null && (
                            <div className={cn(linkedPanel, 'relative space-y-2')}>
                                <div className="flex items-baseline justify-between gap-2">
                                    <Heading>
                                        <Link href="/server/cpu" className="after:absolute after:inset-0">
                                            CPU
                                        </Link>
                                    </Heading>
                                    {cpuPercent !== null && <Text>{cpuPercent}%</Text>}
                                </div>
                                {cpuPercent !== null && <UsageBar percent={cpuPercent} />}
                                <Text>
                                    Load {server.load.toFixed(2)}
                                    {server.cpus && ` on ${server.cpus} CPU${server.cpus === 1 ? '' : 's'}`}
                                </Text>
                            </div>
                        )}
                    </div>
                </section>
            </div>
        </AppLayout>
    );
}
