import { router } from '@inertiajs/react';
import { useEffect } from 'react';

import { AppLayout } from '@/components/layouts';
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
import { timeAgo } from '@/lib/time';
import { cn } from '@/lib/utils';

type Package = { key: string; name: string; description: string; version: string | null };

type Change = {
    state: 'running' | 'succeeded' | 'failed' | 'interrupted';
    action: 'add' | 'remove';
    package: string;
    started: string | null;
    finished: string | null;
    exit_code: number | null;
};

type Props = {
    packages: Package[] | null;
    last_change: Change | null;
    output: string | null;
    updating: boolean;
};

type BadgeVariant = 'green' | 'amber' | 'red' | 'zinc' | 'blue';

const CHANGE_STATES: Record<Change['state'], [BadgeVariant, string]> = {
    running: ['blue', 'Running'],
    succeeded: ['green', 'Succeeded'],
    failed: ['red', 'Failed'],
    interrupted: ['amber', 'Stopped before it finished'],
};

const REFRESH_MS = 5_000;

function PackageButton({ pkg, busy }: { pkg: Package; busy: boolean }) {
    const installed = pkg.version !== null;

    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button size="sm" variant={installed ? 'outline' : 'default'} disabled={busy}>
                    {installed ? 'Remove' : 'Add'}
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>
                        {installed
                            ? `Remove ${pkg.name} from the Shared Server?`
                            : `Add ${pkg.name} to the Shared Server?`}
                    </AlertDialogTitle>
                    <AlertDialogDescription>
                        {installed
                            ? `Every Site loses ${pkg.name}, so a Site that still runs it will fail when it tries. Sites keep running otherwise.`
                            : `${pkg.name} is installed for every Site to use. It takes a minute or two, and Sites keep running.`}
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction
                        onClick={() =>
                            installed
                                ? router.delete(`/server/packages/${pkg.key}`)
                                : router.post(`/server/packages/${pkg.key}`)
                        }
                    >
                        {installed ? 'Remove' : 'Add'}
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

export default function Packages({ packages, last_change, output, updating }: Props) {
    const running = last_change?.state === 'running';
    const changing = packages?.find((pkg) => pkg.key === last_change?.package);

    useEffect(() => {
        if (!running) {
            return;
        }
        const timer = setInterval(() => router.reload(), REFRESH_MS);

        return () => clearInterval(timer);
    }, [running]);

    return (
        <AppLayout
            title="Packages"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {
                        ' · Optional software that Sites can run, installed once on the Shared Server for every Site. None is installed until you add it.'
                    }
                </>
            }
        >
            <section className="space-y-4">
                {packages === null ? (
                    <Text>Packages can be added on the Shared Server only.</Text>
                ) : (
                    <div className="grid gap-4 sm:grid-cols-2">
                        {packages.map((pkg) => (
                            <div key={pkg.key} className={cn(panel, 'flex flex-col gap-3')}>
                                <div className="flex items-center justify-between gap-2">
                                    <Heading>{pkg.name}</Heading>
                                    {running && last_change?.package === pkg.key ? (
                                        <Badge variant="blue">
                                            {last_change.action === 'add' ? 'Adding…' : 'Removing…'}
                                        </Badge>
                                    ) : pkg.version ? (
                                        <Badge variant="green">Installed</Badge>
                                    ) : (
                                        <Badge variant="zinc">Not added</Badge>
                                    )}
                                </div>
                                <Text>{pkg.description}</Text>
                                {pkg.version && (
                                    <Text>
                                        <span className="font-mono text-xs">{pkg.version}</span>
                                    </Text>
                                )}
                                <div className="mt-auto">
                                    <PackageButton pkg={pkg} busy={running || updating} />
                                </div>
                            </div>
                        ))}
                    </div>
                )}
                {updating && (
                    <Text>An update is running on the Updates page. Packages can change once it has finished.</Text>
                )}
                <Text>
                    Sites run them by name, such as <code>node</code> or <code>ffmpeg</code>, within the Site&apos;s 192
                    MB memory limit, so keep heavy video work for a queued job on short files.
                </Text>
            </section>

            {last_change && (
                <section className="space-y-4">
                    <SectionHeader title="Last change" />
                    <div className={cn(panel, 'space-y-1')}>
                        <Text>
                            {last_change.action === 'add' ? 'Add' : 'Remove'} {changing?.name ?? last_change.package}
                        </Text>
                        <Badge variant={CHANGE_STATES[last_change.state][0]}>
                            {CHANGE_STATES[last_change.state][1]}
                        </Badge>
                        <Text>
                            {last_change.started && `Started ${timeAgo(last_change.started)}`}
                            {last_change.finished && ` · finished ${timeAgo(last_change.finished)}`}
                            {last_change.state === 'failed' &&
                                last_change.exit_code !== null &&
                                ` · exit code ${last_change.exit_code}`}
                        </Text>
                    </div>
                    {output && (
                        <details className={panel} open={running || last_change.state === 'failed'}>
                            <summary className="cursor-pointer text-sm font-medium">Output</summary>
                            <pre className="mt-3 max-h-96 overflow-auto rounded-md bg-zinc-100 p-2 text-xs whitespace-pre-wrap dark:bg-zinc-900">
                                {output}
                            </pre>
                        </details>
                    )}
                </section>
            )}
        </AppLayout>
    );
}
