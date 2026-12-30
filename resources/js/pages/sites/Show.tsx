import { Link, router, useForm } from '@inertiajs/react';
import { ChevronRight, RadioTower, Undo2 } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { Heading, Text, TextLink, linkedPanel, panel } from '@/components/typography';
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
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Switch } from '@/components/ui/switch';
import { shortSha, timeAgo } from '@/lib/time';
import { type DomainProgress, DomainStatusList } from '@/components/domain-status';
import { useDomainProgress } from '@/hooks/use-domain-progress';
import { useServerUpdating } from '@/components/server-update';
import { type Services, ServicesProblem, isDown, isWorkerDown } from '@/components/site-services';
import { formatBytes } from '@/lib/bytes';
import { cn } from '@/lib/utils';

type Site = {
    name: string;
    kind: 'rust' | 'php';
    repository: string;
    branch: string;
    domain: string;
    aliases: string[];
    redirect_domains: string[];
    port: number;
    live_release: string | null;
    live_commit: string | null;
    deployed_at: string | null;
    auto_deploy: boolean;
    offline_at: string | null;
    maintenance_at: string | null;
    moving_from: string | null;
    setup_status: Status | null;
    setup_output: string;
    storage_bucket: string | null;
    storage_status: Status | null;
    email_status: Status | null;
    email_domains: string[];
    cdn_status: Status | null;
    cdn_domain: string | null;
};

type Status = 'queued' | 'running' | 'succeeded' | 'failed';

type Deployment = {
    id: number;
    kind: 'deploy' | 'revert';
    trigger: 'manual' | 'push';
    status: Status;
    build_tag: string | null;
    commit: string | null;
    commit_message: string | null;
    release: string | null;
    output: string | null;
    created_at: string;
    finished_at: string | null;
    can_revert: boolean;
};

const STATUS_COLORS = {
    queued: 'zinc',
    running: 'blue',
    succeeded: 'green',
    failed: 'red',
} as const;

type ServiceRow = {
    label: string;
    color: 'green' | 'red' | 'blue' | 'amber' | 'zinc';
    state: string;
    detail: string;
    href?: string;
};

function statusLabel(status: Status): string {
    return status.charAt(0).toUpperCase() + status.slice(1);
}

function isFinished(deployment: Deployment): boolean {
    return deployment.status === 'succeeded' || deployment.status === 'failed';
}

function RevertButton({ site, deployment, disabled }: { site: Site; deployment: Deployment; disabled: boolean }) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant="outline" size="sm" disabled={disabled} onClick={(event) => event.stopPropagation()}>
                    Revert to this
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>
                        Make {shortSha(deployment.commit) ?? 'this Deployment'} live again?
                    </AlertDialogTitle>
                    <AlertDialogDescription>Database migrations are not undone.</AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction
                        onClick={() => router.post(`/sites/${site.name}/deployments/${deployment.id}/revert`)}
                    >
                        Revert
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

function isLiveDeployment(site: Site, deployment: Deployment): boolean {
    return deployment.release !== null && deployment.release === site.live_release;
}

