import { router } from '@inertiajs/react';
import { useState } from 'react';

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
import { timeAgo } from '@/lib/time';

type Status = {
    enabled: boolean;
    state: string;
    last_run: string | null;
    last_exit: number | null;
};

type Props = {
    site: { name: string };
    scheduler: Status | null;
    tasks: string | null;
};

function LastRun({ status }: { status: Status }) {
    if (status.state === 'active' || status.state === 'activating') {
        return <Text>Running now.</Text>;
    }
    if (status.last_run === null) {
        return <Text>It hasn't run yet.</Text>;
    }

    return (
        <Text>
            Last ran {timeAgo(status.last_run)}
            {status.last_exit !== null && status.last_exit !== 0
                ? `, and a task failed (exit code ${status.last_exit}). The Logs page shows why.`
                : '.'}
        </Text>
    );
}

export default function Scheduler({ site, scheduler: status, tasks }: Props) {
    const [switching, setSwitching] = useState(false);

    const switchScheduler = (action: 'on' | 'off') => {
        router.post(
            `/sites/${site.name}/scheduler`,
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
            title="Scheduler"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {" · Runs the tasks the Site schedules in its code, such as a nightly report, when they're due."}
                </>
            }
        >
            {status === null ? (
                <Alert variant="destructive">
                    <AlertTitle>Couldn't read the scheduler from the Shared Server</AlertTitle>
                    <AlertDescription>
                        If the server was just updated, it may not have the scheduler scripts yet. Run sudo cwh3-update
                        on the server.
                    </AlertDescription>
                </Alert>
            ) : (
                <div className={`${panel} space-y-3`}>
                    <div className="flex flex-wrap items-center gap-3">
                        <h2 className="font-medium">Scheduler</h2>
                        <span className="ms-auto">
                            {status.enabled ? <Badge variant="green">On</Badge> : <Badge variant="zinc">Off</Badge>}
                        </span>
                    </div>
                    {status.enabled ? (
                        <LastRun status={status} />
                    ) : (
                        <Text>Nothing the Site schedules runs until the scheduler is turned on.</Text>
                    )}
                    {status.enabled ? (
                        <AlertDialog>
                            <AlertDialogTrigger asChild>
                                <Button variant="outline" disabled={switching}>
                                    Turn off scheduler
                                </Button>
                            </AlertDialogTrigger>
                            <AlertDialogContent>
                                <AlertDialogHeader>
                                    <AlertDialogTitle>Turn off {site.name}'s scheduler?</AlertDialogTitle>
                                    <AlertDialogDescription>
                                        A task running now finishes. Nothing new starts until it is turned on again.
                                    </AlertDialogDescription>
                                </AlertDialogHeader>
                                <AlertDialogFooter>
                                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                                    <AlertDialogAction onClick={() => switchScheduler('off')}>
                                        Turn off
                                    </AlertDialogAction>
                                </AlertDialogFooter>
                            </AlertDialogContent>
                        </AlertDialog>
                    ) : (
                        <Button disabled={switching} onClick={() => switchScheduler('on')}>
                            Turn on scheduler
                        </Button>
                    )}
                </div>
            )}

            <div className="space-y-3">
                <SectionHeader title="Scheduled tasks" />
                {tasks === null ? (
                    <Text>The tasks show here once the Site has a live Deployment.</Text>
                ) : (
                    <pre className="overflow-auto rounded-lg bg-zinc-100 p-3 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                        {tasks}
                    </pre>
                )}
            </div>

            <div className="max-w-2xl space-y-2">
                <SectionHeader title="How it works" />
                <Text>
                    At the start of every minute the server runs schedule:run as the Site's own user, which runs the
                    tasks that are due. Nothing stays running between minutes, and each run uses the live Release. A run
                    is stopped after an hour; schedule a queued job for longer work.
                </Text>
            </div>
        </AppLayout>
    );
}
