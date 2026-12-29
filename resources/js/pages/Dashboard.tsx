import { Link, router, usePage } from '@inertiajs/react';
import { ArrowUpCircle, BellOff, BellRing, CheckCircle2, FolderGit2, Loader2, RotateCw, XCircle } from 'lucide-react';
import { useEffect, useState } from 'react';

import { Callout } from '@/components/callout';
import { CopyBlock } from '@/components/copy-block';
import { AppLayout } from '@/components/layouts';
import { RestartServerButton } from '@/components/restart-server-button';
import { Heading, SectionHeader, Text, TextLink, linkedPanel, panel } from '@/components/typography';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { duration, shortSha, timeAgo, timeFromNow } from '@/lib/time';
import { type DomainProgress, DomainStatusList } from '@/components/domain-status';
import { useDomainProgress } from '@/hooks/use-domain-progress';
import { useServerUpdating } from '@/components/server-update';
import { type Services, servicesBadge } from '@/components/site-services';
import type { SharedProps } from '@/types/shared';

type Site = {
    name: string;
    repository: string;
    branch: string;
    domains: DomainProgress[];
    setup_status: 'queued' | 'running' | 'succeeded' | 'failed' | null;
    live_commit: string | null;
    deployed_at: string | null;
    auto_deploy: boolean;
    offline_at: string | null;
    maintenance_at: string | null;
    services: Services;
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
    nightly_backup: Backup;
};

type Backup = {
    state: 'succeeded' | 'failed' | 'skipped' | 'running' | 'never' | 'unknown';
    last_run: string | null;
    next_run: string | null;
};

const BACKUP_BADGES: Record<Backup['state'], [variant: 'green' | 'red' | 'amber' | 'blue' | 'zinc', label: string]> = {
    succeeded: ['green', 'Succeeded'],
    failed: ['red', 'Failed'],
    skipped: ['amber', 'Skipped'],
    running: ['blue', 'Running'],
    never: ['zinc', 'Not run yet'],
    unknown: ['zinc', 'Result unknown'],
};

type ServerUpdates = {
    /** Whether the server's setup matches this Console Build, or null when it isn't recorded. */
    scripts_up_to_date: boolean | null;
    /** How the last server update went. */
    last_run: 'running' | 'succeeded' | 'failed' | 'interrupted' | null;
    /** The Ubuntu updates waiting, or null where apt can't be asked. */
    ubuntu: { total: number; security: number } | null;
    ubuntu_running: boolean;
    /** The daily check for new releases of the tools installed outside apt, or null before it runs. */
    tools: {
        tools: {
            name: string;
            label: string;
            newest: string | null;
            has_update: boolean;
        }[];
        updates: number;
    } | null;
};

type BadgeVariant = 'green' | 'red' | 'amber' | 'blue' | 'zinc';

/** One badge for every kind of update, as PHP's Console words it. "Up to date" only when the server's scripts are current and no update is waiting. */
function serverUpdatesBadge(updates: ServerUpdates, serverUpdating: boolean): [BadgeVariant, string] {
    const waiting = (updates.ubuntu?.total ?? 0) + (updates.tools?.updates ?? 0);
    const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

    if (serverUpdating || updates.last_run === 'running' || updates.ubuntu_running) {
        return ['blue', 'Updating'];
    }
    if (updates.last_run === 'failed') {
        return ['red', 'Last update failed'];
    }
    if (updates.scripts_up_to_date === false) {
        return ['amber', 'Scripts out of date'];
    }
    if (updates.ubuntu && updates.ubuntu.security > 0) {
        return ['amber', plural(updates.ubuntu.security, 'security update', 'security updates')];
    }
    if (waiting > 0) {
        return ['zinc', plural(waiting, 'update waiting', 'updates waiting')];
    }
    if (updates.scripts_up_to_date === true && updates.ubuntu) {
        return ['green', 'Up to date'];
    }
    return ['zinc', 'Not recorded'];
}

