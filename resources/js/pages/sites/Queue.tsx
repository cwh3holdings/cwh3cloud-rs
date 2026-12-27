import { router } from '@inertiajs/react';
import { type ReactNode, useEffect, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { ServerUpdateFix, useServerUpdating } from '@/components/server-update';
import { panel, SectionHeader, Text, TextLink } from '@/components/typography';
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
import { formatBytes } from '@/lib/bytes';

type Status = {
    enabled: boolean;
    worker: string;
    watched: boolean;
    memory: number | null;
    connection: string | null;
    waiting: number | null;
    failed: number | null;
};

type Props = {
    site: { name: string; kind: 'rust' | 'php'; maintenance_at: string | null };
    queue: Status | null;
};

function WorkerBadge({ status, serverUpdating }: { status: Status; serverUpdating: boolean }) {
    if (!status.enabled) {
        return <Badge variant="zinc">Off</Badge>;
    }
    if (status.worker === 'active') {
        return <Badge variant="green">Running jobs</Badge>;
    }
    if (status.worker === 'failed') {
        return <Badge variant="red">Crashed</Badge>;
    }

    if (status.worker !== 'inactive') {
        return <Badge variant="amber">Starting</Badge>;
    }
    if (!status.watched) {
        return serverUpdating ? (
            <Badge variant="blue">Server updating</Badge>
        ) : (
            <Badge variant="red">Not running</Badge>
        );
    }

    return <Badge variant="green">On, waiting for jobs</Badge>;
}

function describe(status: Status, isPhp: boolean, serverUpdating: boolean): ReactNode {
    if (!status.enabled) {
        return 'Jobs the Site queues wait in its database until the worker is turned on.';
    }
    if (status.worker === 'active') {
        const running =
            status.memory !== null ? `Running now, using ${formatBytes(status.memory)} of memory.` : 'Running now.';

        return `${running} It stops ${isPhp ? 'after 5 minutes without a job' : 'when there are no jobs left'}.`;
    }
    if (status.worker === 'failed') {
        return "The worker kept crashing, so the server stopped it and tries again every few minutes. The Site's Logs page shows why.";
    }
    if (status.worker !== 'inactive') {
        return "The worker is starting. If this doesn't change, the Site's Logs page shows why.";
    }
    if (!status.watched) {
        return serverUpdating ? (
            'The worker is on. The server is being updated, and jobs run by themselves once that ends.'
        ) : (
            <>
                The server's queue checker, which starts the worker when there are jobs, isn't running.{' '}
                <ServerUpdateFix />
            </>
        );
    }

    return 'The worker is on. It starts within a few seconds of a job being queued, and uses no memory in between.';
}

export default function Queue({ site, queue: status }: Props) {
    const [switching, setSwitching] = useState(false);
    const enabled = status?.enabled ?? false;
    const isPhp = site.kind === 'php';
    const serverUpdating = useServerUpdating();

    useEffect(() => {
        if (!enabled) {
            return;
        }
        const timer = window.setInterval(() => router.reload({ only: ['queue'] }), 5000);

        return () => window.clearInterval(timer);
    }, [enabled]);

    const switchWorker = (action: 'on' | 'off') => {
        router.post(
            `/sites/${site.name}/queue`,
            { action },
            {
                preserveScroll: true,
                onStart: () => setSwitching(true),
                onFinish: () => setSwitching(false),
            },
        );
    };

    return (
        <AppLayout
            title="Queue"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {
                        " · Runs the Site's queued jobs, such as sending email, in the background, so its pages don't wait for them."
                    }
                </>
            }
        >
            {site.maintenance_at !== null && (
                <Alert>
                    <AlertTitle>The Site is in maintenance mode</AlertTitle>
                    <AlertDescription>
                        <p>
                            Queued jobs wait until it is turned off on{' '}
                            <TextLink href={`/sites/${site.name}`}>the Site's page</TextLink>.
                        </p>
                    </AlertDescription>
                </Alert>
            )}

            {status === null ? (
                <Alert variant="destructive">
                    <AlertTitle>Couldn't read the queue from the Shared Server</AlertTitle>
                    <AlertDescription>
                        <ServerUpdateFix />
                    </AlertDescription>
                </Alert>
            ) : (
                <>
                    <div className={`${panel} space-y-3`}>
                        <div className="flex flex-wrap items-center gap-3">
                            <h2 className="font-medium">Queue worker</h2>
                            <span className="ms-auto">
                                <WorkerBadge status={status} serverUpdating={serverUpdating} />
                            </span>
                        </div>
                        <Text>{describe(status, isPhp, serverUpdating)}</Text>
                        <dl className="grid grid-cols-2 gap-3 text-sm sm:grid-cols-3">
                            <div>
                                <dt className="text-zinc-500 dark:text-zinc-400">Jobs waiting</dt>
                                <dd className="font-medium">{status.waiting ?? '—'}</dd>
                            </div>
                            <div>
                                <dt className="text-zinc-500 dark:text-zinc-400">Failed jobs</dt>
                                <dd className="font-medium">{status.failed ?? '—'}</dd>
                            </div>
                            <div>
                                <dt className="text-zinc-500 dark:text-zinc-400">Queue connection</dt>
                                <dd className="font-mono">{status.connection ?? 'not set'}</dd>
                            </div>
                        </dl>
                        {status.enabled ? (
                            <AlertDialog>
                                <AlertDialogTrigger asChild>
                                    <Button variant="outline" disabled={switching}>
                                        Turn off queue worker
                                    </Button>
                                </AlertDialogTrigger>
                                <AlertDialogContent>
                                    <AlertDialogHeader>
                                        <AlertDialogTitle>Turn off {site.name}'s queue worker?</AlertDialogTitle>
                                        <AlertDialogDescription>
                                            A job it is running finishes first. New jobs wait until it is turned on
                                            again.
                                        </AlertDialogDescription>
                                    </AlertDialogHeader>
                                    <AlertDialogFooter>
                                        <AlertDialogCancel>Cancel</AlertDialogCancel>
                                        <AlertDialogAction onClick={() => switchWorker('off')}>
                                            Turn off
                                        </AlertDialogAction>
                                    </AlertDialogFooter>
                                </AlertDialogContent>
                            </AlertDialog>
                        ) : (
                            <Button disabled={switching} onClick={() => switchWorker('on')}>
                                Turn on queue worker
                            </Button>
                        )}
                    </div>

                    {status.waiting === null && (
                        <Alert>
                            <AlertTitle>The Site's database has no jobs table</AlertTitle>
                            <AlertDescription>
                                {isPhp
                                    ? "New Laravel apps come with one. Otherwise add it to the Site's code with php artisan make:queue-table, then deploy."
                                    : 'New apps create it in their create_jobs_table migration. Add one with laravel::queue::tables!() and deploy.'}
                            </AlertDescription>
                        </Alert>
                    )}

                    {status.connection !== null && status.connection !== 'database' && (
                        <Alert>
                            <AlertTitle>The Site doesn't use its database queue</AlertTitle>
                            <AlertDescription>
                                Its .env has QUEUE_CONNECTION={status.connection}, so this worker won't see its jobs.
                                Set QUEUE_CONNECTION=database on the{' '}
                                <TextLink href={`/sites/${site.name}/environment`}>Environment page</TextLink>.
                            </AlertDescription>
                        </Alert>
                    )}

                    {(status.failed ?? 0) > 0 && (
                        <Text>
                            Failed jobs stay in the Site's failed_jobs table. The{' '}
                            <TextLink href={`/sites/${site.name}/logs`}>Logs page</TextLink> shows why they failed; run
                            queue:retry all on the{' '}
                            <TextLink href={`/sites/${site.name}/commands`}>Commands page</TextLink> to try them again.
                        </Text>
                    )}

                    <div className="max-w-2xl space-y-2">
                        <SectionHeader title="How it works" />
                        <Text>
                            Jobs wait in the Site's own Postgres database (QUEUE_CONNECTION=database), so the queue
                            costs nothing extra and is backed up with the database each night. The server checks every
                            few seconds for jobs and starts the worker, as the Site's own user, only when there are
                            some; it stops {isPhp ? 'after 5 minutes without one' : 'when there are none left'}. A
                            Deployment, a Revert or a saved .env restarts it on the new code and settings.
                        </Text>
                    </div>
                </>
            )}
        </AppLayout>
    );
}
