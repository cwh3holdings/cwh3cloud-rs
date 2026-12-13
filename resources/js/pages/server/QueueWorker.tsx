import { Link, router } from '@inertiajs/react';
import { useEffect } from 'react';

import { AppLayout } from '@/components/layouts';
import { Heading, panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Alert, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { formatBytes } from '@/lib/bytes';
import { duration, timeAgo } from '@/lib/time';
import { cn } from '@/lib/utils';

type Worker = { state: string; since: string | null; memory: number | null };

type QueuedJob = {
    id: number;
    job: string;
    state: 'running' | 'waiting' | 'delayed';
    queued_at: string;
    started_at: string | null;
    available_at: string;
    attempts: number;
};

type FailedJob = { id: number; job: string; failed_at: string; error: string };

type Finished = {
    id: number;
    site: string | null;
    kind: 'deploy' | 'revert';
    status: 'queued' | 'running' | 'succeeded' | 'failed';
    started_at: string;
    finished_at: string;
};

type Props = {
    worker: Worker | null;
    jobs: QueuedJob[];
    failed: FailedJob[];
    finished: Finished[];
};

type BadgeVariant = 'green' | 'amber' | 'red' | 'zinc' | 'blue';

const REFRESH_MS = 10_000;

function workerBadge(worker: Worker | null): [BadgeVariant, string] {
    switch (worker?.state) {
        case 'active':
            return ['green', 'Running'];
        case 'activating':
            return ['amber', 'Starting'];
        case 'failed':
            return ['red', 'Failed'];
        case 'inactive':
            return ['red', 'Stopped'];
        default:
            return ['zinc', 'Unknown'];
    }
}

const JOB_STATES: Record<QueuedJob['state'], [BadgeVariant, string]> = {
    running: ['blue', 'Running'],
    waiting: ['zinc', 'Waiting'],
    delayed: ['amber', 'Retrying later'],
};

function seconds(from: string, to: string): number {
    return Math.max(0, Math.round((new Date(to).getTime() - new Date(from).getTime()) / 1000));
}

function took(from: string, to: string): string {
    const total = seconds(from, to);
    return total < 60 ? `${total}s` : `${Math.floor(total / 60)}m ${total % 60}s`;
}

export default function QueueWorker({ worker, jobs, failed, finished }: Props) {
    const [variant, label] = workerBadge(worker);

    useEffect(() => {
        const timer = setInterval(() => router.reload({ only: ['worker', 'jobs', 'failed', 'finished'] }), REFRESH_MS);

        return () => clearInterval(timer);
    }, []);

    return (
        <AppLayout
            title="Queue worker"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {" · Runs the Console's Deployments, Reverts and Site commands in the background, one at a time."}
                </>
            }
        >
            {worker && ['inactive', 'failed'].includes(worker.state) && (
                <Alert variant="destructive">
                    <AlertTitle>The queue worker isn't running, so Deployments wait until it starts again.</AlertTitle>
                </Alert>
            )}

            <div className="grid gap-4 sm:grid-cols-3">
                <div className={cn(panel, 'space-y-1')}>
                    <Text>State</Text>
                    <Badge variant={variant}>{label}</Badge>
                </div>
                <div className={cn(panel, 'space-y-1')}>
                    <Text>Running for</Text>
                    <Heading>
                        {worker?.since ? duration(seconds(worker.since, new Date().toISOString()) || 1) : '—'}
                    </Heading>
                </div>
                <div className={cn(panel, 'space-y-1')}>
                    <Text>Memory</Text>
                    <Heading>{worker?.memory ? formatBytes(worker.memory) : '—'}</Heading>
                </div>
            </div>

            <section className="space-y-4">
                <SectionHeader title="In the queue" />
                {jobs.length === 0 ? (
                    <Text>Nothing is waiting. The worker picks up new jobs within a few seconds.</Text>
                ) : (
                    <ul className="space-y-3">
                        {jobs.map((job) => {
                            const [jobVariant, jobLabel] = JOB_STATES[job.state];

                            return (
                                <li
                                    key={job.id}
                                    className={cn(panel, 'flex flex-wrap items-center justify-between gap-2')}
                                >
                                    <div>
                                        <Heading>{job.job}</Heading>
                                        <Text>
                                            {job.started_at
                                                ? `Started ${timeAgo(job.started_at)}`
                                                : `Queued ${timeAgo(job.queued_at)}`}
                                            {job.attempts > 1 && ` · attempt ${job.attempts}`}
                                        </Text>
                                    </div>
                                    <Badge variant={jobVariant}>{jobLabel}</Badge>
                                </li>
                            );
                        })}
                    </ul>
                )}
            </section>

            <section className="space-y-4">
                <SectionHeader title="Failed">
                    {failed.length > 1 && (
                        <Button
                            variant="outline"
                            size="sm"
                            onClick={() => router.delete('/server/queue-worker/failed', { preserveScroll: true })}
                        >
                            Dismiss all
                        </Button>
                    )}
                </SectionHeader>
                {failed.length === 0 ? (
                    <Text>No job has failed.</Text>
                ) : (
                    <ul className="space-y-3">
                        {failed.map((job) => (
                            <li key={job.id} className={cn(panel, 'space-y-2')}>
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                    <div>
                                        <Heading>{job.job}</Heading>
                                        <Text>Failed {timeAgo(job.failed_at)}</Text>
                                    </div>
                                    <Button
                                        variant="outline"
                                        size="sm"
                                        onClick={() =>
                                            router.delete(`/server/queue-worker/failed/${job.id}`, {
                                                preserveScroll: true,
                                            })
                                        }
                                    >
                                        Dismiss
                                    </Button>
                                </div>
                                <pre className="overflow-x-auto rounded-md bg-zinc-100 p-2 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                                    {job.error}
                                </pre>
                            </li>
                        ))}
                    </ul>
                )}
            </section>

            <section className="space-y-4">
                <SectionHeader title="Finished last" />
                {finished.length === 0 ? (
                    <Text>No Deployment or Revert has finished yet.</Text>
                ) : (
                    <ul className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                        {finished.map((entry) => (
                            <li key={entry.id} className="flex flex-wrap items-center justify-between gap-2 px-4 py-3">
                                <div>
                                    <Text className="text-zinc-900 dark:text-white">
                                        {entry.kind === 'deploy' ? 'Deploy' : 'Revert'} of{' '}
                                        {entry.site ? (
                                            <Link
                                                href={`/sites/${entry.site}`}
                                                className="underline underline-offset-4"
                                            >
                                                {entry.site}
                                            </Link>
                                        ) : (
                                            'a removed Site'
                                        )}
                                    </Text>
                                    <Text>
                                        {timeAgo(entry.finished_at)} · took {took(entry.started_at, entry.finished_at)}
                                    </Text>
                                </div>
                                <Badge variant={entry.status === 'succeeded' ? 'green' : 'red'}>
                                    {entry.status === 'succeeded' ? 'Succeeded' : 'Failed'}
                                </Badge>
                            </li>
                        ))}
                    </ul>
                )}
            </section>
        </AppLayout>
    );
}