function ServerUpdatesCard({ updates }: { updates: ServerUpdates }) {
    const [variant, label] = serverUpdatesBadge(updates, useServerUpdating());
    const { ubuntu, tools } = updates;
    const withUpdates = tools?.tools.filter((tool) => tool.has_update) ?? [];

    return (
        <div className={cn(linkedPanel, 'relative space-y-2')}>
            <div className="flex items-center justify-between gap-2">
                <Heading>
                    <Link href="/server/updates" className="after:absolute after:inset-0">
                        Server updates
                    </Link>
                </Heading>
                <Badge variant={variant}>{label}</Badge>
            </div>
            <Text>
                Ubuntu:{' '}
                {ubuntu === null
                    ? 'not checked yet'
                    : ubuntu.total === 0
                      ? 'up to date'
                      : `${ubuntu.total} ${ubuntu.total === 1 ? 'update' : 'updates'}, ${ubuntu.security} security`}
            </Text>
            {tools && (
                <Text>
                    {withUpdates.length > 0
                        ? withUpdates.map((tool) => `${tool.label} ${tool.newest} available`).join(', ')
                        : `${tools.tools.map((tool) => tool.label).join(' and ')}: up to date`}
                </Text>
            )}
            <Text>
                Server scripts:{' '}
                {updates.scripts_up_to_date === null
                    ? 'not recorded'
                    : updates.scripts_up_to_date
                      ? 'up to date'
                      : 'out of date'}
            </Text>
        </div>
    );
}

function ServerPackagesCard({ installed }: { installed: string[] | null }) {
    return (
        <div className={cn(linkedPanel, 'relative space-y-2')}>
            <Heading>
                <Link href="/server/packages" className="after:absolute after:inset-0">
                    Server packages
                </Link>
            </Heading>
            <Text>
                {installed === null
                    ? 'Packages can be added on the Shared Server only.'
                    : installed.length === 0
                      ? 'None installed'
                      : `Installed: ${installed.join(', ')}`}
            </Text>
        </div>
    );
}

const REFRESH_MS = 60_000;

/** How often the Dashboard asks how a Console update is going while it runs. */
const UPDATE_CHECK_MS = 3_000;

type UpdateStatus = 'queued' | 'running' | 'succeeded' | 'failed';

type ConsoleProgress = {
    status: UpdateStatus;
    build: string | null;
    started_at: string | null;
    finished_at: string | null;
};

/** Where this browser remembers the finished Console update it has already shown. */
const SEEN_UPDATE_KEY = 'console-update-seen';

const isActive = (status: UpdateStatus | undefined) => status === 'queued' || status === 'running';

/** A newer Console Build than the live one, and whether the Console would install it by itself. */
type ConsoleUpdate = { build: string; auto_deploy: boolean; branch: string };

/**
 * Update now, and how the update goes, in one card on the Dashboard. While the update runs it asks
 * the Console every few seconds with a plain request, which can fail quietly while the Console
 * restarts, then reloads the card once the update has finished.
 */