function DeploymentEntry({
    site,
    deployment,
    isFirst,
    isBusy,
    canDeployAgain,
}: {
    site: Site;
    deployment: Deployment;
    isFirst: boolean;
    isBusy: boolean;
    /** Whether the live Deployment offers its Build again, because Deploy is off. */
    canDeployAgain: boolean;
}) {
    const isLive = isLiveDeployment(site, deployment);

    return (
        <details
            className={cn(
                'group rounded-xl border p-4',
                isLive ? 'border-green-500/60 dark:border-green-500/50' : 'border-zinc-200 dark:border-zinc-700',
            )}
            open={isFirst && (!isFinished(deployment) || deployment.status === 'failed')}
        >
            <summary className="flex cursor-pointer list-none flex-wrap items-center gap-3 [&::-webkit-details-marker]:hidden">
                <ChevronRight
                    aria-hidden
                    className="size-4 shrink-0 text-zinc-500 transition-transform group-open:rotate-90"
                />
                {isLive ? (
                    <Badge variant="green">
                        <RadioTower />
                        Live
                    </Badge>
                ) : (
                    <Badge variant={STATUS_COLORS[deployment.status]}>{statusLabel(deployment.status)}</Badge>
                )}
                <span className="font-mono text-sm">{shortSha(deployment.commit) ?? 'latest'}</span>
                {deployment.commit_message ? (
                    <Text className="truncate">{deployment.commit_message.split('\n')[0]}</Text>
                ) : (
                    deployment.build_tag && <Text className="truncate">{deployment.build_tag}</Text>
                )}
                <span className="ms-auto flex items-center gap-3">
                    <Text>
                        {deployment.trigger === 'push' ? 'Push' : 'Manual'} · {timeAgo(deployment.created_at)}
                    </Text>
                    {isLive && canDeployAgain && (
                        <Button
                            variant="outline"
                            size="sm"
                            disabled={isBusy}
                            onClick={(event) => {
                                event.stopPropagation();
                                router.post(`/sites/${site.name}/deployments`);
                            }}
                        >
                            Deploy again
                        </Button>
                    )}
                    {deployment.status === 'succeeded' &&
                        !isLive &&
                        (deployment.can_revert ? (
                            <RevertButton site={site} deployment={deployment} disabled={isBusy} />
                        ) : (
                            <Text className="text-xs">No longer on the server</Text>
                        ))}
                </span>
            </summary>
            <pre className="mt-4 max-h-96 overflow-auto rounded-lg bg-zinc-100 p-3 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                {deployment.output || 'Waiting for the queue worker…'}
            </pre>
        </details>
    );
}

function RevertEntry({ revert }: { revert: Deployment }) {
    // A Release's name ends with the commit it was built from.
    const sha = shortSha(revert.commit ?? revert.release?.split('-').pop() ?? null);

    return (
        <div className="flex flex-wrap items-center gap-3 rounded-xl border border-dashed border-zinc-200 px-4 py-3 dark:border-zinc-700">
            <Badge variant={STATUS_COLORS[revert.status]}>
                <Undo2 />
                Revert · {statusLabel(revert.status)}
            </Badge>
            <Text>
                {sha ? (
                    <>
                        Switched back to <span className="font-mono">{sha}</span>
                    </>
                ) : (
                    'Switched back to an earlier Deployment'
                )}
                {revert.status === 'failed' && revert.output && ` — ${revert.output}`}
            </Text>
            <Text className="ms-auto">{timeAgo(revert.created_at)}</Text>
        </div>
    );
}

/** How many Deployments each More adds. */
const MORE_DEPLOYMENTS = 5;

const DEPLOYMENT_PROPS = ['deployments', 'has_more_deployments', 'older_live_deployment'];

/** Points the Site at another repository, such as after it was renamed on GitHub. */
function RepositoryForm({ site, isBusy }: { site: Site; isBusy: boolean }) {
    const form = useForm<{ repository: string }>({ repository: site.repository });

    return (
        <form
            className="max-w-lg space-y-2"
            onSubmit={(event) => {
                event.preventDefault();
                form.put(`/sites/${site.name}/repository`, { preserveScroll: true });
            }}
        >
            <Label htmlFor="repository" className="font-medium">
                Repository
            </Label>
            <div className="flex gap-2">
                <Input
                    id="repository"
                    value={form.data.repository}
                    onChange={(event) => form.setData('repository', event.target.value)}
                    autoComplete="off"
                    aria-invalid={form.errors.repository ? true : undefined}
                    required
                />
                <Button
                    type="submit"
                    variant="outline"
                    disabled={form.processing || isBusy || form.data.repository.trim() === site.repository}
                >
                    Change
                </Button>
            </div>
            {form.errors.repository && <p className="text-sm text-destructive">{form.errors.repository}</p>}
            <Text className="text-xs">
                If you rename or move the repository on GitHub, enter its new owner/name here. The next Deployment uses
                its Builds, and the GitHub App must be able to read it.
            </Text>
        </form>
    );
}

function switchMaintenance(site: Site, action: 'on' | 'off', setSwitching: (switching: boolean) => void) {
    router.post(
        `/sites/${site.name}/maintenance`,
        { action },
        { preserveScroll: true, onStart: () => setSwitching(true), onFinish: () => setSwitching(false) },
    );
}

