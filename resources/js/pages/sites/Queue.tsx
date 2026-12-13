import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { AppLayout } from '@/components/layouts';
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
    memory: number | null;
    connection: string | null;
    waiting: number | null;
    failed: number | null;
};

type Props = {
    site: { name: string };
    queue: Status | null;
};

function WorkerBadge({ status }: { status: Status }) {
    if (!status.enabled) {
        return <Badge variant="zinc">Off</Badge>;
    }
    if (status.worker === 'active') {
        return <Badge variant="green">Running</Badge>;
    }
    if (status.worker === 'failed') {
        return <Badge variant="red">Crashed</Badge>;
    }

    return <Badge variant="amber">Starting</Badge>;
}

function describe(status: Status): string {
    if (!status.enabled) {
        return 'Jobs the Site queues wait in its database until the worker is turned on.';
    }
    if (status.worker === 'active') {
        return status.memory !== null ? `Running, using ${formatBytes(status.memory)} of memory.` : 'Running.';
    }
    if (status.worker === 'failed') {
        return "The worker keeps stopping. The Site's Logs page shows why.";
    }

    return "The worker isn't running yet. It starts once the Site has a live Deployment.";
}

export default function Queue({ site, queue: status }: Props) {
    const [switching, setSwitching] = useState(false);
    const enabled = status?.enabled ?? false;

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
            {status === null ? (
                <Alert variant="destructive">
                    <AlertTitle>Couldn't read the queue from the Shared Server</AlertTitle>
                    <AlertDescription>
                        If the server was just updated, it may not have the queue scripts yet. Run sudo cwh3-update on
                        the server.
                    </AlertDescription>
                </Alert>
            ) : (
                <>
                    <div className={`${panel} space-y-3`}>
                        <div className="flex flex-wrap items-center gap-3">
                            <h2 className="font-medium">Queue worker</h2>
                            <span className="ms-auto">
                                <WorkerBadge status={status} />
                            </span>
                        </div>
                        <Text>{describe(status)}</Text>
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
                                New apps create it in their create_jobs_table migration. Add one with
                                laravel::queue::tables!() and deploy.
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
                            costs nothing extra. The worker runs queue:work as the Site's own user and starts again if
                            it stops. A Deployment, a Revert or a saved .env restarts it on the new code and settings.
                        </Text>
                    </div>
                </>
            )}
        </AppLayout>
    );
}