function ConsoleUpdateCard({ update, progress }: { update: ConsoleUpdate | null; progress: ConsoleProgress | null }) {
    const [isStarting, setIsStarting] = useState(false);
    const active = isStarting || isActive(progress?.status);

    // A finished update is shown on the first Dashboard load after it and while you watch it
    // finish, not again on later loads, and it can be dismissed. Remembered in this browser.
    const finishedKey =
        progress?.status === 'succeeded' ? `${progress.build ?? ''}@${progress.finished_at ?? ''}` : null;
    const [seenBeforeThisLoad] = useState(() =>
        typeof window === 'undefined' ? null : window.localStorage.getItem(SEEN_UPDATE_KEY),
    );
    const [dismissed, setDismissed] = useState<string | null>(null);
    useEffect(() => {
        if (finishedKey) {
            window.localStorage.setItem(SEEN_UPDATE_KEY, finishedKey);
        }
    }, [finishedKey]);

    useEffect(() => {
        if (!isActive(progress?.status)) {
            return;
        }
        const timer = window.setInterval(() => {
            fetch('/console/update', { headers: { accept: 'application/json' } })
                .then((response) => (response.ok ? response.json() : null))
                .then((answer: { status: UpdateStatus | null } | null) => {
                    if (answer && !isActive(answer.status ?? undefined)) {
                        router.reload({
                            only: ['console_progress', 'console_update', 'sites'],
                        });
                    }
                })
                .catch(() => undefined);
        }, UPDATE_CHECK_MS);
        return () => window.clearInterval(timer);
    }, [progress?.status]);

    if (active) {
        const build = progress?.build ?? update?.build;
        return (
            <Callout
                icon={<Loader2 className="animate-spin" />}
                heading={build ? `Updating the Console to ${build}…` : 'Updating the Console…'}
            >
                {progress?.status === 'running' && progress.started_at
                    ? `Started ${timeAgo(progress.started_at)}. `
                    : 'Waiting for the queue worker to start it. '}
                The Console restarts on the new Build, so this page may stop answering for a few seconds. It switches
                back by itself if the new Build doesn’t come up.
            </Callout>
        );
    }

    const autoDeployNote = update?.auto_deploy && (
        <p>
            Auto-deploy is on, so the Console installs each new Build from {update.branch} by itself after a push.
            Update now installs this one right away.
        </p>
    );

    const updateButton = update && (
        <div className="flex flex-wrap items-center gap-3 pt-1">
            <Button
                size="sm"
                onClick={() =>
                    router.post(
                        '/console/update',
                        {},
                        {
                            preserveScroll: true,
                            onStart: () => setIsStarting(true),
                            onFinish: () => setIsStarting(false),
                        },
                    )
                }
            >
                Update now
            </Button>
            <span>The Console restarts on the new Build, and switches back by itself if it doesn’t come up.</span>
        </div>
    );

    if (progress?.status === 'failed') {
        return (
            <Callout
                variant="destructive"
                icon={<XCircle />}
                heading={`The Console update${progress.build ? ` to ${progress.build}` : ''} failed, so it stayed on its current Build.`}
            >
                <TextLink href="/sites/console">See the Deployment log</TextLink>
                {updateButton}
            </Callout>
        );
    }

    if (update) {
        return (
            <Callout icon={<ArrowUpCircle />} heading={`A newer Console Build is ready: ${update.build}`}>
                {autoDeployNote}
                {updateButton}
            </Callout>
        );
    }

    if (progress?.status === 'succeeded' && finishedKey !== seenBeforeThisLoad && finishedKey !== dismissed) {
        return (
            <Callout
                variant="success"
                icon={<CheckCircle2 />}
                heading={`The Console is updated${progress.build ? ` to ${progress.build}` : ''}.`}
                onDismiss={() => setDismissed(finishedKey)}
            >
                {progress.finished_at && `Finished ${timeAgo(progress.finished_at)}.`}
            </Callout>
        );
    }

    return null;
}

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

function BackupCard({ backup }: { backup: Backup }) {
    const [variant, label] = BACKUP_BADGES[backup.state];

    return (
        <div className={cn(panel, 'space-y-2')}>
            <div className="flex items-center justify-between gap-2">
                <Heading>Database backups</Heading>
                <Badge variant={variant}>{label}</Badge>
            </div>
            <Text>
                {backup.last_run ? `Last run ${timeAgo(backup.last_run)}` : "Nightly backup of every Site's database"}
            </Text>
            {backup.next_run && <Text>Next run {timeFromNow(backup.next_run)}</Text>}
            {backup.state === 'unknown' && backup.last_run && (
                <Text className="text-xs">
                    It ran before the server last restarted, and its result wasn't kept. The next run will show it.
                </Text>
            )}
        </div>
    );
}

