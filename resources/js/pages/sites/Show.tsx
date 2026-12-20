import { Link, router, useForm } from '@inertiajs/react';
import { ChevronRight, RadioTower, Undo2 } from 'lucide-react';
import { useEffect } from 'react';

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
import { type DomainStatus, DomainStatusRow } from '@/components/domain-status';
import { type Services, ServicesProblem, isDown } from '@/components/site-services';
import { formatBytes } from '@/lib/bytes';
import { cn } from '@/lib/utils';

type Site = {
    name: string;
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

function DeploymentEntry({
    site,
    deployment,
    isFirst,
    isBusy,
}: {
    site: Site;
    deployment: Deployment;
    isFirst: boolean;
    isBusy: boolean;
}) {
    const isLive = deployment.release !== null && deployment.release === site.live_release;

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

function RevertEntry({ revert, deployments }: { revert: Deployment; deployments: Deployment[] }) {
    const target = deployments.find(
        (deployment) => deployment.kind === 'deploy' && deployment.release === revert.release,
    );
    const sha = shortSha(target?.commit ?? revert.commit);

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

export default function Show({
    site,
    deployments,
    is_busy,
    server_ip,
    is_console,
    domain_statuses,
    services,
    database,
    github_is_configured,
}: {
    site: Site;
    deployments: Deployment[];
    is_busy: boolean;
    server_ip: string | null;
    is_console: boolean;
    domain_statuses: DomainStatus[];
    services: Services;
    database: { name: string; size: number | null; connections: number } | null;
    github_is_configured: boolean;
}) {
    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(
            () => router.reload({ only: ['site', 'deployments', 'is_busy', 'domain_statuses', 'services'] }),
            3000,
        );
        return () => window.clearInterval(timer);
    }, [is_busy]);

    // Checks once a minute that the app and its worker are still running.
    useEffect(() => {
        const timer = window.setInterval(
            () => router.reload({ only: ['services', 'domain_statuses', 'database'] }),
            60_000,
        );
        return () => window.clearInterval(timer);
    }, []);

    const appIsDown = services !== null && isDown(services.app);
    const workerIsDown = services !== null && isDown(services.worker);

    return (
        <AppLayout
            title={site.name}
            description={
                <>
                    <TextLink href={`https://${site.domain}`} target="_blank" rel="noreferrer">
                        {site.domain}
                    </TextLink>
                    {' · '}
                    <TextLink href={`https://github.com/${site.repository}`} target="_blank" rel="noreferrer">
                        {site.repository}
                    </TextLink>
                    {` · ${site.branch}`}
                </>
            }
            actions={
                <Button
                    disabled={is_busy || !(github_is_configured || is_console)}
                    onClick={() => router.post(`/sites/${site.name}/deployments`)}
                >
                    Deploy
                </Button>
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
                <div className={cn(is_console ? panel : [linkedPanel, 'md:col-span-2'], 'relative space-y-3')}>
                    <Heading>
                        {is_console ? (
                            'Domains'
                        ) : (
                            // The link covers the whole card, so clicking anywhere on it opens the Domains page.
                            <Link href={`/sites/${site.name}/domains`} className="after:absolute after:inset-0">
                                Domains
                            </Link>
                        )}
                    </Heading>
                    <ul className="space-y-1">
                        {domain_statuses.map((status) => (
                            <DomainStatusRow key={status.domain} status={status} linkClassName="relative z-10" />
                        ))}
                        {site.redirect_domains.map((domain) => (
                            <li key={domain} className="flex items-center gap-2 text-sm">
                                <span className="size-2 shrink-0 rounded-full bg-zinc-300 dark:bg-zinc-600" />
                                <TextLink
                                    href={`https://${domain}`}
                                    target="_blank"
                                    rel="noreferrer"
                                    className="relative z-10 truncate"
                                >
                                    {domain}
                                </TextLink>
                                <Text className="ms-auto shrink-0 text-xs">Redirects</Text>
                            </li>
                        ))}
                    </ul>
                    <Text className="text-xs">
                        Checked with a request to /up on each Domain over HTTPS, each time this page loads.
                    </Text>
                    {!is_console && <Text className="text-sm">Add or remove Domains →</Text>}
                </div>

                {is_console && (
                    <div className={cn(panel, 'space-y-3')}>
                        <Heading>DNS</Heading>
                        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
                            <dt className="text-zinc-500 dark:text-zinc-400">Type</dt>
                            <dd>A</dd>
                            <dt className="text-zinc-500 dark:text-zinc-400">Name</dt>
                            <dd className="font-mono text-xs leading-5">{site.domain}</dd>
                            <dt className="text-zinc-500 dark:text-zinc-400">Value</dt>
                            <dd className={server_ip ? 'font-mono text-xs leading-5' : undefined}>
                                {server_ip ?? "The same IP address as the Console's Domain"}
                            </dd>
                        </dl>
                        <Text className="text-xs">
                            Add this record at your DNS provider. Caddy gets the HTTPS certificate once it resolves.
                        </Text>
                    </div>
                )}

                {!is_console && (
                    <Link
                        href={`/sites/${site.name}/commands`}
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                    >
                        <Heading>Commands</Heading>
                        <Text>Run the Site's console commands as its own Linux user.</Text>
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
                                    ? 'Hidden until sudo cwh3-update runs'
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

                {!is_console && (
                    <Link
                        href={`/sites/${site.name}/queue`}
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1')}
                    >
                        <Heading>Queue</Heading>
                        <Text>Runs the Site's queued jobs in the background.</Text>
                    </Link>
                )}

                {!is_console && (
                    <Link
                        href={`/sites/${site.name}/scheduler`}
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1')}
                    >
                        <Heading>Scheduler</Heading>
                        <Text>Runs the Site's scheduled tasks when they're due.</Text>
                    </Link>
                )}

                {!is_console && (
                    <Link
                        href={`/sites/${site.name}/storage`}
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                    >
                        <Heading>Storage</Heading>
                        <Text>
                            {site.storage_status === 'succeeded'
                                ? `Its files are kept in the S3 bucket ${site.storage_bucket}.`
                                : 'A private Amazon S3 bucket for files, such as uploads.'}
                        </Text>
                        <Text className="ms-auto">
                            {site.storage_status === null ? 'Set up storage →' : 'See storage →'}
                        </Text>
                    </Link>
                )}

                {!is_console && (
                    <Link
                        href={`/sites/${site.name}/email`}
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                    >
                        <Heading>Email</Heading>
                        <Text>
                            {site.email_status === 'succeeded'
                                ? `It sends through Amazon SES from ${site.email_domains.join(', ')}.`
                                : 'Sends email, such as signup verification, through Amazon SES.'}
                        </Text>
                        <Text className="ms-auto">{site.email_status === null ? 'Set up email →' : 'See email →'}</Text>
                    </Link>
                )}

                {!is_console && (
                    <Link
                        href={`/sites/${site.name}/cdn`}
                        className={cn(linkedPanel, 'flex flex-wrap items-center gap-x-3 gap-y-1 md:col-span-2')}
                    >
                        <Heading>CDN</Heading>
                        <Text>
                            {site.cdn_status === 'succeeded'
                                ? `Its public files are served from ${site.cdn_domain} through Amazon CloudFront.`
                                : "Serves the Site's public files quickly worldwide through Amazon CloudFront."}
                        </Text>
                        <Text className="ms-auto">
                            {site.cdn_status === null ? 'Set up the CDN →' : 'See the CDN →'}
                        </Text>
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
                            />
                        ) : (
                            <RevertEntry key={deployment.id} revert={deployment} deployments={deployments} />
                        ),
                    )
                )}
            </div>
        </AppLayout>
    );
}
