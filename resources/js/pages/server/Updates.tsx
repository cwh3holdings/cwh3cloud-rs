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

type Setup = {
    applied: string | null;
    build: string | null;
    matches_console: boolean | null;
};

type Run = {
    state: 'running' | 'succeeded' | 'failed' | 'interrupted';
    build: string | null;
    started: string | null;
    finished: string | null;
    exit_code: number | null;
};

type Package = {
    name: string;
    version: string;
    installed: string;
    security: boolean;
};

type Tool = {
    name: string;
    label: string;
    installed: string | null;
    newest: string | null;
    has_update: boolean;
};

/** The server's daily check for new releases of the tools installed outside apt. */
type Tools = { checked: string | null; tools: Tool[]; updates: number };

type Props = {
    setup: Setup;
    last_run: Run | null;
    output: string | null;
    ubuntu_run: Run | null;
    ubuntu_output: string | null;
    automatic_log: string | null;
    packages: Package[] | null;
    /** The security updates waiting, counted as the login banner counts them where it can. */
    security_count: number | null;
    tools: Tools | null;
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

function RunSummary({ run, never }: { run: Run | null; never: string }) {
    if (!run) {
        return <Text>{never}</Text>;
    }

    return (
        <>
            <Badge variant={RUN_STATES[run.state][0]}>{RUN_STATES[run.state][1]}</Badge>
            <Text>
                {run.started && `Started ${timeAgo(run.started)}`}
                {run.finished && ` · finished ${timeAgo(run.finished)}`}
                {run.state === 'failed' && run.exit_code !== null && ` · exit code ${run.exit_code}`}
            </Text>
        </>
    );
}

function RunOutput({ output, run, title }: { output: string | null; run: Run | null; title: string }) {
    if (!output) {
        return null;
    }

    return (
        <details className={panel} open={run?.state === 'running' || run?.state === 'failed'}>
            <summary className="cursor-pointer text-sm font-medium">{title}</summary>
            <pre className="mt-3 max-h-96 overflow-auto rounded-md bg-zinc-100 p-2 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                {output}
            </pre>
        </details>
    );
}

function InstallUbuntuButton({ installing, blocked }: { installing: boolean; blocked: boolean }) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button size="sm" disabled={installing || blocked}>
                    {installing ? 'Installing…' : 'Install updates'}
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>Install every waiting update?</AlertDialogTitle>
                    <AlertDialogDescription>
                        This installs every waiting Ubuntu update, security or not, and any new AWS CLI release.
                        Services that use an updated library restart by themselves, so a Site may not answer for a
                        second or two. Sites keep running, and the server isn&apos;t restarted; this page says if a
                        restart is needed.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction onClick={() => router.post('/server/updates/ubuntu')}>Install</AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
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
                        This runs <code>cwh3-update</code> for the Console Build that is live: it reapplies the
                        server&apos;s setup, so changes to its services and settings take effect. Ubuntu&apos;s updates
                        are installed separately, below. The Console restarts near the end, so this page may not answer
                        for a few seconds. Sites keep running. It never restarts the server.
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
    ubuntu_run,
    ubuntu_output,
    automatic_log,
    packages,
    security_count,
    tools,
    lists_refreshed,
    reboot_required,
    can_update,
    release,
}: Props) {
    const running = last_run?.state === 'running';
    const installing = ubuntu_run?.state === 'running';
    const security = security_count ?? packages?.filter((pkg) => pkg.security).length ?? 0;
    const toolUpdates = tools?.updates ?? 0;

    useEffect(() => {
        if (!running && !installing) {
            return;
        }
        const timer = setInterval(() => router.reload(), REFRESH_MS);

        return () => clearInterval(timer);
    }, [running, installing]);

    return (
        <AppLayout
            title="Updates"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {
                        " · Ubuntu installs security updates by itself every day. Install the rest here, with new AWS CLI releases, and bring the server's setup up to date with the Console. The Console updates the setup by itself after it deploys a Build that changes it."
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
                        <RunSummary run={last_run} never="The server hasn't been updated from the Console yet." />
                    </div>
                </div>

                <RunOutput output={output} run={last_run} title="Output" />
            </section>

            <section className="space-y-4">
                <SectionHeader title="Ubuntu updates">
                    {packages !== null && (packages.length > 0 || toolUpdates > 0 || installing) && (
                        <InstallUbuntuButton installing={installing} blocked={running} />
                    )}
                </SectionHeader>
                {lists_refreshed && <Text>Package lists refreshed {timeAgo(lists_refreshed)}</Text>}
                {ubuntu_run && (
                    <div className={cn(panel, 'space-y-1')}>
                        <Text>Last install from the Console</Text>
                        <RunSummary run={ubuntu_run} never="" />
                    </div>
                )}
                <RunOutput output={ubuntu_output} run={ubuntu_run} title="Install output" />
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
                                Ubuntu installs these by itself within a day. Install updates to install them now.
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
                {tools && tools.tools.length > 0 && (
                    <div className={cn(panel, 'space-y-3')}>
                        <Heading>{tools.tools.map((tool) => tool.label).join(' and ')}</Heading>
                        <Text>
                            This doesn&apos;t come from Ubuntu, so the server checks for new releases once a day.
                            {tools.checked && ` Checked ${timeAgo(tools.checked)}.`}
                        </Text>
                        <div className="overflow-x-auto rounded-xl border border-zinc-200 dark:border-zinc-700">
                            <table className="w-full text-left text-sm">
                                <thead className="text-zinc-500 dark:text-zinc-400">
                                    <tr className="border-b border-zinc-200 dark:border-zinc-700">
                                        <th className="px-4 py-2 font-medium">Tool</th>
                                        <th className="px-4 py-2 font-medium">Installed</th>
                                        <th className="px-4 py-2 font-medium">Newest</th>
                                    </tr>
                                </thead>
                                <tbody className="divide-y divide-zinc-200 dark:divide-zinc-700">
                                    {tools.tools.map((tool) => (
                                        <tr key={tool.name}>
                                            <td className="px-4 py-2">
                                                {tool.label}
                                                {tool.has_update && (
                                                    <Badge variant="zinc" className="ml-2">
                                                        Update available
                                                    </Badge>
                                                )}
                                            </td>
                                            <td className="px-4 py-2 font-mono text-xs">
                                                {tool.installed ?? 'not installed'}
                                            </td>
                                            <td className="px-4 py-2 font-mono text-xs">
                                                {tool.newest ?? "couldn't check"}
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </table>
                        </div>
                    </div>
                )}
                {automatic_log && (
                    <details className={panel}>
                        <summary className="cursor-pointer text-sm font-medium">
                            What Ubuntu&apos;s automatic updates last did
                        </summary>
                        <pre className="mt-3 max-h-96 overflow-auto rounded-md bg-zinc-100 p-2 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                            {automatic_log}
                        </pre>
                    </details>
                )}
            </section>
        </AppLayout>
    );
}