function ServerLogin({ command, siteNames }: { command: string | null; siteNames: string[] }) {
    return (
        <section className="space-y-4">
            <SectionHeader title="Log into the Shared Server" />
            <Text>For the few jobs the Console can&apos;t do, such as running a command that asks questions.</Text>
            <div className={cn(panel, 'max-w-2xl space-y-4')}>
                {command ? (
                    <div className="space-y-2">
                        <Heading>On your computer, in a terminal</Heading>
                        <Text>
                            On Windows, use the WSL (Ubuntu) terminal, not AWS CloudShell. The command expects the
                            server&apos;s SSH key at the path after -i; if yours is elsewhere, set SHARED_SERVER_SSH_KEY
                            on the Console&apos;s <TextLink href="/sites/console/environment">Environment</TextLink>{' '}
                            page. The prompt ends in ubuntu@…:~$ once you are on the server.
                        </Text>
                        <CopyBlock text={command} />
                    </div>
                ) : (
                    <Text>
                        The Shared Server&apos;s IP address is unknown, so the login command can&apos;t be shown. Set
                        SHARED_SERVER_IP on the Console&apos;s{' '}
                        <TextLink href="/sites/console/environment">Environment</TextLink> page.
                    </Text>
                )}
                <Text>
                    If port 22 is blocked, open the server in the{' '}
                    <TextLink href="https://lightsail.aws.amazon.com/" target="_blank">
                        Lightsail console
                    </TextLink>{' '}
                    and use Connect using SSH instead.
                </Text>
                {siteNames.length > 0 && (
                    <div className="space-y-2">
                        <Heading>Then, on the server, to work as a Site</Heading>
                        <Text>
                            A Site&apos;s Linux user has no login shell, so su doesn&apos;t work. This opens a shell as
                            the Site&apos;s user in its live Deployment, where ./app (php artisan on a PHP Site) runs
                            the Site&apos;s commands and they can ask questions. Type exit to go back to ubuntu.
                        </Text>
                        {siteNames.map((name) => (
                            <CopyBlock key={name} text={`sudo -u ${name} -H bash -c 'cd ~/current && exec bash'`} />
                        ))}
                    </div>
                )}
            </div>
        </section>
    );
}

/** One badge that sums up the Site: still being set up, its app not running, down, partly down or up. */
function summary(
    site: Site,
    domains: DomainProgress[],
    serverUpdating: boolean,
): [variant: 'red' | 'blue' | 'zinc' | 'amber' | 'green', label: string] {
    if (site.offline_at) {
        return ['zinc', 'Offline'];
    }
    if (site.setup_status === 'failed') {
        return ['red', 'Setup failed'];
    }
    if (site.setup_status === 'queued' || site.setup_status === 'running') {
        return ['blue', 'Setting up'];
    }
    const servicesProblem = servicesBadge(site.services, serverUpdating);
    if (servicesProblem && servicesProblem[0] === 'red') {
        return servicesProblem;
    }
    if (site.maintenance_at) {
        return ['amber', 'Maintenance'];
    }
    if (domains.length === 0) {
        return ['zinc', 'No Domains known'];
    }
    const has = (tone: DomainProgress['tone']) => domains.some((domain) => domain.tone === tone);
    if (!has('ok')) {
        if (has('error')) {
            return ['red', 'Down'];
        }
        return has('progress') ? ['blue', 'Coming up'] : ['amber', 'Waiting for you'];
    }
    if (servicesProblem) {
        return servicesProblem;
    }
    if (has('error')) {
        return ['amber', 'Partly down'];
    }
    if (has('attention')) {
        return ['amber', 'A Domain needs you'];
    }
    return ['green', 'Up'];
}

