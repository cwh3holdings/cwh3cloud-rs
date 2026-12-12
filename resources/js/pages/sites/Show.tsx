import { router } from '@inertiajs/react';
import { Rocket, RotateCcw } from 'lucide-react';
import { useEffect, type ReactNode } from 'react';

import { AppLayout } from '@/components/layouts';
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
    port: number;
    live_release: string | null;
    live_commit: string | null;
    deployed_at: string | null;
};

type Status = 'queued' | 'running' | 'succeeded' | 'failed';

type Deployment = {
    id: number;
    kind: 'deploy' | 'revert';
    status: Status;
    build_tag: string | null;
    commit: string | null;
    release: string | null;
    output: string | null;
    created_at: string;
    finished_at: string | null;
    can_revert: boolean;
};

const STATUS_STYLES: Record<Status, string> = {
    queued: 'bg-muted text-muted-foreground',
    running: 'bg-blue-100 text-blue-800',
    succeeded: 'bg-emerald-100 text-emerald-800',
    failed: 'bg-red-100 text-red-800',
};

const STATUS_LABELS: Record<Status, string> = {
    queued: 'Queued',
    running: 'Running',
    succeeded: 'Live',
    failed: 'Failed',
};

function Row({ label, children }: { label: string; children: ReactNode }) {
    return (
        <>
            <dt className="text-muted-foreground">{label}</dt>
            <dd>{children}</dd>
        </>
    );
}

function when(iso: string): string {
    return new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
}

function shortCommit(commit: string | null): string {
    return commit ? commit.slice(0, 7) : '';
}

function RevertButton({ site, deployment }: { site: Site; deployment: Deployment }) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant="outline" size="sm">
                    <RotateCcw />
                    Revert to this
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>Revert {site.name}?</AlertDialogTitle>
                    <AlertDialogDescription>
                        Commit {shortCommit(deployment.commit)} goes live again. Database migrations aren't undone.
                    </AlertDialogDescription>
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

function DeploymentItem({ site, deployment }: { site: Site; deployment: Deployment }) {
    const isLive = deployment.release !== null && deployment.release === site.live_release;
    const status = deployment.status === 'succeeded' && !isLive ? null : deployment.status;

    return (
        <li className="space-y-2 py-4">
            <div className="flex flex-wrap items-center gap-3">
                <span className="font-medium">{deployment.kind === 'deploy' ? 'Deploy' : 'Revert'}</span>
                {deployment.commit && <code className="text-xs">{shortCommit(deployment.commit)}</code>}
                <span className="text-sm text-muted-foreground">{when(deployment.created_at)}</span>
                {status && (
                    <Badge variant="outline" className={cn('border-transparent', STATUS_STYLES[status])}>
                        {STATUS_LABELS[status]}
                    </Badge>
                )}
                {deployment.can_revert && (
                    <span className="ml-auto">
                        <RevertButton site={site} deployment={deployment} />
                    </span>
                )}
            </div>
            {deployment.output && (
                <details open={deployment.status === 'failed'}>
                    <summary className="cursor-pointer text-sm text-muted-foreground">Log</summary>
                    <pre className="mt-2 max-h-80 overflow-auto rounded-md bg-muted p-3 text-xs whitespace-pre-wrap">
                        {deployment.output}
                    </pre>
                </details>
            )}
        </li>
    );
}

export default function Show({
    site,
    deployments,
    is_busy,
    server_ip,
}: {
    site: Site;
    deployments: Deployment[];
    is_busy: boolean;
    server_ip: string | null;
}) {
    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(() => router.reload({ only: ['site', 'deployments', 'is_busy'] }), 3000);
        return () => window.clearInterval(timer);
    }, [is_busy]);

    return (
        <AppLayout title={site.name} description={`https://${site.domain}`}>
            <Card>
                <CardHeader>
                    <CardTitle>Deployments</CardTitle>
                    <CardDescription>
                        Deploy installs the newest Build from {site.repository}. The last 5 Releases are kept for
                        reverting.
                    </CardDescription>
                    <CardAction>
                        <Button disabled={is_busy} onClick={() => router.post(`/sites/${site.name}/deployments`)}>
                            <Rocket />
                            {is_busy ? 'Deploying…' : 'Deploy'}
                        </Button>
                    </CardAction>
                </CardHeader>
                <CardContent>
                    {deployments.length === 0 ? (
                        <p className="text-sm text-muted-foreground">Not deployed yet.</p>
                    ) : (
                        <ul className="divide-y">
                            {deployments.map((deployment) => (
                                <DeploymentItem key={deployment.id} site={site} deployment={deployment} />
                            ))}
                        </ul>
                    )}
                </CardContent>
            </Card>

            <Card>
                <CardHeader>
                    <CardTitle>Site</CardTitle>
                </CardHeader>
                <CardContent>
                    <dl className="grid grid-cols-[auto_1fr] gap-x-8 gap-y-2 text-sm">
                        <Row label="Repository">
                            <a
                                href={`https://github.com/${site.repository}`}
                                target="_blank"
                                rel="noreferrer"
                                className="hover:underline"
                            >
                                {site.repository}
                            </a>
                        </Row>
                        <Row label="Branch">{site.branch}</Row>
                        <Row label="Live">
                            {site.live_commit ? (
                                <>
                                    <code className="text-xs">{shortCommit(site.live_commit)}</code>
                                    {site.deployed_at && (
                                        <span className="text-muted-foreground"> · since {when(site.deployed_at)}</span>
                                    )}
                                </>
                            ) : (
                                'Not deployed yet'
                            )}
                        </Row>
                        <Row label="Local port">{site.port}</Row>
                    </dl>
                </CardContent>
            </Card>

            <Card>
                <CardHeader>
                    <CardTitle>DNS</CardTitle>
                    <CardDescription>
                        At your DNS provider, point the domain at the Shared Server. Caddy gets an HTTPS certificate
                        once it resolves.
                    </CardDescription>
                </CardHeader>
                <CardContent>
                    <dl className="grid grid-cols-[auto_1fr] gap-x-8 gap-y-2 text-sm">
                        <Row label="Type">A</Row>
                        <Row label="Name">
                            <code>{site.domain}</code>
                        </Row>
                        <Row label="Value">
                            {server_ip ? <code>{server_ip}</code> : "The same IP address as the Console's domain"}
                        </Row>
                    </dl>
                </CardContent>
            </Card>
        </AppLayout>
    );
}
