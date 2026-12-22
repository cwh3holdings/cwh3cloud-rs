import { Link, router, usePage } from '@inertiajs/react';
import { useEffect } from 'react';

import { AppLayout } from '@/components/layouts';
import { ServerUpdateFix } from '@/components/server-update';
import { Text, TextLink } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { formatBytes } from '@/lib/bytes';
import { duration } from '@/lib/time';
import type { SharedProps } from '@/types/shared';

type Database = { name: string; owner: string; size: number | null; connections: number };

type Status = {
    version: string;
    started_at: string | null;
    connections: number;
    databases: Database[];
};

type Props = { postgres: Status | null };

const REFRESH_MS = 60_000;

function summary(status: Status): string {
    const parts = [`Version ${status.version}`];
    if (status.started_at) {
        const seconds = Math.max(1, Math.floor((Date.now() - new Date(status.started_at).getTime()) / 1000));
        parts.push(`running for ${duration(seconds)}`);
    }
    parts.push(`${status.connections} ${status.connections === 1 ? 'connection' : 'connections'}`);

    return parts.join(' · ');
}

export default function Postgres({ postgres: status }: Props) {
    const { site_names } = usePage<SharedProps>().props;
    const sites = new Set(site_names);

    useEffect(() => {
        const timer = setInterval(() => router.reload({ only: ['postgres'] }), REFRESH_MS);

        return () => clearInterval(timer);
    }, []);

    return (
        <AppLayout
            title="Postgres"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {' · '}
                    {status ? summary(status) : 'The databases on the Shared Server, one for each Site.'}
                </>
            }
        >
            {status === null ? (
                <Alert variant="destructive">
                    <AlertTitle>The Console can't reach Postgres</AlertTitle>
                    <AlertDescription>The Dashboard shows whether the Postgres service is running.</AlertDescription>
                </Alert>
            ) : (
                <>
                    {status.databases.some((database) => database.size === null) && (
                        <Alert>
                            <AlertTitle>Some sizes are hidden</AlertTitle>
                            <AlertDescription>
                                The Console isn't allowed to read every database's size yet. <ServerUpdateFix />
                            </AlertDescription>
                        </Alert>
                    )}
                    <div className="overflow-x-auto rounded-xl border border-zinc-200 dark:border-zinc-700">
                        <table className="w-full text-sm">
                            <thead className="bg-zinc-50 text-zinc-500 dark:bg-zinc-900 dark:text-zinc-400">
                                <tr>
                                    <th className="px-4 py-2 text-start font-medium">Database</th>
                                    <th className="px-4 py-2 text-start font-medium">Site</th>
                                    <th className="px-4 py-2 text-start font-medium">Owner</th>
                                    <th className="px-4 py-2 text-end font-medium">Size</th>
                                    <th className="px-4 py-2 text-end font-medium">Connections</th>
                                </tr>
                            </thead>
                            <tbody className="divide-y divide-zinc-200 dark:divide-zinc-700">
                                {status.databases.map((database) => {
                                    const isSite = sites.has(database.name);

                                    return (
                                        <tr key={database.name}>
                                            <td className="px-4 py-2 font-mono text-xs">
                                                {isSite ? (
                                                    <Link
                                                        href={`/sites/${database.name}/database`}
                                                        className="underline underline-offset-4"
                                                    >
                                                        {database.name}
                                                    </Link>
                                                ) : (
                                                    database.name
                                                )}
                                            </td>
                                            <td className="px-4 py-2">
                                                {isSite ? (
                                                    <Link
                                                        href={`/sites/${database.name}`}
                                                        className="underline underline-offset-4"
                                                    >
                                                        {database.name}
                                                    </Link>
                                                ) : (
                                                    <Text>
                                                        {database.name === 'postgres'
                                                            ? 'System'
                                                            : database.name === 'console'
                                                              ? 'Console'
                                                              : '—'}
                                                    </Text>
                                                )}
                                            </td>
                                            <td className="px-4 py-2">{database.owner}</td>
                                            <td className="px-4 py-2 text-end tabular-nums">
                                                {database.size === null ? '—' : formatBytes(database.size)}
                                            </td>
                                            <td className="px-4 py-2 text-end tabular-nums">{database.connections}</td>
                                        </tr>
                                    );
                                })}
                            </tbody>
                        </table>
                    </div>
                </>
            )}
        </AppLayout>
    );
}
