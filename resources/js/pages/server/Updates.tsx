import { router } from '@inertiajs/react';
import { RotateCw, ShieldAlert } from 'lucide-react';
import { useEffect } from 'react';

import { Callout } from '@/components/callout';
import { AppLayout } from '@/components/layouts';
import { RestartServerButton } from '@/components/restart-server-button';
import { Heading, panel, SectionHeader, Text, TextLink } from '@/components/typography';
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
import { shortSha, timeAgo } from '@/lib/time';
import { cn } from '@/lib/utils';

type Setup = { applied: string | null; build: string | null; matches_console: boolean | null };

type Run = {
    state: 'running' | 'succeeded' | 'failed' | 'interrupted';
    build: string | null;
    started: string | null;
    finished: string | null;
    exit_code: number | null;
};

type Package = { name: string; version: string; installed: string; security: boolean };

type Props = {
    setup: Setup;
    last_run: Run | null;
    output: string | null;
    packages: Package[] | null;
    lists_refreshed: string | null;
    reboot_required: string[] | null;
    can_update: boolean;
    release: string | null;
};

type BadgeVariant = 'green' | 'amber' | 'red' | 'zinc' | 'blue';

const RUN_STATES: Record<Run['state'], [BadgeVariant, string]> = {
    running: ['blue', 'Running'],
    succeeded: ['green', 'Succeeded'],
    failed: ['red', 'Failed'],
    interrupted: ['amber', 'Stopped before it finished'],
};

const REFRESH_MS = 10_000;

function buildName(build: string | null): string | null {
    return build?.startsWith('build-') ? shortSha(build.slice('build-'.length)) : build;
}

function UpdateButton({ running }: { running: boolean }) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button size="sm" disabled={running}>
                    {running ? 'Updating…' : 'Update server'}
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>Update the Shared Server?</AlertDialogTitle>
                    <AlertDialogDescription>
                        This runs <code>cwh3-update</code> for the Console Build that is live: it installs every pending
                        Ubuntu update and reapplies the server&apos;s setup. The Console restarts near the end, so this
                        page may not answer for a few seconds. Sites keep running. It never restarts the server.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction onClick={() => router.post('/server/updates')}>Update</AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

export default function Updates({
    setup,
    last_run,
    output,
    packages,
    lists_refreshed,
    reboot_required,
    can_update,
    release,
}: Props) {
    const running = last_run?.state === 'running';
    const security = packages?.filter((pkg) => pkg.security).length ?? 0;

    useEffect(() => {
        if (!running) {
            return;
        }
        const timer = setInterval(() => router.reload(), REFRESH_MS);

        return () => clearInterval(timer);
    }, [running]);

    return (
        <AppLayout
            title="Updates"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {
                        ' · Ubuntu installs security updates by itself every day. Update the server here to install the rest and to bring its setup up to date with the Console.'
                    }
                </>
            }
        >
            {reboot_required && (
                <Callout
                    variant="warning"
                    icon={<RotateCw />}
                    heading="Ubuntu installed updates that take effect once the Shared Server restarts."
                >
                    <div className="space-y-3">
                        {reboot_required.length > 0 && <p>Needed for: {reboot_required.join(', ')}.</p>}
                        <RestartServerButton />
                    </div>
                </Callout>
            )}

            <section className="space-y-4">
                <SectionHeader title="Server update">
                    {can_update ? (
                        <UpdateButton running={running} />
                    ) : (
                        <Text>
                            {release
                                ? 'This Console was installed from a file. Run sudo cwh3-update on the server to update it.'
                                : 'Server updates run on the Shared Server only.'}
                        </Text>
                    )}
                </SectionHeader>

                <div className="grid gap-4 sm:grid-cols-2">
                    <div className={cn(panel, 'space-y-1')}>
                        <Text>Server setup</Text>
                        {setup.matches_console === null ? (
                            <Badge variant="zinc">Not recorded yet</Badge>
                        ) : setup.matches_console ? (
                            <Badge variant="green">Matches this Console</Badge>
                        ) : (
                            <Badge variant="amber">Differs from this Console</Badge>
                        )}
                        <Text>
                            {setup.applied
                                ? `Last set up ${timeAgo(setup.applied)}${setup.build ? ` with Build ${buildName(setup.build)}` : ''}.`
                                : 'The server records its setup the next time it is updated.'}
                        </Text>
                    </div>
                    <div className={cn(panel, 'space-y-1')}>
                        <Text>Last update</Text>
                        {last_run ? (
                            <>
                                <Badge variant={RUN_STATES[last_run.state][0]}>{RUN_STATES[last_run.state][1]}</Badge>
                                <Text>
                                    {last_run.started && `Started ${timeAgo(last_run.started)}`}
                                    {last_run.finished && ` · finished ${timeAgo(last_run.finished)}`}
                                    {last_run.state === 'failed' &&
                                        last_run.exit_code !== null &&
                                        ` · exit code ${last_run.exit_code}`}
                                </Text>
                            </>
                        ) : (
                            <Text>The server hasn&apos;t been updated from the Console yet.</Text>
                        )}
                    </div>
                </div>

                {output && (
                    <details className={panel} open={running || last_run?.state === 'failed'}>
                        <summary className="cursor-pointer text-sm font-medium">Output</summary>
                        <pre className="mt-3 max-h-96 overflow-auto rounded-md bg-zinc-100 p-2 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                            {output}
                        </pre>
                    </details>
                )}
            </section>

            <section className="space-y-4">
                <SectionHeader title="Ubuntu updates">
                    {lists_refreshed && <Text>Package lists refreshed {timeAgo(lists_refreshed)}</Text>}
                </SectionHeader>
                {packages === null ? (
                    <Text>The waiting updates can be listed on the Shared Server only.</Text>
                ) : packages.length === 0 ? (
                    <Text>Every package is up to date.</Text>
                ) : (
                    <>
                        {security > 0 && (
                            <Callout
                                variant="warning"
                                icon={<ShieldAlert />}
                                heading={`${security} security ${security === 1 ? 'update is' : 'updates are'} waiting.`}
                            >
                                Ubuntu installs these by itself within a day. Update the server to install them now.
                            </Callout>
                        )}
                        <div className="overflow-x-auto rounded-xl border border-zinc-200 dark:border-zinc-700">
                            <table className="w-full text-left text-sm">
                                <thead className="text-zinc-500 dark:text-zinc-400">
                                    <tr className="border-b border-zinc-200 dark:border-zinc-700">
                                        <th className="px-4 py-2 font-medium">Package</th>
                                        <th className="px-4 py-2 font-medium">Installed</th>
                                        <th className="px-4 py-2 font-medium">Available</th>
                                    </tr>
                                </thead>
                                <tbody className="divide-y divide-zinc-200 dark:divide-zinc-700">
                                    {packages.map((pkg) => (
                                        <tr key={pkg.name}>
                                            <td className="px-4 py-2">
                                                <Heading className="inline font-mono text-sm">{pkg.name}</Heading>
                                                {pkg.security && (
                                                    <Badge variant="amber" className="ml-2">
                                                        Security
                                                    </Badge>
                                                )}
                                            </td>
                                            <td className="px-4 py-2 font-mono text-xs">{pkg.installed}</td>
                                            <td className="px-4 py-2 font-mono text-xs">{pkg.version}</td>
                                        </tr>
                                    ))}
                                </tbody>
                            </table>
                        </div>
                    </>
                )}
            </section>
        </AppLayout>
    );
}