function SiteCard({ site }: { site: Site }) {
    const domains = useDomainProgress(site.name, site.domains);
    const [variant, label] = summary(site, domains, useServerUpdating());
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
                <Badge variant={variant}>{label}</Badge>
            </div>

            <DomainStatusList domains={domains} linkClassName="relative z-10" />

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

/** A problem the alert checks found and that isn't over yet. */
type OpenAlert = { title: string; detail: string; path: string; since: number };

function OpenAlerts({ alerts }: { alerts: OpenAlert[] }) {
    if (alerts.length === 0) {
        return null;
    }

    return (
        <Callout
            variant="destructive"
            icon={<BellRing />}
            heading={alerts.length === 1 ? '1 open alert' : `${alerts.length} open alerts`}
        >
            <ul className="space-y-2">
                {alerts.map((alert) => (
                    <li key={alert.title}>
                        <TextLink href={alert.path}>{alert.title}</TextLink>
                        {` · started ${timeAgo(new Date(alert.since * 1000).toISOString())}. ${alert.detail}`}
                    </li>
                ))}
            </ul>
        </Callout>
    );
}

export default function Dashboard({
    sites,
    alerts,
    server,
    server_updates,
    server_packages,
    login_command,
    github_is_configured,
    console_update,
    console_progress,
}: {
    sites: Site[];
    alerts: OpenAlert[];
    server: Server;
    server_updates: ServerUpdates;
    /** The optional Server Packages that are installed, or null where they can't be listed. */
    server_packages: string[] | null;
    login_command: string | null;
    github_is_configured: boolean;
    /** A newer Console Build than the live one, if GitHub has one. */
    console_update: ConsoleUpdate | null;
    /** The Console's newest update, while it runs and for a few minutes after. */
    console_progress: ConsoleProgress | null;
}) {
    useEffect(() => {
        const timer = window.setInterval(
            () =>
                router.reload({
                    only: ['sites', 'alerts', 'server', 'server_updates', 'server_packages'],
                }),
            REFRESH_MS,
        );
        return () => window.clearInterval(timer);
    }, []);

    const { alert_status } = usePage<SharedProps>().props;
    const cpuPercent = server.load !== null && server.cpus ? Math.round((server.load / server.cpus) * 100) : null;

    return (
        <AppLayout
            title="Dashboard"
            description="How CWH3 Cloud's Sites and the Shared Server are doing. Refreshes every minute."
        >
            <div className="flex flex-col gap-10">
                {alert_status?.is_failing && (
                    <Callout variant="destructive" icon={<BellOff />} heading="Alerts can't reach you">
                        They are on, but the Console can&apos;t email them.{' '}
                        <TextLink href="/alerts/settings">Fix it in Alert settings</TextLink>
                    </Callout>
                )}
                <OpenAlerts alerts={alerts} />

                <ConsoleUpdateCard update={console_update} progress={console_progress} />

                {!github_is_configured && (
                    <Callout
                        variant="warning"
                        icon={<FolderGit2 />}
                        heading="The GitHub App isn't set up yet, so no Site can be deployed."
                    >
                        <TextLink href="/server/github">Set up the GitHub App</TextLink>
                    </Callout>
                )}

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
                            <Link
                                href="/server/github"
                                className="text-sm font-medium text-zinc-800 underline decoration-zinc-800/20 underline-offset-[6px] hover:decoration-current dark:text-white dark:decoration-white/20"
                            >
                                GitHub App
                            </Link>
                            <RestartServerButton />
                        </div>
                    </SectionHeader>

                    {server.restart_required && (
                        <Callout
                            variant="warning"
                            icon={<RotateCw />}
                            heading="Ubuntu installed updates that take effect once the Shared Server restarts."
                        >
                            <TextLink href="/server/updates">See which packages need it</TextLink>
                        </Callout>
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
                        <BackupCard backup={server.nightly_backup} />
                        <ServerUpdatesCard updates={server_updates} />
                        <ServerPackagesCard installed={server_packages} />
                    </div>

                    <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3">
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

                <ServerLogin command={login_command} siteNames={sites.map((site) => site.name)} />
            </div>
        </AppLayout>
    );
}