/** Says that the Site is in maintenance mode, with the way out at the top of the page. */
function MaintenanceNotice({ site, since }: { site: Site; since: string }) {
    const [switching, setSwitching] = useState(false);

    return (
        <Alert>
            <AlertTitle>This Site went into maintenance mode {timeAgo(since)}.</AlertTitle>
            <AlertDescription>
                <p>Visitors see a maintenance page, and queued jobs and scheduled tasks wait.</p>
                <Button
                    size="sm"
                    className="mt-2"
                    disabled={switching}
                    onClick={() => switchMaintenance(site, 'off', setSwitching)}
                >
                    Turn off maintenance mode
                </Button>
            </AlertDescription>
        </Alert>
    );
}

/** Shows visitors a maintenance page, in one click, and the Site again with another. */
function MaintenanceSwitch({ site }: { site: Site }) {
    const [switching, setSwitching] = useState(false);

    return (
        <div className="flex items-center gap-3">
            <Switch
                id="maintenance"
                checked={site.maintenance_at !== null}
                disabled={switching || (site.live_release === null && site.maintenance_at === null)}
                onCheckedChange={(on) => switchMaintenance(site, on ? 'on' : 'off', setSwitching)}
            />
            <div>
                <Label htmlFor="maintenance" className="font-medium">
                    Maintenance mode
                </Label>
                <Text className="text-xs">
                    Visitors see a maintenance page{site.kind === 'php' && ' (artisan down)'}. The app keeps running, so
                    you can still deploy and run commands. Queued jobs and scheduled tasks wait.
                </Text>
            </div>
        </div>
    );
}

export default function Show({
    site,
    deployments,
    has_more_deployments,
    older_live_deployment,
    is_busy,
    is_console,
    domain_statuses,
    services,
    service_rows,
    database,
    github_is_configured,
    newest_build_is_live,
    unfinished_move,
    unsafe_packages,
}: {
    site: Site;
    deployments: Deployment[];
    has_more_deployments: boolean;
    /** The live Deployment, when it is older than the ones listed. */
    older_live_deployment: Deployment | null;
    is_busy: boolean;
    is_console: boolean;
    domain_statuses: DomainProgress[];
    services: Services;
    service_rows: ServiceRow[];
    database: { name: string; size: number | null; connections: number } | null;
    github_is_configured: boolean;
    /** Missing until GitHub has been asked, right after the page opens. */
    newest_build_is_live?: boolean;
    /** The move that brings or brought the Site here, while something is left to do for it. */
    unfinished_move?: { id: number; from_console: string } | null;
    /** How many of its packages have a serious security hole, or null before the first check. */
    unsafe_packages: number | null;
}) {
    const [wantedDeployments, setWantedDeployments] = useState(deployments.length);
    const isLoadingMore = has_more_deployments && deployments.length < wantedDeployments;

    // Asks for the rest after More, and again when a redirect back to the page shortened the list.
    useEffect(() => {
        if (isLoadingMore) {
            // When it fails, More can be pressed again.
            const giveUp = () => setWantedDeployments(0);
            router.reload({
                only: DEPLOYMENT_PROPS,
                data: { deployments: wantedDeployments },
                replace: true,
                onNetworkError: giveUp,
                onHttpException: giveUp,
            });
        }
    }, [isLoadingMore, wantedDeployments]);

    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(
            () =>
                router.reload({
                    only: ['site', ...DEPLOYMENT_PROPS, 'is_busy', 'domain_statuses', 'services', 'service_rows'],
                }),
            3000,
        );
        return () => window.clearInterval(timer);
    }, [is_busy]);

    // Checks once a minute that the app and its worker are still running.
    useEffect(() => {
        const timer = window.setInterval(
            () => router.reload({ only: ['services', 'service_rows', 'domain_statuses', 'database'] }),
            60_000,
        );
        return () => window.clearInterval(timer);
    }, []);

    // Asks again whether there is a newer Build: once a minute, and as soon as a Deployment ends.
    const wasBusy = useRef(is_busy);
    useEffect(() => {
        const ask = () => router.reload({ only: ['newest_build_is_live'] });
        if (wasBusy.current && !is_busy) {
            ask();
        }
        wasBusy.current = is_busy;
        const timer = window.setInterval(ask, 60_000);
        return () => window.clearInterval(timer);
    }, [is_busy]);

    const isOffline = site.offline_at !== null;
    const canDeploy = (github_is_configured || is_console) && !isOffline;
    // Without the live Deployment in the list there is no Deploy again, so Deploy stays on.
    const hasDeployAgain =
        !is_console &&
        (older_live_deployment !== null ||
            deployments.some((entry) => entry.kind === 'deploy' && isLiveDeployment(site, entry)));
    const isUpToDate = newest_build_is_live === true && (is_console || hasDeployAgain);

    const domains = useDomainProgress(site.name, domain_statuses);
    const mainDomain = domains.find((status) => status.domain === site.domain);
    const appIsDown = services !== null && isDown(services.app);
    const workerIsDown = isWorkerDown(services, useServerUpdating());

    return (
        <AppLayout
            title={site.name}
            description={
                <>
                    {mainDomain?.step === 'dns' ? (
                        site.domain
                    ) : (
                        <TextLink href={`https://${site.domain}`} target="_blank" rel="noreferrer">
                            {site.domain}
                        </TextLink>
                    )}
                    {' · '}
                    <TextLink href={`https://github.com/${site.repository}`} target="_blank" rel="noreferrer">
                        {site.repository}
                    </TextLink>
                    {` · ${site.branch} · Laravel ${site.kind === 'php' ? 'PHP' : 'Rust'}`}
                </>
            }
            actions={
                <div className="flex items-center gap-3">
                    {canDeploy && isUpToDate && !is_busy && <Text>The newest Build is live</Text>}
                    <Button
                        disabled={is_busy || !canDeploy || isUpToDate || newest_build_is_live === undefined}
                        onClick={() => router.post(`/sites/${site.name}/deployments`)}
                    >
                        Deploy
                    </Button>
                </div>
            }
        >
            {!github_is_configured && !is_console && (
                <Alert>
                    <AlertTitle>The GitHub App is not set up yet, so this Site can't be deployed from here.</AlertTitle>
                    <AlertDescription>
                        <TextLink href="/server/github">Set up the GitHub App</TextLink>
                    </AlertDescription>
                </Alert>
            )}

            {site.moving_from === null && unfinished_move && (
                <Alert>
                    <AlertTitle>Finish moving {site.name} here.</AlertTitle>
                    <AlertDescription className="space-y-3">
                        <p>
                            It runs on this server now, but its old copy is still on {unfinished_move.from_console} or
                            still has its AWS key.
                        </p>
                        <Button asChild size="sm">
                            <Link href={`/moves/${unfinished_move.id}`} className="no-underline!">
                                Finish the move
                            </Link>
                        </Button>
                    </AlertDescription>
                </Alert>
            )}

            {site.moving_from !== null && (
                <Alert>
                    <AlertTitle>This is a trial copy. The real Site still runs on {site.moving_from}.</AlertTitle>
                    <AlertDescription>
                        Visitors don&apos;t reach it. Its queue, scheduler, Domains and AWS Services can&apos;t be
                        changed until the Site has moved here.{' '}
                        <TextLink href={unfinished_move ? `/moves/${unfinished_move.id}` : '/moves/create'}>
                            See its move
                        </TextLink>
                    </AlertDescription>
                </Alert>
            )}

            {isOffline && (
                <Alert>
                    <AlertTitle>This Site was taken offline {timeAgo(site.offline_at ?? '')}.</AlertTitle>
                    <AlertDescription>
                        <p>
                            Visitors see a short note, pushes don't deploy it and its alerts are paused.{' '}
                            <TextLink href={`/sites/${site.name}/remove`}>Put it back online, or remove it</TextLink>
                        </p>
                    </AlertDescription>
                </Alert>
            )}

            {!isOffline && site.maintenance_at !== null && (
                <MaintenanceNotice site={site} since={site.maintenance_at} />
            )}

            {unsafe_packages !== null && unsafe_packages > 0 && (
                <Alert variant="destructive">
                    <AlertTitle>This Site needs security updates.</AlertTitle>
                    <AlertDescription>
                        <p>
                            {unsafe_packages === 1
                                ? '1 package it uses has a serious security hole.'
                                : `${unsafe_packages} packages it uses have serious security holes.`}{' '}
                            <TextLink href={`/sites/${site.name}/security-updates`}>See how to fix it</TextLink>
                        </p>
                    </AlertDescription>
                </Alert>
            )}

            {(appIsDown || workerIsDown) && (
                <Alert variant="destructive">
                    <AlertTitle>
                        {appIsDown ? 'The app is not running.' : 'The queue worker is not running.'}
                    </AlertTitle>
                    <AlertDescription>
                        <p>
                            <ServicesProblem siteName={site.name} services={services} />
                        </p>
                    </AlertDescription>
                </Alert>
            )}

            {site.setup_status === null && !is_console && (
                <div className={cn(panel, 'space-y-3')}>
                    <div className="flex items-center gap-3">
                        <Heading>Setup</Heading>
                        <Badge variant="zinc">Not recorded</Badge>
                        <Button size="sm" className="ms-auto" onClick={() => router.post(`/sites/${site.name}/setup`)}>
                            Finish setup
                        </Button>
                    </div>
                    <Text className="text-sm">
                        This Site was made before the Console kept a record of setting Sites up, so Storage, Email and
                        CDN can't be set up yet. Finishing setup checks the Site's Domains and DNS on the Shared Server
                        and records the result. It won't deploy again.
                    </Text>
                </div>
            )}

            {site.setup_status && site.setup_status !== 'succeeded' && (
                <div className={cn(panel, 'space-y-3')}>
                    <div className="flex items-center gap-3">
                        <Heading>Setup</Heading>
                        <Badge variant={STATUS_COLORS[site.setup_status]}>{statusLabel(site.setup_status)}</Badge>
                        {site.setup_status === 'failed' && (
                            <Button
                                size="sm"
                                className="ms-auto"
                                onClick={() => router.post(`/sites/${site.name}/setup`)}
                            >
                                Try again
                            </Button>
                        )}
                    </div>
                    <pre className="max-h-96 overflow-auto rounded-lg bg-muted p-3 text-xs whitespace-pre-wrap">
                        {site.setup_output || 'Waiting for the queue worker…'}
                    </pre>
                </div>
            )}

            <div className="grid gap-4 md:grid-cols-2">
                <div className={cn(panel, 'space-y-3 md:col-span-2')}>
                    <Heading>Services</Heading>
                    <ul className="divide-y divide-zinc-200 dark:divide-zinc-700">
                        {service_rows.map((service) => (
                            <li
                                key={service.label}
                                className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2 text-sm"
                            >
                                {service.href ? (
                                    <TextLink href={service.href} className="font-medium">
                                        {service.label}
                                    </TextLink>
                                ) : (
                                    <span className="font-medium text-zinc-800 dark:text-white">{service.label}</span>
                                )}
                                <Text className="text-xs">{service.detail}</Text>
                                <Badge variant={service.color} className="ms-auto">
                                    {service.state}
                                </Badge>
                            </li>
                        ))}
                    </ul>
                </div>

                <div className={cn(linkedPanel, 'relative space-y-3 md:col-span-2')}>
                    <Heading>
                        {/* The link covers the whole card, so clicking anywhere on it opens the Domains page. */}
                        <Link href={`/sites/${site.name}/domains`} className="after:absolute after:inset-0">
                            Domains
                        </Link>
                    </Heading>
                    <DomainStatusList domains={domains} linkClassName="relative z-10" note />
                    <Text className="text-sm">Add or remove Domains →</Text>
                </div>

                <Link
                    href={`/sites/${site.name}/security-updates`}
                    className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                >
                    <Heading>Security updates</Heading>
                    <Text>Packages the app uses that have known security holes.</Text>
                    <Text className="ms-auto">See them →</Text>
                </Link>

                {is_console && (
                    <Link
                        href="/server/name"
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                    >
                        <Heading>Console name</Heading>
                        <Text>What this Console marks its things in AWS with.</Text>
                        <Text className="ms-auto">Name or rename it →</Text>
                    </Link>
                )}

                {!is_console && (
                    <Link
                        href={`/sites/${site.name}/commands`}
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                    >
                        <Heading>Commands</Heading>
                        <Text>
                            Run the Site's {site.kind === 'php' ? 'artisan' : 'console'} commands as its own Linux user.
                        </Text>
                        <Text className="ms-auto">Run a command →</Text>
                    </Link>
                )}

                <Link
                    href={`/sites/${site.name}/database`}
                    aria-label="Tables and schema"
                    className={cn(linkedPanel, 'space-y-3 md:col-span-2')}
                >
                    <Heading>Database</Heading>
                    {database ? (
                        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
                            <dt className="text-zinc-500 dark:text-zinc-400">Name</dt>
                            <dd className="font-mono text-xs leading-5">{database.name}</dd>
                            <dt className="text-zinc-500 dark:text-zinc-400">Size</dt>
                            <dd>
                                {database.size === null
                                    ? 'Hidden until the server is updated'
                                    : formatBytes(database.size)}
                            </dd>
                            <dt className="text-zinc-500 dark:text-zinc-400">Connections</dt>
                            <dd>{database.connections}</dd>
                        </dl>
                    ) : (
                        <Text className="text-sm">No Postgres database called {site.name} was found.</Text>
                    )}
                </Link>

                {!is_console && (
                    <Link
                        href={`/sites/${site.name}/backups`}
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                    >
                        <Heading>Backups</Heading>
                        <Text>Nightly copies of the database. Back up now or restore one.</Text>
                        <Text className="ms-auto">See the Backups →</Text>
                    </Link>
                )}

                <Link
                    href={`/sites/${site.name}/logs`}
                    className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                >
                    <Heading>Logs</Heading>
                    <Text>What the Site's app wrote while it ran, newest first.</Text>
                    <Text className="ms-auto">Read the logs →</Text>
                </Link>

                <Link
                    href={`/sites/${site.name}/agents`}
                    className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                >
                    <Heading>Agent access</Heading>
                    <Text>Tokens that let a coding agent read this Site through the Console&apos;s MCP server.</Text>
                    <Text className="ms-auto">Manage tokens →</Text>
                </Link>

                <Link
                    href={`/sites/${site.name}/environment`}
                    className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                >
                    <Heading>Environment</Heading>
                    <Text>{is_console ? "CWH3 Cloud's own .env" : "The Site's .env"}: its settings and secrets.</Text>
                    <Text className="ms-auto">Edit the .env →</Text>
                </Link>
            </div>

            {!is_console && <RepositoryForm key={site.repository} site={site} isBusy={is_busy} />}

            <div className="flex items-center gap-3">
                <Switch
                    id="auto-deploy"
                    checked={site.auto_deploy}
                    onCheckedChange={() => router.put(`/sites/${site.name}/auto-deploy`, {}, { preserveScroll: true })}
                />
                <div>
                    <Label htmlFor="auto-deploy" className="font-medium">
                        Deploy automatically when {site.branch} is pushed to
                    </Label>
                    <Text className="text-xs">
                        GitHub tells the Console about each push, and the Deployment starts once GitHub Actions
                        publishes that commit's Build.
                    </Text>
                </div>
            </div>

            {!is_console && !isOffline && <MaintenanceSwitch site={site} />}

            <div className="space-y-3">
                <div className="space-y-1">
                    <Heading size="lg" level={2}>
                        Deployments
                    </Heading>
                    <Text>
                        The last 5 successful Deployments stay on the server. Revert makes one of them live again in
                        seconds, without rebuilding. Database migrations are not undone.
                    </Text>
                </div>

                {deployments.length === 0 ? (
                    <Text>No Deployments yet.</Text>
                ) : (
                    deployments.map((deployment, index) =>
                        deployment.kind === 'deploy' ? (
                            <DeploymentEntry
                                key={deployment.id}
                                site={site}
                                deployment={deployment}
                                isFirst={index === 0}
                                isBusy={is_busy}
                                canDeployAgain={canDeploy && isUpToDate && !is_console}
                            />
                        ) : (
                            <RevertEntry key={deployment.id} revert={deployment} />
                        ),
                    )
                )}

                {has_more_deployments && (
                    <Button
                        variant="outline"
                        size="sm"
                        disabled={isLoadingMore}
                        onClick={() => setWantedDeployments(deployments.length + MORE_DEPLOYMENTS)}
                    >
                        More
                    </Button>
                )}

                {older_live_deployment && (
                    <DeploymentEntry
                        key={older_live_deployment.id}
                        site={site}
                        deployment={older_live_deployment}
                        isFirst={false}
                        isBusy={is_busy}
                        canDeployAgain={canDeploy && isUpToDate && !is_console}
                    />
                )}
            </div>

            {!is_console && (
                <div className={cn(panel, 'flex flex-wrap items-center gap-x-3 gap-y-2')}>
                    <Heading>Remove Site</Heading>
                    <Text>Take it offline, or remove it from the Shared Server in steps.</Text>
                    <Button asChild variant="outline" size="sm" className="ms-auto">
                        <Link href={`/sites/${site.name}/remove`}>Remove Site…</Link>
                    </Button>
                </div>
            )}
        </AppLayout>
    );
}
